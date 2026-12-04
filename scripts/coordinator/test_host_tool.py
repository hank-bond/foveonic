"""Check the host tool's checkout leaves the Git index alone at the same clean revision, its plan group runner and stripes, and acceptance arguments."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from coordinator import host_tool
from coordinator.test_shipping import commit, git

TOOL = Path(__file__).with_name('host_tool.py')


def tool(cwd, *arguments, environment=None):
    return subprocess.run([sys.executable, str(TOOL), *arguments], cwd=cwd, capture_output=True, text=True,
                          env=environment)


class HostToolTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)

    def test_checkout_at_the_same_clean_revision_does_not_rewrite_the_index(self):
        # The core crate's build script watches the index, so a rewrite recompiles the workspace crates.
        git(self.folder, 'init', '-q')
        revision = commit(self.folder, 'a', 'one\n')
        index = self.folder / '.git/index'
        before = index.stat().st_mtime_ns
        result = tool(self.folder, 'checkout', revision)
        self.assertEqual((result.returncode, result.stdout.strip()), (0, f'already at {revision}'))
        self.assertEqual(index.stat().st_mtime_ns, before)
        (self.folder / 'a').write_text('edited\n')
        self.assertEqual(tool(self.folder, 'checkout', revision).returncode, 0)
        self.assertEqual((self.folder / 'a').read_text(), 'one\n')

    def test_a_group_runs_each_command_with_its_environment_and_stops_at_a_failure(self):
        run = self.folder / 'run'
        run.mkdir()
        script = 'import os, sys; print(os.environ.get("A"), os.environ.get("DROP")); sys.exit(int(sys.argv[1]))'
        def command(group, partition, code):
            return {'group': group, 'partition': partition, 'argv': [sys.executable, '-c', script, str(code)],
                    'unset_environment': ['DROP'], 'environment': {'A': 'set'}, 'library_path': [str(self.folder)]}
        (run / 'plan.json').write_text(json.dumps({'commands': [command('g', 0, 0), command('g', 1, 3),
                                                                command('g', 2, 0), command('other', 0, 0)]}))
        result = tool(self.folder, 'group', str(run), 'g', environment={**os.environ, 'DROP': 'x'})
        self.assertEqual(result.returncode, 3)
        self.assertEqual(result.stdout.split('\n'), ['g partition 0', 'set None', 'g partition 1', 'set None', ''])
        self.assertEqual(tool(self.folder, 'group', str(run), 'missing').returncode, 1)

    @unittest.skipIf(sys.platform == 'win32', 'uses echo as the prefix')
    def test_acceptance_runs_the_built_app_with_the_prepared_inputs_after_its_prefix(self):
        inputs = self.folder / 'run/inputs'
        inputs.mkdir(parents=True)
        (inputs / 'scenario-cases.json').write_text(json.dumps([{'source': 'a.x3f'}, {'source': 'b.x3f'}]))
        result = tool(self.folder, 'acceptance', 'run', 'slider-matrix', 'slider-gate', '--change-gate',
                      '--trace-processor', 'tools/tp', '--prefix=echo', '--prefix=-n',
                      environment={**os.environ, 'CARGO_TARGET_DIR': 'out'})
        self.assertEqual(result.returncode, 0)
        argv = result.stdout.split(' ')
        release = (self.folder / 'out/release').resolve()
        self.assertEqual(argv[:6], [sys.executable, 'scripts/profiling/acceptance.py', '--job', 'slider-matrix',
                                    '--change-gate', '--binary'])
        self.assertEqual(argv[6], str(release / 'foveonic-gui'))
        self.assertEqual(argv[7:11], ['--source', 'a.x3f', '--source', 'b.x3f'])
        self.assertIn(str(release / 'examples/profile_pipeline'), argv)
        self.assertEqual(argv[argv.index('--directory') + 1], str((self.folder / 'run/acceptance/slider-gate').resolve()))
        self.assertEqual(argv[-2:], ['--trace-processor', str(Path.home() / 'tools/tp')])


    def test_a_stripe_runs_every_nth_test_of_the_group_across_its_commands(self):
        commands = [{'group': 'g', 'tests': tests, 'argv': ['test-binary', *tests, '--ignored', '--exact']}
                    for tests in (['a', 'b', 'c'], ['d'], ['e', 'f'])]
        stripes = [host_tool.stripe(commands, index, 2) for index in range(2)]
        self.assertEqual([[c['tests'] for c in stripe] for stripe in stripes], [[['a', 'c'], ['e']], [['b'], ['d'], ['f']]])
        self.assertEqual(stripes[0][0]['argv'], ['test-binary', 'a', 'c', '--ignored', '--exact'])
        # Together the stripes cover every test exactly once.
        self.assertEqual(sorted(t for stripe in stripes for c in stripe for t in c['tests']), list('abcdef'))
        # A stripe can leave a command with no test, which is dropped.
        self.assertEqual([c['tests'] for c in host_tool.stripe(commands, 3, 4)], [['d']])
        with self.assertRaisesRegex(ValueError, 'do not start with its tests'):
            host_tool.stripe([{**commands[0], 'tests': ['z']}], 0, 1)

    @unittest.skipIf(sys.platform == 'win32', 'uses echo as the prefix')
    def test_a_slider_shard_narrows_the_fixtures_and_cases_to_one_fixture_and_theme(self):
        inputs = self.folder / 'run/inputs'
        inputs.mkdir(parents=True)
        (inputs / 'scenario-cases.json').write_text(json.dumps([{'source': 'a.x3f'}]))
        (inputs / 'fixtures.json').write_text(json.dumps([{'name': 'one'}, {'name': 'two'}]))
        cases = self.folder / 'scripts/profiling/slider_cases.json'
        cases.parent.mkdir(parents=True)
        cases.write_text(json.dumps([{'name': 'both'}, {'name': 'dark-only', 'themes': ['dark']}]))
        result = tool(self.folder, 'acceptance', 'run', 'slider-matrix', 'slider-matrix.two.light',
                      '--slider-fixture', 'two', '--slider-theme', 'light', '--prefix=echo')
        self.assertEqual(result.returncode, 0)
        argv = result.stdout.split()
        fixtures = Path(argv[argv.index('--fixtures') + 1])
        self.assertEqual(json.loads(fixtures.read_text()), [{'name': 'two'}])
        slider = Path(argv[argv.index('--slider-cases') + 1])
        self.assertEqual(json.loads(slider.read_text()), [{'name': 'both', 'themes': ['light']}])
        self.assertEqual(fixtures.parent, (self.folder / 'run/shards/slider-matrix.two.light').resolve())


if __name__ == '__main__':
    unittest.main()
