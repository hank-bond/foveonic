"""Run the checks required on every change on a macOS GPU host, stopping at the first failure."""

import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time

from setup_tests import cargo_target_directory

ROOT = Path(__file__).resolve().parents[1]
PROFILING = ROOT / 'scripts/profiling'
# The Python suites and the test stack, which matches the stack budget the contributing checks give
# test workers. The test coordinator reads the same file from the revision it tests.
SETTINGS = json.loads((ROOT / 'scripts/change_gate.json').read_text())
PYTHON_SUITES = SETTINGS['python_suites']
TEST_STACK = SETTINGS['test_stack']
# Clippy for the browser build, with the lints that keep target differences in `platform`.
BROWSER_LINT = SETTINGS['browser_lint']
# The browser build in Chrome for Testing, with the example originals.
WEB_CHECK = SETTINGS['web_check']


def require_pillow():
    """Fail before any step when this interpreter lacks Pillow.

    The Python suites run under this interpreter and skip export decoding without Pillow,
    so they would pass without checking it.
    """
    if importlib.util.find_spec('PIL') is None:
        raise ValueError(f'{sys.executable} has no Pillow. Run the gate with the shared test interpreter '
                         '(scripts/setup_tests.py --install prepares it)')


def group_commands(plan):
    """The plan's change-gate commands, each with the environment Cargo would give it.

    The ignored-test inventory marks which groups run on every change.
    """
    selected = [command for command in plan['commands'] if command['change_gate']]
    if not selected:
        raise ValueError('the test plan has no change-gate group')
    for command in selected:
        environment = {name: value for name, value in os.environ.items()
                       if name not in command['unset_environment']}
        environment.update(command['environment'], RUST_MIN_STACK=TEST_STACK)
        environment['PATH'] = os.pathsep.join([*command['library_path'], environment.get('PATH', '')])
        yield f"{command['group']}-{command['partition']}", command['argv'], environment


def native_arguments(inputs, target, trace_processor, directory):
    """Acceptance arguments for the change-gate jobs, using prepared inputs.

    The gate runs on macOS, so the app has no executable suffix.
    """
    cases = inputs / 'scenario-cases.json'
    sources = [argument for case in json.loads(cases.read_text()) for argument in ('--source', case['source'])]
    # Acceptance takes the source each smoke job requires as --REQUIREMENT-source.
    sources += [argument for entry in json.loads((inputs / 'smoke-sources.json').read_text())
                for argument in (f"--{entry['source_requirement']}-source", entry['source'])]
    return [sys.executable, str(PROFILING / 'acceptance.py'), '--change-gate',
            '--binary', str(target / 'release/foveonic-gui'), *sources,
            '--cases', str(cases), '--choice-cases', str(inputs / 'choice-cases.json'),
            '--fixtures', str(inputs / 'fixtures.json'),
            '--slider-cases', str(PROFILING / 'slider_cases.json'),
            '--renderer', str(target / 'release/examples/profile_pipeline'),
            '--trace-processor', str(trace_processor),
            '--batch-image-verification', '--prune-verified-images',
            '--directory', str(directory)]


class Gate:
    def __init__(self, directory):
        self.directory = directory
        self.steps = []

    def run(self, name, argv, environment=None, stdout=None):
        """Run one step with its own log. Raises on failure so later steps never run."""
        log = self.directory / f'{len(self.steps):02}-{name}.log'
        started = time.monotonic()
        with log.open('w') as stream:
            code = subprocess.run(argv, cwd=ROOT, env=environment, stderr=stream,
                                  stdout=stream if stdout is None else stdout).returncode
        step = {'name': name, 'argv': [str(arg) for arg in argv], 'returncode': code,
                'seconds': round(time.monotonic() - started, 1), 'log': str(log)}
        self.steps.append(step)
        print(f"{name}: {'passed' if code == 0 else 'FAILED'} in {step['seconds']} s", flush=True)
        if code:
            raise RuntimeError(f'{name} failed; see {log}')


def run(gate, trace_processor):
    directory = gate.directory
    for suite in PYTHON_SUITES:
        gate.run('python-' + suite.replace('/', '-'),
                 [sys.executable, '-m', 'unittest', 'discover', '-s', suite, '-p', 'test_*.py'])
    gate.run('browser-lint', BROWSER_LINT['argv'], {**os.environ, **BROWSER_LINT['environment']})
    gate.run('web-check', [sys.executable, WEB_CHECK, '--evidence', str(directory / 'web-check')])
    cargo = ['cargo', '--locked', '--offline']
    gate.run('build', [*cargo, 'build', '--release', '--workspace', '--bin', 'foveonic-gui',
                       '--example', 'profile_pipeline'])
    compiler = directory / 'compiler.jsonl'
    with compiler.open('w') as stdout:
        gate.run('build-tests', [*cargo, 'test', '--release', '--workspace', '--no-run',
                                 '--message-format=json'], stdout=stdout)
    stack = {**os.environ, 'RUST_MIN_STACK': TEST_STACK}
    gate.run('workspace-tests', [*cargo, 'test', '--release', '--workspace', '--', '--test-threads=1'], stack)
    # Selecting the example across the workspace keeps the workspace's dependency
    # features, so its tests reuse the build instead of compiling dependencies again.
    gate.run('renderer-tests', [*cargo, 'test', '--release', '--workspace', '--example', 'profile_pipeline',
                                '--', '--test-threads=1'], stack)
    inputs = directory / 'inputs'
    plan = directory / 'plan.json'
    fixtures = inputs / 'rust-fixtures'
    try:
        gate.run('inputs', [sys.executable, str(PROFILING / 'prepare_inputs.py'), '--offline',
                            '--rust-fixtures', '--directory', str(inputs)])
        gate.run('plan', [sys.executable, str(PROFILING / 'rust_test_inventory.py'),
                          '--compiler-json', str(compiler), '--fixture-dir', str(fixtures / 'standard'),
                          '--merrill-fixture-dir', str(fixtures / 'merrill_high_only'), '--output', str(plan)])
        for name, argv, environment in group_commands(json.loads(plan.read_text())):
            gate.run(name, argv, environment)
    finally:
        # Full-size copies of the originals. The plan keeps their hashes.
        shutil.rmtree(fixtures, ignore_errors=True)
    gate.run('native', native_arguments(inputs, cargo_target_directory(), trace_processor,
                                        directory / 'acceptance'))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--directory', type=Path, required=True, help='new output directory')
    parser.add_argument('--trace-processor', type=Path, required=True,
                        help='local Perfetto Trace Processor for the journeys that record captures')
    args = parser.parse_args()
    try:
        require_pillow()
    except ValueError as error:
        parser.exit(1, str(error) + '\n')
    directory = args.directory.resolve()
    directory.mkdir(parents=True, exist_ok=False)
    gate = Gate(directory)
    started = time.monotonic()
    failure = None
    try:
        run(gate, args.trace_processor.resolve(strict=True))
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        failure = str(error)
    report = {'passed': failure is None, 'failure': failure,
              'seconds': round(time.monotonic() - started, 1), 'steps': gate.steps}
    (directory / 'change-gate.json').write_text(json.dumps(report, indent=2) + '\n')
    print(('passed' if failure is None else 'FAILED: ' + failure) + f" in {report['seconds']} s")
    return 0 if failure is None else 1


if __name__ == '__main__':
    sys.exit(main())
