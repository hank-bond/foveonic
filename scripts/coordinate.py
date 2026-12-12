"""Run selected test jobs for one revision on registered hosts through Rex and merge their results,
compare a revision's app with a base commit's on one host, run one command on a host under its lock,
empty hosts' caches, or put back what an interrupted run left on a host.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
import dataclasses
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
from coordinator.layout import GIB
from coordinator.jobs import (CHANGE_GATE, COMPARE, EXEC, Placement, Plan, command_job, compare_job, eligible, load_jobs,
                             plan)
from coordinator.report import merge
from coordinator.rex import Rex
from coordinator.runner import STALL_SECONDS, UNKNOWN, HostRun
from coordinator.shards import ShardPool
from coordinator.shipping import Repository, Shipment

ROOT = Path(__file__).resolve().parents[1]
# How often `exec --wait` tries a busy host again.
WAIT_RETRY_SECONDS = 60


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
        if 'run_files' in left:
            what.append(f"the run's own files in {' and '.join(left['run_files'])} may remain")
        if 'sessions' in left:
            what.append(f"Rex sessions still open: {', '.join(left['sessions'])}")
        print(f"{name} was left behind: {', '.join(what)}.\n  Clean up with: {left['cleanup']}", file=sys.stderr)


def combine_coverage(repository, revision, result):
    """Give each split acceptance job whose stripes all passed one coverage from their reports, as
    the tested revision's acceptance.py combines them, so it reads as a whole run would. Without
    exactly one report from each shard the job gets a `coverage_error` instead. Split jobs whose
    shards bring back no reports, such as test groups, have no coverage to combine.
    """
    evidence = {}
    for report in result['hosts'].values():
        for job in report['jobs']:
            if job['shard_of'] and job['outcome'] == 'passed' and job['evidence']:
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


def empty_caches(args, registry):
    """Empty the coordinator's caches on each chosen host in turn, holding its lock, and print its free disk."""
    run_id = 'clean-' + datetime.datetime.now().strftime('%Y%m%d-%H%M%S')
    owner = {'run': run_id, 'coordinator': socket.gethostname(), 'pid': os.getpid(),
             'started': datetime.datetime.now().astimezone().isoformat(timespec='seconds')}
    failed = False
    for host in [registry.host(name) for name in args.host]:
        name = host.name
        directory = (ROOT / '.local/coordinator' / f'{run_id}-{host.name}').resolve()
        report = HostRun(host, Rex(registry.rex_cli, host.rex_address), directory, run_id).empty_caches(owner)
        report_left_behind({'left_behind': {name: report['left_behind']} if report['left_behind'] else {}}, args.hosts)
        (directory / 'clean.json').write_text(json.dumps(report, indent=2) + '\n')
        disk = report['disk']
        print(f"{name}: {report['reason'] or 'emptied'}"
              + (f", {disk['free_bytes'] / GIB:.1f} GiB free" if disk else '') + f"; {directory / 'clean.json'}")
        failed |= report['status'] != 'ran' or bool(report['left_behind'])
    return 1 if failed else 0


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


def tested_revision(repository, revision):
    """The commit to test, from `revision` or else a working-tree snapshot, and what the snapshot was made from."""
    if revision is not None:
        return repository.commit(revision), None
    # A snapshot commit is reachable from no branch. Its first parent is the HEAD it was made on.
    head = repository.commit('HEAD')
    revision = repository.working_tree()
    return revision, {'head': head, 'uncommitted_changes': revision != head}


