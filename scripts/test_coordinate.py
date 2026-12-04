"""Check that a run names what it left on a host and how to clean it up."""

import contextlib
import io
from pathlib import Path
import unittest

import coordinate
from coordinate import report_left_behind


class LeftBehindTests(unittest.TestCase):
    def test_each_left_behind_host_gets_its_cleanup_command_on_stderr_and_in_the_result(self):
        result = {'left_behind': {'linux': {'lock': 'work/host.lock', 'teardown': [['sh', 'display.sh', 'teardown']],
                                            'sessions': ['coord-run-a']}}}
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            report_left_behind(result, 'my hosts.json')
        script, registry = Path(coordinate.__file__).resolve(), Path('my hosts.json').resolve()
        command = f"python3 {script} cleanup --hosts '{registry}' --host linux"
        self.assertEqual(result['left_behind']['linux']['cleanup'], command)
        text = errors.getvalue()
        for part in ('work/host.lock may be held', 'sh display.sh teardown', 'coord-run-a', command):
            self.assertIn(part, text)


if __name__ == '__main__':
    unittest.main()
