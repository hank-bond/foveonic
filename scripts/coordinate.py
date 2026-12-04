"""Run selected test jobs for one revision on registered hosts through Rex and merge their results."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import datetime
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import time

from coordinator.hosts import load_registry
from coordinator.jobs import CHANGE_GATE, load_jobs, plan
from coordinator.report import merge
from coordinator.rex import Rex
from coordinator.runner import HostRun
from coordinator.shards import ShardPool
from coordinator.shipping import Repository, Shipment

ROOT = Path(__file__).resolve().parents[1]


def main():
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
    owner = {'owner': 'coordinate.py', 'run': run_id, 'coordinator': socket.gethostname(), 'pid': os.getpid(),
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
    (directory / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    for job in result['jobs']:
        where = job['host'] or 'sharded'
        suspects = f" (failed only on {', '.join(job['suspect_hosts'])})" if job.get('suspect_hosts') else ''
        print(f"{where} {job['job']}: {job['outcome']}{suspects}")
    print(f"{result['seconds']} s")
    print(f"{'passed' if result['passed'] else 'FAILED'}: {directory / 'result.json'}")
    return 0 if result['passed'] else 1


if __name__ == '__main__':
    sys.exit(main())
