"""Check the host tool's checkout leaves the Git index alone at the same clean revision, and its plan group runner."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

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


if __name__ == '__main__':
    unittest.main()
