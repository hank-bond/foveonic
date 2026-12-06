"""Run selected test jobs for one revision on registered hosts through Rex and merge their results,
or put back what an interrupted run left on a host.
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
import tempfile
import time

from coordinator.hosts import load_registry
from coordinator.jobs import CHANGE_GATE, load_jobs, plan
from coordinator.report import merge
from coordinator.rex import Rex
from coordinator.runner import UNKNOWN, HostRun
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
        if 'fixtures' in left:
            what.append(f"the fixture copies in {left['fixtures']} may remain")
        if 'sessions' in left:
            what.append(f"Rex sessions still open: {', '.join(left['sessions'])}")
        print(f"{name} was left behind: {', '.join(what)}.\n  Clean up with: {left['cleanup']}", file=sys.stderr)


def combine_coverage(repository, revision, result):
    """Give each split acceptance job whose stripes all passed one coverage from their reports, as
    the tested revision's acceptance.py combines them, so it reads as a whole run would. Without
    exactly one report from each shard the job gets a `coverage_error` instead.
    """
    evidence = {}
    for report in result['hosts'].values():
        for job in report['jobs']:
            if job['shard_of'] and job['outcome'] == 'passed':
                evidence.setdefault(job['shard_of'], {}).setdefault(job['id'], []).extend(job['evidence'])
    for job in result['jobs']:
        reports = evidence.get(job['job'])
        if job['host'] is not None or job['outcome'] != 'passed' or not reports:
            continue
        unreported = [shard['id'] for shard in job['shards'] if len(reports.get(shard['id'], ())) != 1]
        if unreported:
            job['coverage_error'] = f"not exactly one report from shards {', '.join(unreported)}"
            continue
        with tempfile.TemporaryDirectory() as scripts:
            repository.extract(revision, 'scripts/profiling', scripts)
            combined = subprocess.run([sys.executable, f'{scripts}/scripts/profiling/acceptance.py', '--combine-coverage',
                                       *(path for paths in reports.values() for path in paths)],
                                      capture_output=True, text=True)
        if combined.returncode:
            job['coverage_error'] = combined.stderr.strip()
        else:
            job.update(json.loads(combined.stdout))


def clean_up(args, registry):
    host = registry.host(args.host)
    run_id = 'cleanup-' + datetime.datetime.now().strftime('%Y%m%d-%H%M%S')
    directory = (ROOT / '.local/coordinator' / f'{run_id}-{host.name}').resolve()
    run = HostRun(host, Rex(registry.rex_cli, host.rex_address), directory, run_id)
    # Whichever run holds the lock, cleanup releases it.
    run.lock = UNKNOWN
    restored = run.report['restore'] = run.restore(every_run=True)
    left = run.left_behind()
    (directory / 'cleanup.json').write_text(json.dumps({'host': host.name, **restored, 'left_behind': left},
                                                       indent=2) + '\n')
    print(f"killed sessions: {', '.join(restored['killed']) or 'none'}")
    if restored['error']:
        print(restored['error'])
    print(f"{'NOT fully cleaned up, see left_behind' if left else 'cleaned up'}: {directory / 'cleanup.json'}")
    return 1 if left else 0


def write_result(args, repository, revision, planned, reports, pool, run_id, snapshot, started, directory):
    result = {**merge(revision, planned, reports, pool.results()), 'run': run_id, 'working_tree_snapshot': snapshot,
              'seconds': round(time.monotonic() - started, 1)}
    combine_coverage(repository, revision, result)
    report_left_behind(result, args.hosts)
    (directory / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    return result


def new_run_id(revision, now, pid):
    """Name a run by when it started, what it tests and which process runs it. The process keeps
    the ids of coordinators started in the same second on one commit apart, and with them their
    shipment refs and default folders."""
    return f"{now.strftime('%Y%m%d-%H%M%S')}-{revision[:8]}-{pid}"


def run(args, registry):
    repository = Repository(ROOT)
    if args.working_tree:
        # A snapshot commit is reachable from no branch. Its first parent is the HEAD it was made on.
        head = repository.commit('HEAD')
        revision = repository.working_tree()
        snapshot = {'head': head, 'uncommitted_changes': revision != head}
    else:
        revision, snapshot = repository.commit(args.revision), None
    # The tested revision's own catalogs define its jobs.
    jobs = load_jobs(lambda path: repository.read(revision, path))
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
    if args.plan_only:
        print(json.dumps([{'job': p.job.id, 'hosts': [host.name for host in p.hosts],
                           'shards': [shard.id for shard in p.job.shards] if p.split else []}
                          for p in planned.placements], indent=2))
        return 0
    run_id = new_run_id(revision, datetime.datetime.now(), os.getpid())
    directory = (args.directory or ROOT / '.local/coordinator' / run_id).resolve()
    directory.mkdir(parents=True, exist_ok=False)
    owner = {'run': run_id, 'coordinator': socket.gethostname(), 'pid': os.getpid(), 'revision': revision,
             'started': datetime.datetime.now().astimezone().isoformat(timespec='seconds')}
    pool = ShardPool(planned.split())
    started = time.monotonic()

    def run_host(host):
        return HostRun(host, Rex(registry.rex_cli, host.rex_address), directory / host.name, run_id,
                       registry.example_photographs, pool.stopping).run(planned.whole_jobs(host), shipment, owner, pool)

    futures = []
    try:
        with Shipment(repository, revision, f'refs/coordinator/{run_id}') as shipment, \
                ThreadPoolExecutor(max_workers=len(planned.hosts)) as executor:
            futures = [executor.submit(run_host, host) for host in planned.hosts]
            try:
                for future in futures:
                    future.result()
            except KeyboardInterrupt:
                print('stopping: each host finishes its current step and is put back', file=sys.stderr)
                pool.stop()
                for future in futures:
                    future.result()
    finally:
        # Leaving the executor waits for every host to be put back, even after a second Ctrl-C, so
        # the result is written whenever the hosts ran.
        if futures:
            result = write_result(args, repository, revision, planned, [future.result() for future in futures],
                                  pool, run_id, snapshot, started, directory)
    for job in result['jobs']:
        where = job['host'] or 'sharded'
        suspects = f" (failed only on {', '.join(job['suspect_hosts'])})" if job.get('suspect_hosts') else ''
        why = f" ({job['reason']})" if job.get('reason') and job['outcome'] == 'not-run' else ''
        print(f"{where} {job['job']}: {job['outcome']}{suspects}{why}")
    print(f"{result['seconds']} s")
    print(f"{'passed' if result['passed'] else 'FAILED'}: {directory / 'result.json'}")
    # A host left behind needs attention even when every job passed.
    return 0 if result['passed'] and not result['left_behind'] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    running = commands.add_parser('run', help='run jobs for a revision')
    tested = running.add_mutually_exclusive_group()
    tested.add_argument('--revision', default='HEAD', help='commit to test (default HEAD)')
    tested.add_argument('--working-tree', action='store_true',
                        help='test a snapshot commit of the tracked working tree, including uncommitted changes')
    running.add_argument('--job', action='append', default=[], dest='jobs', metavar='JOB[@HOST]',
                         help=f'job to run on every eligible host, or on HOST only; {CHANGE_GATE} selects '
                              "the change gate's jobs (--list shows the revision's jobs)")
    running.add_argument('--list', action='store_true', help="print the revision's jobs and exit")
    running.add_argument('--directory', type=Path, help='new output directory (default .local/coordinator/RUN)')
    running.add_argument('--plan-only', action='store_true', help='print the placements without running anything')
    cleaning = commands.add_parser('cleanup', help=(
        'put back what an interrupted run left on a host: kill its coordinator Rex sessions, run its teardown '
        'commands and release its lock. Use it only when no run is using the host.'))
    cleaning.add_argument('--host', required=True, help='the host to clean up')
    for command in (running, cleaning):
        command.add_argument('--hosts', type=Path, required=True, help='host registry JSON (kept outside the repository)')
    args = parser.parse_args()
    # Progress lines should reach a log file as each step ends.
    sys.stdout.reconfigure(line_buffering=True)
    try:
        registry = load_registry(args.hosts)
        return (run if args.command == 'run' else clean_up)(args, registry)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'{error}\n')
    except KeyboardInterrupt:
        # A second Ctrl-C: the hosts were still put back, and the result written once they were.
        parser.exit(130, 'stopped\n')


if __name__ == '__main__':
    sys.exit(main())
