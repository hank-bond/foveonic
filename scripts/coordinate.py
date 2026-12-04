"""Run selected test jobs for one revision on registered hosts through Rex and merge their results.

`coordinate.py cleanup --hosts REGISTRY --host NAME` instead puts back what an interrupted run left on one host.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
import datetime
import json
import os
import shlex
from pathlib import Path
import socket
import subprocess
import sys
import time

from coordinator.hosts import load_registry
from coordinator.jobs import CHANGE_GATE, load_jobs, plan
from coordinator.report import merge
from coordinator.rex import Rex, RexError
from coordinator.runner import LOCK_OWNER, HostRun
from coordinator.shards import ShardPool
from coordinator.shipping import Repository, Shipment

ROOT = Path(__file__).resolve().parents[1]


def cleanup_command(registry, host):
    return shlex.join(['python3', str(Path(__file__).resolve()), 'cleanup', '--hosts', str(Path(registry).resolve()),
                       '--host', host])


def report_left_behind(result, registry):
    """Add each left-behind host's cleanup command to the result and say what is left on stderr."""
    for name, left in result['left_behind'].items():
        left['cleanup'] = cleanup_command(registry, name)
        what = []
        if 'lock' in left:
            what.append(f"the lock {left['lock']} may be held")
        if 'teardown' in left:
            what.append(f"teardown did not finish: {'; '.join(shlex.join(argv) for argv in left['teardown'])}")
        if 'sessions' in left:
            what.append(f"Rex sessions still open: {', '.join(left['sessions'])}")
        print(f"{name} was left behind: {', '.join(what)}.\n  Clean up with: {left['cleanup']}", file=sys.stderr)


def clean_up(arguments):
    parser = argparse.ArgumentParser(prog='coordinate.py cleanup', description=(
        "Put back what an interrupted run left on a host: kill its coordinator Rex sessions, run its teardown "
        "commands, then release the host lock if a coordinator run holds it. Use it only when no run is using the host."))
    parser.add_argument('--hosts', type=Path, required=True, help='host registry JSON')
    parser.add_argument('--host', required=True, help='the host to clean up')
    args = parser.parse_args(arguments)
    try:
        registry = load_registry(args.hosts)
        host = registry.host(args.host)
    except (OSError, ValueError) as error:
        parser.exit(1, f'{error}\n')
    run_id = 'cleanup-' + datetime.datetime.now().strftime('%Y%m%d-%H%M%S')
    directory = (ROOT / '.local/coordinator' / f'{run_id}-{host.name}').resolve()
    run = HostRun(host, Rex(registry.rex_cli, host.rex_address), directory, run_id)
    try:
        report = run.clean_up()
    except RexError as error:
        parser.exit(1, f'{error}\nNothing more was done. Sessions still open: {sorted(run.open.values()) or "none"}\n')
    directory.mkdir(parents=True, exist_ok=True)
    (directory / 'cleanup.json').write_text(json.dumps(report, indent=2) + '\n')
    print(f"killed sessions: {', '.join(report['killed']) or 'none'}")
    teardown_passed = all(step['returncode'] == 0 for step in report['teardown'])
    if report['lock'] is None:
        lock_released = True
        print('no host lock')
    elif report['unlock'] is None:
        lock_released = False
        print(f'left the host lock {host.lock}, held by: {report["lock"]}')
    else:
        lock_released = report['unlock']['returncode'] == 0
        print(f"{'released' if lock_released else 'could not release'} the host lock {host.lock}, "
              f"held by {json.dumps(report['lock'])}")
    done = teardown_passed and lock_released and not run.open
    print(f"{'cleaned up' if done else 'NOT fully cleaned up'}: {directory / 'cleanup.json'}")
    return 0 if done else 1