def execute(args, registry, repository, revision, snapshot, planned, *others, command=None):
    """Run the planned jobs for `revision` on their hosts, shipping `others` with it, and write and
    return the merged result with its directory. A `command` run by hand is named in the lock's owner.
    """
    run_id = new_run_id(revision, datetime.datetime.now(), os.getpid())
    directory = (args.directory or ROOT / '.local/coordinator' / run_id).resolve()
    directory.mkdir(parents=True, exist_ok=False)
    owner = {'run': run_id, 'coordinator': socket.gethostname(), 'pid': os.getpid(), 'revision': revision,
             'started': datetime.datetime.now().astimezone().isoformat(timespec='seconds'),
             **({'command': command} if command else {})}
    pool = ShardPool(planned.split())
    started = time.monotonic()

    def run_host(host):
        return HostRun(host, Rex(registry.rex_cli, host.rex_address), directory / host.name, run_id,
                       registry.example_photographs, pool.stopping).run(planned.whole_jobs(host), shipment, owner, pool)

    futures = []
    try:
        with Shipment(repository, f'refs/coordinator/{run_id}', revision, *others) as shipment, \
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
    return result, directory


def run(args, registry):
    repository = Repository(ROOT)
    revision, snapshot = tested_revision(repository, None if args.working_tree else args.revision)
    # The tested revision's own catalogs define its jobs.
    jobs = load_jobs(lambda path: repository.read(revision, path), test_groups(repository, revision))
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
    result, directory = execute(args, registry, repository, revision, snapshot, planned)
    print(f"{'passed' if result['passed'] else 'FAILED'}: {directory / 'result.json'}")
    # A host left behind needs attention even when every job passed.
    return 0 if result['passed'] and not result['left_behind'] else 1


def test_groups(repository, revision):
    """The ignored-test groups the tested revision's planner makes from its sources, which the
    coordinator needs before anything is built."""
    with tempfile.TemporaryDirectory() as tree:
        repository.extract(revision, 'scripts/profiling', tree)
        repository.extract(revision, ':(glob)crates/**/*.rs', tree)
        listed = subprocess.run([sys.executable, f'{tree}/scripts/profiling/rust_test_inventory.py', '--groups'],
                                capture_output=True, text=True)
    if listed.returncode:
        raise ValueError('the tested revision cannot list its ignored-test groups; a revision from before '
                         f'marker-derived groups needs its own coordinator:\n{listed.stderr.strip()}')
    return json.loads(listed.stdout)


def selected_workflows(repository, revision, options):
    """The workflows `options` select, as the tested revision's perf_compare.py lists them, which
    checks the selection before anything is built."""
    with tempfile.TemporaryDirectory() as scripts:
        repository.extract(revision, 'scripts/profiling', scripts)
        listed = subprocess.run([sys.executable, f'{scripts}/scripts/profiling/perf_compare.py', '--list', *options],
                                capture_output=True, text=True)
    if listed.returncode:
        raise ValueError(listed.stderr.strip() or 'the tested revision cannot list its workflows')
    return json.loads(listed.stdout)


def comparison_host(registry, job, name=None):
    """The named host, which must be able to run the comparison, or else the first registered one that can."""
    if name is None:
        host = next((host for host in registry.hosts if eligible(job, host)), None)
        if host is None:
            raise ValueError(f"no registered host can compare builds: one needs {', '.join(sorted(job.needs))} "
                             f"on {' or '.join(sorted(job.platforms))}")
        return host
    host = registry.host(name)
    if not eligible(job, host):
        lacking = [*sorted(job.needs - host.capabilities), *([] if host.platform in job.platforms else
                                                             [f"{' or '.join(sorted(job.platforms))}, not {host.platform}"])]
        raise ValueError(f"{host.name} cannot compare builds: it lacks {', '.join(lacking)}")
    return host


