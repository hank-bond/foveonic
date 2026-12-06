"""Run coordinator steps on a test host: check tools, update the checkout, prepare inputs and run tests.

The coordinator copies this file and layout.py into the host's tools folder every run, so it works with
whatever revision is under test. It runs from the checkout and uses only the standard library, apart
from the tested revision's own test planner.
"""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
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
# When the coordinator names the run and the step in the environment (layout.STATUS_RUN and
# STATUS_TASK), the tool reports the step's state to the terminal as a Rex program status (OSC 7501)
# under the run's id, for display only.
STATUS_APP = 'foveonic'
STATUS_SEGMENT = re.compile(r'[A-Za-z0-9_.+-]{1,32}')
STATUS_POLL_SECONDS = 5
# A libtest outcome ends a line, after the test's name, or alone when the test printed output
# between its name and its outcome (`--nocapture`).
TEST_OUTCOME = re.compile(rb'^(?:test .* \.\.\. )?(ok|FAILED|ignored)\r?$')


def status_segment(name):
    """`name` as one status id segment, shortened with a digest when it does not fit."""
    if STATUS_SEGMENT.fullmatch(name):
        return name
    return re.sub(r'[^A-Za-z0-9_.+-]', '_', name)[:23] + '-' + hashlib.sha1(name.encode()).hexdigest()[:8]


def report_status(state, message, progress=None):
    run, task = os.environ.get(layout.STATUS_RUN), os.environ.get(layout.STATUS_TASK)
    if not (run and task):
        return
    def encode(text):
        return base64.b64encode(text.encode()).decode()
    fields = [f'state={state}', f'id={status_segment(run)}/{status_segment(task)}', f'app={STATUS_APP}',
              f'title={encode(task)}', f'msg={encode(message)}',
              *([f'progress={int(progress)}'] if progress is not None else [])]
    sys.stdout.write(f"\x1b]7501;{':'.join(fields)}\x1b\\")
    sys.stdout.flush()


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
        commands = stripe(commands, args.stripe)
        print(f"{args.group} stripe {args.stripe}: {sum(len(command['tests']) for command in commands)} tests")
    total, outcomes, code = sum(len(command['tests']) for command in commands), {}, 0

    def count(line):
        if match := TEST_OUTCOME.match(line):
            outcome = match.group(1).decode()
            outcomes[outcome] = outcomes.get(outcome, 0) + 1
            report_status('working', test_counts(outcomes, total), 100 * sum(outcomes.values()) / total)

    for command in commands:
        environment = {name: value for name, value in os.environ.items()
                       if name not in command['unset_environment']}
        environment.update(command['environment'])
        environment['PATH'] = os.pathsep.join([*command['library_path'], environment.get('PATH', '')])
        print(f"{args.group} partition {command['partition']}", flush=True)
        if code := passing_through(command['argv'], environment, count):
            break
    return code, test_counts(outcomes, total)


def test_counts(outcomes, total):
    failed = f", {outcomes['FAILED']} failed" if outcomes.get('FAILED') else ''
    return f'{sum(outcomes.values())}/{total} tests{failed}'


def passing_through(argv, environment, read_line):
    """Run `argv`, passing its output through as it arrives and handing each finished line to
    `read_line`. Passing through partial lines keeps the running test's name on screen.
    """
    with subprocess.Popen(argv, env=environment, stdout=subprocess.PIPE) as process:
        pending = b''
        while chunk := process.stdout.read1():
            sys.stdout.buffer.write(chunk)
            sys.stdout.buffer.flush()
            *lines, pending = (pending + chunk).split(b'\n')
            for line in lines:
                read_line(line)
        if pending:
            read_line(pending)
    return process.returncode


def acceptance(args):
    """Run one acceptance job against the built app with the prepared inputs."""
    release = Path(os.environ.get('CARGO_TARGET_DIR', 'target')).resolve() / 'release'
    prepared = RUN / layout.INPUTS
    cases = prepared / 'scenario-cases.json'
    sources = [argument for case in json.loads(cases.read_text()) for argument in ('--source', case['source'])]
    argv = [sys.executable, 'scripts/profiling/acceptance.py', '--job', args.job,
            *(['--change-gate'] if args.change_gate else []),
            *(['--slider-stripe', args.slider_stripe] if args.slider_stripe else []),
            '--binary', str(release / f'foveonic-gui{EXECUTABLE_SUFFIX}'), *sources,
            '--cases', str(cases), '--choice-cases', str(prepared / 'choice-cases.json'),
            '--fixtures', str(prepared / 'fixtures.json'), '--slider-cases', 'scripts/profiling/slider_cases.json',
            '--renderer', str(release / f'examples/profile_pipeline{EXECUTABLE_SUFFIX}'),
            *smoke_source_arguments(prepared),
            '--batch-image-verification', '--prune-verified-images',
            '--directory', str(RUN / 'acceptance' / args.name)]
    if args.trace_processor:
        argv += ['--trace-processor', str(Path.home() / args.trace_processor)]
    directory = RUN / 'acceptance' / args.name
    process = subprocess.Popen(argv)
    while process.poll() is None:
        report_status('working', *acceptance_progress(directory))
        try:
            process.wait(timeout=STATUS_POLL_SECONDS)
        except subprocess.TimeoutExpired:
            pass
    return process.returncode, acceptance_progress(directory)[0]


def smoke_source_arguments(prepared):
    """`--REQUIREMENT-source PATH` for each prepared source a smoke job requires. Revisions
    before smoke-sources.json was declared prepare none.
    """
    path = prepared / 'smoke-sources.json'
    if not path.exists():
        return []
    return [argument for entry in json.loads(path.read_text())
            for argument in (f"--{entry['source_requirement']}-source", entry['source'])]


def acceptance_progress(directory):
    """A message and percentage from the reports the acceptance run has written so far: its finished
    jobs and, for a slider job, its finished cases."""
    def read(path):
        try:
            return json.loads(path.read_text())
        except (OSError, ValueError):
            return None
    parts, progress = [], None
    if (report := read(directory / 'acceptance.json')) and len(selected := report.get('selected_job_ids', ())) > 1:
        parts.append(f"{len(report.get('jobs', ()))}/{len(selected)} jobs")
        progress = 100 * len(report.get('jobs', ())) / len(selected)
    for path in sorted(directory.glob('*/behavioral-report.json')):
        if (slider := read(path)) and slider.get('selected_runs'):
            finished, total = len(slider['results']), slider['selected_runs']
            failed = sum(not row['passed'] for row in slider['results'])
            parts.append(f"{path.parent.name} {finished}/{total} cases" + (f', {failed} failed' if failed else ''))
            if progress is None:
                progress = 100 * finished / total
    return ', '.join(parts) or 'running', progress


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
    command.add_argument('--slider-stripe', metavar='INDEX/COUNT', help="one stripe of the slider matrix's selection")
    command.add_argument('--trace-processor', help='relative to home')
    args = parser.parse_args()
    report_status('working', 'running')
    # A command returns its exit status, or that and a message for its final status.
    outcome = handlers[args.command](args)
    code, message = outcome if isinstance(outcome, tuple) else (outcome, f'exit code {outcome}' if outcome else 'finished')
    report_status('error' if code else 'done', message, None if code else 100)
    return code


if __name__ == '__main__':
    sys.exit(main())
