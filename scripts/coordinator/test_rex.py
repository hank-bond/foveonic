"""Check how Rex answers become blocks, exit statuses, session lists and errors, with a stand-in for the Rex command."""

import json
import subprocess
import time
import unittest

from coordinator.rex import Rex, RexError, StepTimeout


def answering(*answers):
    """A runner that gives each call the next answer: (exit status, stdout), (exit status, stdout,
    seconds to take) or an exception to raise.
    """
    calls, remaining = [], list(answers)

    def run(argv, timeout, **options):
        calls.append(argv[3:])
        answer = remaining.pop(0)
        if isinstance(answer, BaseException):
            raise answer
        if len(answer) == 3:
            time.sleep(answer[2])
        return subprocess.CompletedProcess(argv, answer[0], answer[1], 'refused')
    return run, calls


class RexTests(unittest.TestCase):
    def test_a_command_starts_directly_in_its_folder_with_its_environment(self):
        runner, calls = answering((0, '{"block_ids": ["b1"]}'))
        block = Rex('rex', 'ssh://h', runner).run('s', ['cargo', 'test'], 'job/step', '/home/x/checkout', {'A': '1 2'})
        self.assertEqual(block, 'b1')
        self.assertEqual(calls, [['run', '-s', 's', '--keep-open', '--focus=false', '--shell=none', '--json',
                                  '--label', 'job/step', '--cwd', '/home/x/checkout', '--env', 'A=1 2', '--',
                                  'cargo', 'test']])

    def test_a_wait_returns_the_command_exit_status(self):
        runner, calls = answering((3, '{"exit_code": 3, "error": "exit status 3"}'))
        self.assertEqual(Rex('rex', 'ssh://h', runner).wait('s', 'b1', 60), (3, 'exit status 3'))
        self.assertEqual(calls, [['wait', '-s', 's', 'b1', '--json', '--for', '60s']])

    def test_a_command_a_signal_ended_has_a_failed_status_not_lost_contact(self):
        # What `rex wait --json` printed for `sh -c 'kill -SEGV $$'` on media-box (Rex 1.0.1).
        runner, _ = answering((1, '{"exit_code":-1,"error":"signal: segmentation fault (core dumped)"}'))
        self.assertEqual(Rex('rex', 'ssh://h', runner).wait('s', 'b1', 60),
                         (-1, 'signal: segmentation fault (core dumped)'))

    def test_a_wait_without_a_status_asks_the_process_whether_the_step_ended_ran_out_of_time_or_broke_off(self):
        # Ended after all: the process has its last exit.
        runner, calls = answering((1, ''), (0, '{"last_exit": {"exit_code": 0}, "home": "/home/x"}'))
        self.assertEqual(Rex('rex', 'ssh://h', runner).wait('s', 'b1', 60), (0, None))
        self.assertEqual(calls[1], ['block', 'call', '-s', 's', '-b', 'b1', 'process'])
        # Still running once the wait has lasted its limit.
        runner, _ = answering((1, '', 1.1), (0, '{"last_exit": null, "home": "/home/x"}'))
        with self.assertRaises(StepTimeout):
            Rex('rex', 'ssh://h', runner).wait('s', 'b1', 1)
        # Still running, but the wait broke off early, as when the link drops for a moment.
        runner, _ = answering((1, ''), (0, '{"last_exit": null, "home": "/home/x"}'))
        with self.assertRaisesRegex(RexError, 'broke off'):
            Rex('rex', 'ssh://h', runner).wait('s', 'b1', 60)
        # The host does not answer.
        runner, _ = answering((1, ''), (1, ''))
        with self.assertRaises(RexError):
            Rex('rex', 'ssh://h', runner).wait('s', 'b1', 60)

    def test_progress_is_the_output_length_and_the_reported_statuses_without_their_report_times(self):
        status = {'id': 'run/job', 'state': 'working', 'msg': '3/9 cases', 'progress': 33}
        runner, calls = answering((0, '{"content": "x", "total": 812, "eof": false, "id": 4}'),
                                  (0, json.dumps({'records': [{**status, 'updated_at': '2026-12-10T15:49:04Z'}]})))
        self.assertEqual(Rex('rex', 'ssh://h', runner).progress('s', 'b1'), (812, [status]))
        self.assertEqual(calls, [['block', 'call', '-s', 's', '-b', 'b1', 'format', '{"max_bytes": 1}'],
                                 ['block', 'call', '-s', 's', '-b', 'b1', 'program_status']])
        # Rex leaves the length out for an empty terminal.
        runner, _ = answering((0, '{"content": "", "eof": true}'), (0, '{"records": []}'))
        self.assertEqual(Rex('rex', 'ssh://h', runner).progress('s', 'b1'), (0, []))

    def test_several_files_go_to_a_folder_in_one_copy(self):
        runner, calls = answering((0, ''))
        Rex('rex', 'ssh://h', runner).copy_to('work/photographs/', 'a.x3f', 'b.x3f')
        self.assertEqual(calls, [['cp', 'a.x3f', 'b.x3f', ':work/photographs/']])

    def test_a_silent_request_a_refused_call_or_an_answer_without_json_is_lost_contact(self):
        runner, _ = answering(subprocess.TimeoutExpired('rex', 60))
        with self.assertRaises(RexError):
            Rex('rex', 'ssh://h', runner).new_session('label')
        runner, _ = answering((255, ''))
        with self.assertRaisesRegex(RexError, 'refused'):
            Rex('rex', 'ssh://h', runner).kill('a', 'b')
        runner, _ = answering((0, 'no json'))
        with self.assertRaisesRegex(RexError, 'no JSON'):
            Rex('rex', 'ssh://h', runner).run('s', ['true'], 'step')

    def test_sessions_lists_ids_and_labels(self):
        runner, calls = answering((0, '{"sessions": [{"session_id": "session:1", "label": "coord-x"},'
                                      ' {"session_id": "session:2"}]}'))
        self.assertEqual(Rex('rex', 'ssh://h', runner).sessions(), [('session:1', 'coord-x'), ('session:2', '')])
        self.assertEqual(calls, [['ls', '--json']])


if __name__ == '__main__':
    unittest.main()