def compare(args, registry):
    repository = Repository(ROOT)
    revision, snapshot = tested_revision(repository, args.revision)
    base = repository.commit(args.base)
    options = [*(f'--workflow={name}' for name in args.workflows), *(['--full'] if args.full else []),
               *(['--memory'] if args.memory else []),
               *([f'--trials={args.trials}'] if args.trials is not None else []), *(['--fresh-before'] if args.fresh_base else [])]
    workflows = selected_workflows(repository, revision, options)
    if args.list:
        for workflow in selected_workflows(repository, revision, ['--full']):
            chosen = ' (selected)' if workflow in workflows else ''
            print(f"{workflow['id']}{chosen}: {workflow['scenario']}, {workflow['count']} photos. {workflow['evidence']}")
        return 0
    job = compare_job(base, options)
    host = comparison_host(registry, job, args.host)
    print(f"comparing {revision[:8]} with {base[:8]} on {host.name}: {', '.join(w['id'] for w in workflows)}")
    result, directory = execute(args, registry, repository, revision, snapshot,
                                Plan((Placement(job, (host,), split=False),)), base)
    print(comparison_outcome(result['hosts'][host.name]))
    print(f"{directory / 'result.json'}")
    # perf_compare.py exits with status 1 on a regression, which fails the run.
    return 0 if result['passed'] and not result['left_behind'] else 1


def comparison_outcome(host_report):
    """What to print of the comparison job in a host's report: the summary of a finished comparison, which
    perf_compare.py writes last, or else the workflows it finished and why it stopped."""
    report = next((row for row in host_report['jobs'] if row['id'] == COMPARE), None)
    evidence = {Path(path).name: Path(path) for path in report['evidence']} if report else {}
    if 'summary.txt' in evidence:
        return evidence['summary.txt'].read_text().rstrip('\n')
    compared = json.loads(evidence['comparison.json'].read_text()) if 'comparison.json' in evidence else {}
    lines = [f"{workflow['workflow']}: {workflow['verdict']}" for workflow in compared.get('workflows', [])]
    lines.append(f"FAILED: {(report or host_report)['reason']}")
    return '\n'.join(lines)


def exec_command(args, registry, sleep=time.sleep, clock=time.monotonic):
    """Run one command in a host's checkout at a revision, as a run with one job, and print its output.
    Return its exit status, or 1 when it did not run or the host was not put back."""
    # argparse may keep the `--` that ends the options, depending on its version.
    argv = args.argv[1:] if args.argv[:1] == ['--'] else args.argv
    if not argv:
        raise ValueError('give the command after --')
    stall = None if args.stall_minutes is None else round(args.stall_minutes * 60)
    if stall is not None and stall < 1:
        raise ValueError('--stall-minutes must be at least a second')
    repository = Repository(ROOT)
    revision, snapshot = tested_revision(repository, args.revision)
    host = registry.host(args.host)
    if not args.gui:
        # Display setup is for GUI work; a build or probe leaves the display alone. Teardown still
        # runs, as it does after `clean`, so it puts back whatever an abandoned run this one reclaims set up.
        host = dataclasses.replace(host, setup=())
    planned = Plan((Placement(command_job(argv, stall), (host,), split=False),))
    deadline = clock() + 60 * (args.wait or 0)
    while True:
        result, directory = execute(args, registry, repository, revision, snapshot, planned, command=argv)
        report = result['hosts'][host.name]
        if report['status'] != 'busy' or clock() + WAIT_RETRY_SECONDS > deadline:
            break
        print(f'trying again in {WAIT_RETRY_SECONDS} s', file=sys.stderr)
        sleep(WAIT_RETRY_SECONDS)
    ran = next((job['steps'][0] for job in report['jobs'] if job['id'] == EXEC and job['steps']), None)
    if ran is not None:
        sys.stdout.write(Path(ran['log']).read_text())
    elif report['reason']:
        print(report['reason'], file=sys.stderr)
    print(directory / 'result.json', file=sys.stderr)
    if ran is None or result['left_behind']:
        return 1
    return ran['returncode']