def main():
    if sys.argv[1:2] == ['cleanup']:
        return clean_up(sys.argv[2:])
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--hosts', type=Path, required=True, help='host registry JSON (kept outside the repository)')
    tested = parser.add_mutually_exclusive_group()
    tested.add_argument('--revision', default='HEAD', help='commit to test (default HEAD)')
    tested.add_argument('--working-tree', action='store_true',
                        help='test a snapshot commit of the tracked working tree, including uncommitted changes')
    parser.add_argument('--job', action='append', default=[], dest='jobs', metavar='JOB[@HOST]',
                        help=f'job to run on every eligible host, or on HOST only; {CHANGE_GATE} selects '
                             "the change gate's jobs (--list shows the revision's jobs)")
    parser.add_argument('--list', action='store_true', help="print the revision's jobs and exit")
    parser.add_argument('--directory', type=Path, help='new output directory (default .local/coordinator/RUN)')
    parser.add_argument('--plan-only', action='store_true', help='print the assignments without running anything')
    args = parser.parse_args()
    # Progress lines should reach a log file as each step ends.
    sys.stdout.reconfigure(line_buffering=True)
    try:
        registry = load_registry(args.hosts)
        repository = Repository(ROOT)
        if args.working_tree:
            head = repository.commit('HEAD')
            revision = repository.working_tree()
            snapshot = {'head': head, 'uncommitted_changes': revision != head}
        else:
            revision, snapshot = repository.commit(args.revision), None
        # The tested revision's own catalogs define its jobs.
        jobs = load_jobs(lambda path: repository.git('show', f'{revision}:{path}').stdout)
        if args.list:
            for job in jobs.values():
                print(f"{job.id}: {', '.join(sorted(job.platforms))}; needs {', '.join(sorted(job.needs)) or 'nothing'}"
                      f"{'; change gate' if job.change_gate else ''}"
                      f"{f'; shardable into {len(job.shards)}' if job.shards else ''}")
            return 0
        if not args.jobs:
            raise ValueError('select at least one --job')
        planned = plan(registry, args.jobs, jobs)
        if not planned.hosts:
            raise ValueError('no selected job can run on the selected hosts')
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'{error}\n')
    if args.plan_only:
        print(json.dumps([{'host': a.host.name, 'job': a.job.id} for a in planned.assignments]
                         + [{'hosts': list(hosts), 'job': job.id, 'shards': [shard.id for shard in job.shards]}
                            for job, hosts in planned.sharded], indent=2))
        return 0
    run_id = datetime.datetime.now().strftime('%Y%m%d-%H%M%S') + '-' + revision[:8]
    directory = (args.directory or ROOT / '.local/coordinator' / run_id).resolve()
    directory.mkdir(parents=True, exist_ok=False)
    owner = {'owner': LOCK_OWNER, 'run': run_id, 'coordinator': socket.gethostname(), 'pid': os.getpid(),
             'revision': revision, 'started': datetime.datetime.now().astimezone().isoformat(timespec='seconds')}
    hosts = planned.hosts
    pool = ShardPool(planned.sharded)
    started = time.monotonic()

    def run_host(host):
        run = HostRun(host, Rex(registry.rex_cli, host.rex_address), directory / host.name, run_id)
        report = run.run([a.job for a in planned.assignments if a.host == host], shipment, owner, pool)
        try:
            (directory / host.name).mkdir(parents=True, exist_ok=True)
            (directory / host.name / 'report.json').write_text(json.dumps(report, indent=2) + '\n')
        except OSError as error:
            # The merged result still carries the report.
            print(f'[{host.name}] could not write its report: {error}', file=sys.stderr)
        return report

    with Shipment(repository, revision, f'refs/coordinator/{run_id}') as shipment, \
            ThreadPoolExecutor(max_workers=len(hosts)) as executor:
        reports = list(executor.map(run_host, hosts))
    # A snapshot commit is reachable from no branch. Its first parent is the HEAD it was made on.
    result = {**merge(revision, planned, reports), 'run': run_id, 'working_tree_snapshot': snapshot,
              'seconds': round(time.monotonic() - started, 1)}
    report_left_behind(result, args.hosts)
    (directory / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    for job in result['jobs']:
        where = job['host'] or 'sharded'
        suspects = f" (failed only on {', '.join(job['suspect_hosts'])})" if job.get('suspect_hosts') else ''
        why = f" ({job['reason']})" if job.get('reason') and job['outcome'] == 'not-run' else ''
        print(f"{where} {job['job']}: {job['outcome']}{suspects}{why}")
    print(f"{result['seconds']} s")
    print(f"{'passed' if result['passed'] else 'FAILED'}: {directory / 'result.json'}")
    # A host left behind needs attention even when every job passed.
    return 0 if result['passed'] and not result['left_behind'] else 1


if __name__ == '__main__':
    sys.exit(main())
