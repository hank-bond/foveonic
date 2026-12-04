"""Check how Rex answers become exit statuses, session lists and errors, with a stand-in for the Rex command."""

import subprocess
import unittest

from coordinator.rex import Rex, RexError, StepTimeout


def answering(*answers):
    """A runner that gives each call the next answer: (exit status, stdout) or an exception to raise."""
    calls, remaining = [], list(answers)

    def run(argv, timeout, **options):
        calls.append(argv[3:])
        answer = remaining.pop(0)
        if isinstance(answer, BaseException):
            raise answer
        return subprocess.CompletedProcess(argv, answer[0], answer[1], 'refused')
    return run, calls


class RexTests(unittest.TestCase):
    def test_a_step_reports_its_own_exit_status(self):
        runner, calls = answering((0, '{"block_ids": ["b1"]}'), (0, '{"exit_code": 3}'))
        self.assertEqual(Rex('rex', 'ssh://h', runner).run('s', ['false'], 60), (3, 'b1'))
        self.assertEqual([call[0] for call in calls], ['run', 'wait'])

    def test_a_step_past_its_limit_is_a_timeout_but_a_silent_request_is_lost_contact(self):
        runner, _ = answering(subprocess.TimeoutExpired('rex', 60))
        with self.assertRaises(StepTimeout):
            Rex('rex', 'ssh://h', runner).run('s', ['sleep', '99'], 60)
        runner, _ = answering(subprocess.TimeoutExpired('rex', 60))
        with self.assertRaises(RexError):
            Rex('rex', 'ssh://h', runner).new_session('label')

    def test_a_refused_call_or_a_run_without_a_terminal_is_lost_contact(self):
        runner, _ = answering((255, ''))
        with self.assertRaisesRegex(RexError, 'refused'):
            Rex('rex', 'ssh://h', runner).kill('a', 'b')
        runner, _ = answering((255, 'no json'))
        with self.assertRaisesRegex(RexError, 'started no terminal'):
            Rex('rex', 'ssh://h', runner).run('s', ['true'], 60)

    def test_sessions_lists_ids_and_labels(self):
        runner, calls = answering((0, '{"sessions": [{"session_id": "session:1", "label": "coord-x"},'
                                      ' {"session_id": "session:2"}]}'))
        self.assertEqual(Rex('rex', 'ssh://h', runner).sessions(), [('session:1', 'coord-x'), ('session:2', '')])
        self.assertEqual(calls, [['ls', '--json']])


if __name__ == '__main__':
    unittest.main()
