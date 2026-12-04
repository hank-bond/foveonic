"""Check the host tool in a work folder laid out as on a host: its tool check, Git setup, idempotent
checkout, plan groups and stripes, and acceptance arguments.
"""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from coordinator import layout
from coordinator.test_shipping import commit, git

HERE = Path(__file__).parent
PROFILING = HERE.parent / 'profiling'
# A stand-in for the tested revision's acceptance runner that prints the arguments it was given.
PRINT_ARGUMENTS = 'import json, sys; print(json.dumps(sys.argv[1:]))\n'


class HostToolTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.work = Path(temporary.name).resolve()
        tools = self.work / layout.TOOLS
        tools.mkdir()
        for name in (layout.HOST_TOOL, 'layout.py'):
            shutil.copy(HERE / name, tools / name)
        self.checkout = self.work / layout.CHECKOUT
        self.checkout.mkdir()
        self.run_folder = self.work / layout.RUN
        self.run_folder.mkdir()

    def tool(self, *arguments, environment=None):
        return subprocess.run([sys.executable, str(self.work / layout.TOOLS / layout.HOST_TOOL), *arguments],
                              cwd=self.checkout, capture_output=True, text=True, env=environment)

    def test_the_tool_check_names_every_missing_tool(self):
        result = self.tool('check-tools', environment={**os.environ, 'PATH': str(self.work)})
        self.assertEqual(result.returncode, 1)
        self.assertIn('missing: git', result.stdout.splitlines())
        self.assertIn('missing: cargo', result.stdout.splitlines())

    def test_init_makes_a_repository_that_keeps_the_repository_line_endings(self):
        self.assertEqual(self.tool('init').returncode, 0)
        self.assertEqual(git(self.checkout, 'config', 'core.autocrlf'), 'false')
        # Running it again on the existing checkout is harmless.
        self.assertEqual(self.tool('init').returncode, 0)

    def test_checkout_at_the_same_clean_revision_does_not_rewrite_the_index(self):
        # The core crate's build script watches the index, so a rewrite recompiles the workspace crates.
        git(self.checkout, 'init', '-q')
        revision = commit(self.checkout, 'a', 'one\n')
        index = self.checkout / '.git/index'
        before = index.stat().st_mtime_ns
        result = self.tool('checkout', revision)
        self.assertEqual((result.returncode, result.stdout.strip()), (0, f'already at {revision}'))
        self.assertEqual(index.stat().st_mtime_ns, before)
        (self.checkout / 'a').write_text('edited\n')
        self.assertEqual(self.tool('checkout', revision).returncode, 0)
        self.assertEqual((self.checkout / 'a').read_text(), 'one\n')

    def write_plan(self, *commands):
        (self.run_folder / 'plan.json').write_text(json.dumps({'commands': list(commands)}))

    def test_a_group_runs_each_command_with_its_environment_and_stops_at_a_failure(self):
        script = 'import os, sys; print(os.environ.get("A"), os.environ.get("DROP")); sys.exit(int(sys.argv[1]))'

        def command(group, partition, code):
            return {'group': group, 'partition': partition, 'argv': [sys.executable, '-c', script, str(code)],
                    'unset_environment': ['DROP'], 'environment': {'A': 'set'}, 'library_path': [str(self.work)]}
        self.write_plan(command('g', 0, 0), command('g', 1, 3), command('g', 2, 0), command('other', 0, 0))
        result = self.tool('group', 'g', environment={**os.environ, 'DROP': 'x'})
        self.assertEqual(result.returncode, 3)
        self.assertEqual(result.stdout.split('\n'), ['g partition 0', 'set None', 'g partition 1', 'set None', ''])
        self.assertEqual(self.tool('group', 'missing').returncode, 1)

    @unittest.skipIf(sys.platform == 'win32', 'runs a script as the test binary')
    def test_a_stripe_uses_the_tested_revision_planner(self):
        planner = self.checkout / 'scripts/profiling'
        planner.mkdir(parents=True)
        for name in ('rust_test_inventory.py', 'file_hash.py'):
            shutil.copy(PROFILING / name, planner / name)
        binary = self.work / 'test-binary'
        binary.write_text(f'#!{sys.executable}\n{PRINT_ARGUMENTS}')
        binary.chmod(0o755)
        self.write_plan({'group': 'g', 'partition': 0, 'resource': 'gpu', 'tests': ['a', 'b', 'c'],
                         'argv': [str(binary), 'a', 'b', 'c', '--ignored'], 'unset_environment': [],
                         'environment': {}, 'library_path': []})
        result = self.tool('group', 'g', '--stripe', '1/2')
        self.assertEqual(result.returncode, 0, result.stderr)
        lines = result.stdout.splitlines()
        self.assertEqual(lines[0], 'g stripe 1/2: 1 tests')
        self.assertEqual(json.loads(lines[-1]), ['b', '--ignored', '--exact', '--test-threads=1'])

    def test_acceptance_runs_the_built_app_with_the_prepared_inputs(self):
        runner = self.checkout / 'scripts/profiling/acceptance.py'
        runner.parent.mkdir(parents=True)
        runner.write_text(PRINT_ARGUMENTS)
        inputs = self.run_folder / 'inputs'
        inputs.mkdir()
        (inputs / 'scenario-cases.json').write_text(json.dumps([{'source': 'a.x3f'}, {'source': 'b.x3f'}]))
        result = self.tool('acceptance', 'slider-matrix', 'slider-matrix.two.light', '--slider-fixture', 'two',
                           '--slider-theme', 'light', '--trace-processor', 'tools/tp',
                           environment={**os.environ, 'CARGO_TARGET_DIR': 'out'})
        self.assertEqual(result.returncode, 0, result.stderr)
        argv = json.loads(result.stdout)
        release = self.checkout / 'out/release'
        self.assertEqual(argv[:6], ['--job', 'slider-matrix', '--slider-fixture', 'two', '--slider-theme', 'light'])
        self.assertEqual(argv[argv.index('--binary') + 1], str(release / f'foveonic-gui{layout_suffix()}'))
        self.assertEqual(argv[8:12], ['--source', 'a.x3f', '--source', 'b.x3f'])
        self.assertEqual(argv[argv.index('--fixtures') + 1], str(inputs / 'fixtures.json'))
        self.assertEqual(argv[argv.index('--directory') + 1], str(self.run_folder / 'acceptance/slider-matrix.two.light'))
        self.assertEqual(argv[-2:], ['--trace-processor', str(Path.home() / 'tools/tp')])
        self.assertNotEqual(self.tool('acceptance', 'slider-matrix', 'x', '--slider-fixture', 'two').returncode, 0)


def layout_suffix():
    return '.exe' if sys.platform == 'win32' else ''


if __name__ == '__main__':
    unittest.main()
