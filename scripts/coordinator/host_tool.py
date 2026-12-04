"""Run coordinator steps on a test host: check tools, update the checkout, prepare inputs and run tests.

The coordinator copies this file and layout.py into the host's tools folder every run, so it works with
whatever revision is under test. It runs from the checkout and uses only the standard library, apart
from the tested revision's own test planner.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

import layout

EXECUTABLE_SUFFIX = '.exe' if sys.platform == 'win32' else ''
WORK = Path(__file__).resolve().parents[1]
RUN = WORK / layout.RUN
# Host prerequisites the coordinator does not install. Python runs this tool, and setup_tests.py
# prepares the test interpreter from it.
TOOLS = ('git', 'cargo', 'rustc', *(('clang-cl', 'cmake') if sys.platform == 'win32' else ()))
MINIMUM_PYTHON = (3, 10)


def check_tools(args):
    missing = [name for name in TOOLS if shutil.which(name) is None]
    if sys.version_info < MINIMUM_PYTHON:
        missing.append(f"Python {'.'.join(map(str, MINIMUM_PYTHON))} or newer (found {sys.version.split()[0]})")
    for name in missing:
        print(f'missing: {name}')
    return 1 if missing else 0


def init(args):
    """Make the checkout a Git repository with the repository's own line endings. Windows Git
    otherwise defaults to CRLF checkouts, which differ from the repository's files.
    """
    for argv in (['git', 'init', '--quiet'], ['git', 'config', 'core.autocrlf', 'false']):
        if code := subprocess.run(argv).returncode:
            return code
    return 0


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
    shutil.rmtree(RUN, ignore_errors=True)
    RUN.mkdir(parents=True)
    return 0


def test_build(args):
    """Build the workspace tests and keep Cargo's JSON messages for the test planner."""
    with (RUN / 'compiler.jsonl').open('w') as stdout:
        return subprocess.run(['cargo', 'test', '--locked', '--release', '--workspace', '--no-run',
                               '--message-format=json'], stdout=stdout).returncode


def photographs(args):
    """List the host's cached example originals with their sizes, so the coordinator copies only those it lacks."""
    cache = WORK / layout.PHOTOGRAPHS
    cache.mkdir(exist_ok=True)
    sizes = {path.name: path.stat().st_size for path in cache.iterdir() if path.is_file()}
    (RUN / layout.PHOTOGRAPH_LIST).write_text(json.dumps(sizes, indent=2) + '\n')
    return 0


def inputs(args):
    """Verify the cached example originals and prepare the run's inputs from them."""
    return subprocess.run([sys.executable, 'scripts/profiling/prepare_inputs.py', '--offline', '--rust-fixtures',
                           '--source-dir', str(WORK / layout.PHOTOGRAPHS), '--directory', str(RUN / layout.INPUTS)]).returncode


def plan(args):
    fixtures = RUN / layout.INPUTS / layout.FIXTURES
    return subprocess.run([sys.executable, 'scripts/profiling/rust_test_inventory.py',
                           '--compiler-json', str(RUN / 'compiler.jsonl'),
                           '--fixture-dir', str(fixtures / 'standard'),
                           '--merrill-fixture-dir', str(fixtures / 'merrill_high_only'),
                           '--output', str(RUN / 'plan.json')]).returncode


def group(args):
    """Run every command of one plan group, or of one stripe of its tests, with the environment
    the plan gives it, stopping at the first failure.
    """
    commands = [command for command in json.loads((RUN / 'plan.json').read_text())['commands']
                if command['group'] == args.group]
    if not commands:
        print(f'the test plan has no group {args.group} on this platform')
        return 1
    if args.stripe:
        # The tested revision's planner owns the shape of its commands.
        sys.path.insert(0, str(Path('scripts/profiling').resolve()))
        from rust_test_inventory import stripe
        index, count = (int(part) for part in args.stripe.split('/'))
        commands = stripe(commands, index, count)
        print(f"{args.group} stripe {args.stripe}: {sum(len(command['tests']) for command in commands)} tests")
    for command in commands:
        environment = {name: value for name, value in os.environ.items()
                       if name not in command['unset_environment']}
        environment.update(command['environment'])
        environment['PATH'] = os.pathsep.join([*command['library_path'], environment.get('PATH', '')])
        print(f"{args.group} partition {command['partition']}", flush=True)
        if code := subprocess.run(command['argv'], env=environment).returncode:
            return code
    return 0


def acceptance(args):
    """Run one acceptance job against the built app with the prepared inputs."""
    release = Path(os.environ.get('CARGO_TARGET_DIR', 'target')).resolve() / 'release'
    prepared = RUN / layout.INPUTS
    cases = prepared / 'scenario-cases.json'
    sources = [argument for case in json.loads(cases.read_text()) for argument in ('--source', case['source'])]
    argv = [sys.executable, 'scripts/profiling/acceptance.py', '--job', args.job,
            *(['--change-gate'] if args.change_gate else []),
            *(['--slider-fixture', args.slider_fixture, '--slider-theme', args.slider_theme] if args.slider_fixture else []),
            '--binary', str(release / f'foveonic-gui{EXECUTABLE_SUFFIX}'), *sources,
            '--cases', str(cases), '--choice-cases', str(prepared / 'choice-cases.json'),
            '--fixtures', str(prepared / 'fixtures.json'), '--slider-cases', 'scripts/profiling/slider_cases.json',
            '--renderer', str(release / f'examples/profile_pipeline{EXECUTABLE_SUFFIX}'),
            '--reuse-slider-sessions', '--batch-image-verification', '--prune-verified-images',
            '--directory', str(RUN / 'acceptance' / args.name)]
    if args.trace_processor:
        argv += ['--trace-processor', str(Path.home() / args.trace_processor)]
    return subprocess.run(argv).returncode


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    handlers = {'check-tools': check_tools, 'init': init, 'checkout': checkout, 'reset': reset,
                'test-build': test_build, 'photographs': photographs, 'inputs': inputs, 'plan': plan, 'group': group, 'acceptance': acceptance}
    parsers = {name: commands.add_parser(name) for name in handlers}
    parsers['checkout'].add_argument('revision')
    parsers['group'].add_argument('group')
    parsers['group'].add_argument('--stripe', metavar='INDEX/COUNT', help='run every COUNTth test from the INDEXth')
    command = parsers['acceptance']
    command.add_argument('job', help='the acceptance catalog job')
    command.add_argument('name', help='the output folder under acceptance/ in the run folder')
    command.add_argument('--change-gate', action='store_true', help="use the change gate's selection")
    command.add_argument('--slider-fixture', help='narrow the slider matrix to this fixture')
    command.add_argument('--slider-theme', choices=('dark', 'light'), help='and to this theme')
    command.add_argument('--trace-processor', help='relative to home')
    args = parser.parse_args()
    if args.command == 'acceptance' and (args.slider_fixture is None) != (args.slider_theme is None):
        parser.error('--slider-fixture and --slider-theme go together')
    return handlers[args.command](args)


if __name__ == '__main__':
    sys.exit(main())
