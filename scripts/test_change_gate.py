"""Check change-gate step selection, environments and failure handling without building."""

import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

from change_gate import Gate, group_commands, native_arguments, require_pillow


def plan():
    command = {'group': 'foveonic-gpu', 'partition': 0, 'change_gate': True, 'argv': ['core-tests', '--ignored'],
               'unset_environment': ['FOVEONIC_STALE'], 'environment': {'FIXTURES': '/fixtures'},
               'library_path': ['/target/deps']}
    return {'commands': [command, {**command, 'group': 'capture_export-gpu-exiftool-originals', 'change_gate': False}]}


class ChangeGateTests(unittest.TestCase):
    def test_groups_get_the_planned_environment_and_only_selected_groups_run(self):
        with patch.dict(os.environ, {'FOVEONIC_STALE': '1', 'PATH': '/bin'}):
            commands = list(group_commands(plan()))
        self.assertEqual([name for name, _, _ in commands], ['foveonic-gpu-0'])
        _, argv, environment = commands[0]
        self.assertEqual(argv, ['core-tests', '--ignored'])
        self.assertNotIn('FOVEONIC_STALE', environment)
        self.assertEqual(environment['FIXTURES'], '/fixtures')
        self.assertEqual(environment['PATH'], os.pathsep.join(['/target/deps', '/bin']))
        unmarked = {'commands': [{**command, 'change_gate': False} for command in plan()['commands']]}
        with self.assertRaisesRegex(ValueError, 'no change-gate group'):
            list(group_commands(unmarked))

    def test_a_missing_pillow_stops_the_gate_before_any_step(self):
        with patch('importlib.util.find_spec', return_value=None):
            with self.assertRaisesRegex(ValueError, 'no Pillow'):
                require_pillow()

    def test_a_failing_step_is_recorded_and_stops_the_gate(self):
        with tempfile.TemporaryDirectory() as temporary, patch('builtins.print'):
            gate = Gate(Path(temporary))
            gate.run('first', [sys.executable, '-c', 'print("ok")'])
            with self.assertRaisesRegex(RuntimeError, 'second failed'):
                gate.run('second', [sys.executable, '-c', 'raise SystemExit(3)'])
            self.assertEqual([(step['name'], step['returncode']) for step in gate.steps],
                             [('first', 0), ('second', 3)])
            self.assertEqual(Path(gate.steps[0]['log']).read_text().strip(), 'ok')

    def test_native_journeys_use_every_prepared_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            inputs = Path(temporary)
            (inputs / 'scenario-cases.json').write_text(json.dumps([{'source': '/a.x3f'}, {'source': '/b.x3f'}]))
            (inputs / 'smoke-sources.json').write_text(json.dumps([{'source_requirement': 'tiger', 'source': '/t.x3f'}]))
            argv = native_arguments(inputs, Path('/target'), Path('/trace'), Path('/out'))
        self.assertEqual(argv[argv.index('--binary') + 1], str(Path('/target/release/foveonic-gui')))
        self.assertEqual([argv[i + 1] for i, arg in enumerate(argv) if arg == '--source'], ['/a.x3f', '/b.x3f'])
        self.assertEqual(argv[argv.index('--tiger-source') + 1], '/t.x3f')
        self.assertIn('--change-gate', argv)


if __name__ == '__main__':
    unittest.main()
