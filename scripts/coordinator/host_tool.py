"""Run coordinator steps on a test host: update the checkout, prepare shared test inputs, run plan groups and acceptance jobs.

The coordinator copies this file beside the host's checkout for every run, so it works with
whatever revision is under test. It runs from the checkout and uses only the standard library.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

EXECUTABLE_SUFFIX = '.exe' if sys.platform == 'win32' else ''


def checkout(args):
    """Check out the revision unless the clean checkout is already there.

    Checking out rewrites the Git index, which the core crate's build script watches for the
    build revision, so a needless checkout recompiles the workspace crates.
    """
    # Status must not refresh the index either.
    environment = {**os.environ, 'GIT_OPTIONAL_LOCKS': '0'}
    head = subprocess.run(['git', 'rev-parse', 'HEAD'], capture_output=True, text=True, env=environment)
    status = subprocess.run(['git', 'status', '--porcelain', '--untracked-files=no'],
                            capture_output=True, text=True, env=environment)
    if head.stdout.strip() == args.revision and status.returncode == 0 and not status.stdout.strip():
        print(f'already at {args.revision}')
        return 0
    return subprocess.run(['git', 'checkout', '--quiet', '--force', '--detach', args.revision]).returncode


def reset(args):
    shutil.rmtree(args.run, ignore_errors=True)
    args.run.mkdir(parents=True)
    return 0


def test_build(args):
    """Build the workspace tests and keep Cargo's JSON messages for the test planner."""
    with (args.run / 'compiler.jsonl').open('w') as stdout:
        return subprocess.run(['cargo', 'test', '--locked', '--release', '--workspace', '--no-run',
                               '--message-format=json'], stdout=stdout).returncode


def inputs(args):
    return subprocess.run([sys.executable, 'scripts/profiling/prepare_inputs.py', '--offline', '--rust-fixtures',
                           '--source-dir', str(Path.home() / args.photographs),
                           '--directory', str(args.run / 'inputs')]).returncode


def plan(args):
    fixtures = args.run / 'inputs/rust-fixtures'
    return subprocess.run([sys.executable, 'scripts/profiling/rust_test_inventory.py',
                           '--compiler-json', str(args.run / 'compiler.jsonl'),
                           '--fixture-dir', str(fixtures / 'standard'),
                           '--merrill-fixture-dir', str(fixtures / 'merrill_high_only'),
                           '--output', str(args.run / 'plan.json')]).returncode


def group(args):
    """Run every command of one plan group with the environment the plan gives it, stopping at the first failure."""
    commands = [command for command in json.loads((args.run / 'plan.json').read_text())['commands']
                if command['group'] == args.group]
    if not commands:
        print(f'the test plan has no group {args.group} on this platform')
        return 1
    for command in commands:
        environment = {name: value for name, value in os.environ.items()
                       if name not in command['unset_environment']}
        environment.update(command['environment'])
        environment['PATH'] = os.pathsep.join([*command['library_path'], environment.get('PATH', '')])
        print(f"{args.group} partition {command['partition']}", flush=True)
        code = subprocess.run(command['argv'], env=environment).returncode
        if code:
            return code
    return 0


def acceptance(args):
    """Run one acceptance job against the built app with the prepared inputs."""
    release = Path(os.environ.get('CARGO_TARGET_DIR', 'target')).resolve() / 'release'
    prepared = args.run / 'inputs'
    directory = args.run / 'acceptance' / args.name
    cases = prepared / 'scenario-cases.json'
    sources = [argument for case in json.loads(cases.read_text()) for argument in ('--source', case['source'])]
    argv = [*args.prefix, sys.executable, 'scripts/profiling/acceptance.py', '--job', args.job,
            *(['--change-gate'] if args.change_gate else []),
            '--binary', str(release / f'foveonic-gui{EXECUTABLE_SUFFIX}'), *sources,
            '--cases', str(cases), '--choice-cases', str(prepared / 'choice-cases.json'),
            '--fixtures', str(prepared / 'fixtures.json'), '--slider-cases', 'scripts/profiling/slider_cases.json',
            '--renderer', str(release / f'examples/profile_pipeline{EXECUTABLE_SUFFIX}'),
            '--reuse-slider-sessions', '--batch-image-verification', '--prune-verified-images',
            '--directory', str(directory)]
    if args.trace_processor:
        argv += ['--trace-processor', str(Path.home() / args.trace_processor)]
    code = subprocess.run(argv).returncode
    # Acceptance prints nothing about its jobs, so the captured log would not say why one failed.
    report = directory / 'acceptance.json'
    if report.exists():
        for job in json.loads(report.read_text())['jobs']:
            print(job['id'], job['outcome'], job.get('reason', ''))
    return code


def cleanup(args):
    """Delete the plan's full-size copies of the originals. The plan keeps their hashes."""
    shutil.rmtree(args.run / 'inputs/rust-fixtures', ignore_errors=True)
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('checkout').add_argument('revision')
    for name in ('reset', 'test-build', 'inputs', 'plan', 'group', 'acceptance', 'cleanup'):
        command = commands.add_parser(name)
        command.add_argument('run', type=Path, help='the host run folder')
        if name == 'inputs':
            command.add_argument('photographs', help='cached example originals, relative to home')
        if name == 'group':
            command.add_argument('group')
        if name == 'acceptance':
            command.add_argument('job', help='the acceptance catalog job')
            command.add_argument('name', help='the output folder under acceptance/ in the run folder')
            command.add_argument('--change-gate', action='store_true', help="use the change gate's selection")
            command.add_argument('--trace-processor', help='relative to home')
            command.add_argument('--prefix', action='append', default=[], metavar='ARGUMENT',
                                 help='an argument placed before the command, repeated in order (write --prefix=-u)')
    args = parser.parse_args()
    if hasattr(args, 'run'):
        args.run = args.run.resolve()
    return {'checkout': checkout, 'reset': reset, 'test-build': test_build, 'inputs': inputs, 'plan': plan,
            'group': group, 'acceptance': acceptance, 'cleanup': cleanup}[args.command](args)


if __name__ == '__main__':
    sys.exit(main())