def main_parser():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    running = commands.add_parser('run', help='run jobs for a revision')
    tested = running.add_mutually_exclusive_group()
    tested.add_argument('--revision', default='HEAD', help='commit to test (default HEAD)')
    tested.add_argument('--working-tree', action='store_true',
                        help='test a snapshot commit of the tracked working tree, including uncommitted changes')
    comparing = commands.add_parser('compare', help=(
        "time a revision's app against a base commit's on one host, alternating their trials, and judge "
        'each workflow against its noise'))
    comparing.add_argument('--revision', help='commit to compare (default: a snapshot of the tracked working tree, '
                                              'including uncommitted changes)')
    comparing.add_argument('--base', default='main', help='commit to compare against (default main)')
    comparing.add_argument('--host', help='the host to measure on (default: the first registered one that can)')
    comparing.add_argument('--workflow', action='append', default=[], dest='workflows', metavar='WORKFLOW',
                           help="a latency workflow of the revision's acceptance catalog; repeat for more "
                                '(default: its build_comparison default; --list shows them)')
    comparing.add_argument('--full', action='store_true', help='every latency workflow, as before a release')
    comparing.add_argument('--memory', action='store_true', help='also compare exact peak memory, in trials of its own')
    comparing.add_argument('--trials', type=int, help="trials per build (default: perf_compare.py's)")
    comparing.add_argument('--fresh-base', action='store_true', help="measure the base again even when the host has its results")
    comparing.add_argument('--list', action='store_true', help="print the revision's workflows and exit")
    comparing.add_argument('--directory', type=Path, help='new output directory (default .local/coordinator/RUN)')
    running.add_argument('--job', action='append', default=[], dest='jobs', metavar='JOB[@HOST]',
                         help=f'job to run on every eligible host, or on HOST only; {CHANGE_GATE} selects '
                              "the change gate's jobs (--list shows the revision's jobs)")
    running.add_argument('--list', action='store_true', help="print the revision's jobs and exit")
    running.add_argument('--directory', type=Path, help='new output directory (default .local/coordinator/RUN)')
    running.add_argument('--plan-only', action='store_true', help='print the placements without running anything')
    executing = commands.add_parser('exec', help=(
        "run one command in a host's checkout at a revision, holding the host's lock, in the coordinator's "
        'environment and folders, and print its output'))
    executing.add_argument('--host', required=True, help='the host to run on')
    executing.add_argument('--revision', help='commit to check out (default: a snapshot of the tracked working tree, '
                                              'including uncommitted changes)')
    executing.add_argument('--wait', type=float, metavar='MINUTES',
                           help='while another run holds the host, try again for this long (default: fail at once)')
    executing.add_argument('--stall-minutes', type=float, metavar='MINUTES',
                           help='stop the command once its output has not changed for this long '
                                f'(default {STALL_SECONDS // 60})')
    executing.add_argument('--gui', action='store_true', help="run the host's setup commands, which prepare its display for GUI work")
    executing.add_argument('argv', nargs=argparse.REMAINDER, metavar='-- COMMAND [ARG...]',
                           help='the command, started directly, not through a shell')
    executing.set_defaults(directory=None)
    cleaning = commands.add_parser('cleanup', help=(
        'put back what an interrupted run left on a host: kill its coordinator Rex sessions, run its teardown '
        'commands and release its lock. Use it only when no run is using the host.'))
    cleaning.add_argument('--host', required=True, help='the host to clean up')
    emptying = commands.add_parser('clean', help=(
        "empty the coordinator's caches on hosts: Cargo targets, base builds, measurements and the last run's "
        'files. The checkout and example originals stay.'))
    emptying.add_argument('--host', action='append', required=True, help='a host to empty; repeat for more')
    for command in (running, comparing, executing, cleaning, emptying):
        command.add_argument('--hosts', type=Path, required=True, help='host registry JSON (kept outside the repository)')
    return parser


def main():
    parser = main_parser()
    args = parser.parse_args()
    # Progress lines should reach a log file as each step ends.
    sys.stdout.reconfigure(line_buffering=True)
    try:
        registry = load_registry(args.hosts)
        return {'run': run, 'compare': compare, 'exec': exec_command, 'cleanup': clean_up,
                'clean': empty_caches}[args.command](args, registry)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'{error}\n')
    except KeyboardInterrupt:
        # A second Ctrl-C: the hosts were still put back, and the result written once they were.
        parser.exit(130, 'stopped\n')


if __name__ == '__main__':
    sys.exit(main())
