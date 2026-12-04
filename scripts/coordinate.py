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
from coordinator.jobs import JOBS, plan
from coordinator.report import merge
from coordinator.rex import Rex
from coordinator.runner import HostRun

ROOT = Path(__file__).resolve().parents[1]


def git(*arguments):
    return subprocess.run(['git', *arguments], cwd=ROOT, capture_output=True, text=True, check=True).stdout.strip()


def bundle_revision(revision, ref, path):
    """Write a bundle holding the revision's full history under a temporary local ref.

    A full bundle needs nothing on the host, and the repository is small enough to send whole.
    """
    git('update-ref', ref, revision)
    try:
        git('bundle', 'create', '--quiet', str(path), ref)
    finally:
        git('update-ref', '-d', ref)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--hosts', type=Path, required=True, help='host registry JSON (kept outside the repository)')
    parser.add_argument('--revision', default='HEAD', help='commit to test (default HEAD)')
    parser.add_argument('--job', action='append', default=[], dest='jobs', metavar='JOB[@HOST]',
                        help=f"job to run on every eligible host, or on HOST only; one of {', '.join(JOBS)}")
    parser.add_argument('--directory', type=Path, help='new output directory (default .local/coordinator/RUN)')
    parser.add_argument('--plan-only', action='store_true', help='print the assignments without running anything')
    args = parser.parse_args()
    try:
        registry = load_registry(args.hosts)
        assignments = plan(registry, args.jobs)
        if not assignments:
            raise ValueError('select at least one --job')
        revision = git('rev-parse', '--verify', args.revision + '^{commit}')
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'{error}\n')
    if args.plan_only:
        print(json.dumps([{'host': a.host.name, 'job': a.job.id} for a in assignments], indent=2))
        return 0
    run_id = datetime.datetime.now().strftime('%Y%m%d-%H%M%S') + '-' + revision[:8]
    directory = (args.directory or ROOT / '.local/coordinator' / run_id).resolve()
    directory.mkdir(parents=True, exist_ok=False)
    ref = f'refs/coordinator/{run_id}'
    bundle = directory / 'revision.bundle'
    bundle_revision(revision, ref, bundle)
    owner = {'owner': 'coordinate.py', 'run': run_id, 'coordinator': socket.gethostname(), 'pid': os.getpid(),
             'revision': revision, 'started': datetime.datetime.now().astimezone().isoformat(timespec='seconds')}
    hosts = list(dict.fromkeys(a.host for a in assignments))

    def run_host(host):
        jobs = [a.job for a in assignments if a.host == host]
        run = HostRun(host, Rex(registry.rex_cli, host.rex_address), directory / host.name, run_id)
        report = run.run(jobs, revision, ref, bundle, owner)
        (directory / host.name).mkdir(parents=True, exist_ok=True)
        (directory / host.name / 'report.json').write_text(json.dumps(report, indent=2) + '\n')
        return report

    try:
        with ThreadPoolExecutor(max_workers=len(hosts)) as pool:
            reports = list(pool.map(run_host, hosts))
    finally:
        bundle.unlink(missing_ok=True)
    result = {**merge(revision, assignments, reports), 'run': run_id}
    (directory / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    for job in result['jobs']:
        print(f"{job['host']} {job['job']}: {job['outcome']}")
    print(f"{'passed' if result['passed'] else 'FAILED'}: {directory / 'result.json'}")
    return 0 if result['passed'] else 1


if __name__ == '__main__':
    sys.exit(main())
