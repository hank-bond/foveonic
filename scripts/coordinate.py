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

from coordinator.hosts import load_registry
from coordinator.jobs import CHANGE_GATE, load_jobs, plan
from coordinator.report import merge
from coordinator.rex import Rex
from coordinator.runner import HostRun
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
                      f"{'; change gate' if job.change_gate else ''}")
            return 0
        assignments = plan(registry, args.jobs, jobs)
        if not assignments:
            raise ValueError('select at least one --job')
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'{error}\n')
    if args.plan_only:
        print(json.dumps([{'host': a.host.name, 'job': a.job.id} for a in assignments], indent=2))
        return 0
    run_id = datetime.datetime.now().strftime('%Y%m%d-%H%M%S') + '-' + revision[:8]
    directory = (args.directory or ROOT / '.local/coordinator' / run_id).resolve()
    directory.mkdir(parents=True, exist_ok=False)
    owner = {'owner': 'coordinate.py', 'run': run_id, 'coordinator': socket.gethostname(), 'pid': os.getpid(),
             'revision': revision, 'started': datetime.datetime.now().astimezone().isoformat(timespec='seconds')}
    hosts = list(dict.fromkeys(a.host for a in assignments))

    def run_host(host):
        run = HostRun(host, Rex(registry.rex_cli, host.rex_address), directory / host.name, run_id)
        report = run.run([a.job for a in assignments if a.host == host], shipment, owner)
        try:
            (directory / host.name).mkdir(parents=True, exist_ok=True)
            (directory / host.name / 'report.json').write_text(json.dumps(report, indent=2) + '\n')
        except OSError as error:
            # The merged result still carries the report.
            print(f'[{host.name}] could not write its report: {error}', file=sys.stderr)
        return report

    with Shipment(repository, revision, f'refs/coordinator/{run_id}') as shipment, \
            ThreadPoolExecutor(max_workers=len(hosts)) as pool:
        reports = list(pool.map(run_host, hosts))
    # A snapshot commit is reachable from no branch. Its first parent is the HEAD it was made on.
    result = {**merge(revision, assignments, reports), 'run': run_id, 'working_tree_snapshot': snapshot}
    (directory / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    for job in result['jobs']:
        print(f"{job['host']} {job['job']}: {job['outcome']}")
    print(f"{'passed' if result['passed'] else 'FAILED'}: {directory / 'result.json'}")
    return 0 if result['passed'] else 1


if __name__ == '__main__':
    sys.exit(main())
