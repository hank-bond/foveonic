"""Run the host runner against a local stand-in for Rex that executes POSIX scripts in a temporary home."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from coordinator.jobs import Job, Step
from coordinator.runner import HostRun
from coordinator.rex import RexError
from coordinator.shells import LOCK_HELD, SHELLS
from coordinator.test_jobs import REGISTRY


class LocalRex:
    """Runs each terminal's argv as a local process with HOME set to a temporary folder.

    `fail_capture` names a block whose capture raises, as when Rex loses its connection.
    """

    def __init__(self, home, fail_capture=None):
        self.home, self.outputs, self.sessions, self.killed, self.copied = home, {}, [], [], []
        self.fail_capture = fail_capture

    def new_session(self, label):
        self.sessions.append(label)
        return label

    def run(self, session, argv, timeout):
        result = subprocess.run(argv, cwd=self.home, env={**os.environ, 'HOME': str(self.home)},
                                capture_output=True, text=True, timeout=timeout)
        block = f'block-{len(self.outputs)}'
        self.outputs[block] = result.stdout + result.stderr
        return result.returncode, block

    def capture(self, session, block):
        if block == self.fail_capture:
            raise RexError('connection lost')
        return self.outputs[block]

    def copy_to(self, local, remote):
        self.copied.append((local, remote))

    def kill(self, session):
        self.killed.append(session)


def job(*steps):
    return Job('local', frozenset({'macos'}), frozenset(), 'host', lambda platform: list(steps))


@unittest.skipIf(sys.platform == 'win32', 'runs POSIX shell scripts')
class HostRunTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.home = Path(temporary.name)
        self.rex = LocalRex(self.home)
        self.host = REGISTRY.host('mac')
        self.run_ = HostRun(self.host, self.rex, self.home / 'results', 'run1', log=lambda line: None)

    def test_steps_run_in_the_checkout_with_their_environment_and_stop_at_the_first_failure(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        steps = [Step('where', ('sh', '-c', 'pwd; echo "$CARGO_TARGET_DIR $EXTRA"'), {'EXTRA': 'x y'}),
                 Step('fails', ('sh', '-c', 'exit 4')), Step('never', ('true',))]
        report = self.run_.job(job(*steps))
        self.assertEqual([step['returncode'] for step in report['steps']], [0, 4])
        self.assertEqual(report['planned_steps'], 3)
        lines = Path(report['steps'][0]['log']).read_text().splitlines()
        self.assertEqual(Path(lines[0]).resolve(), (self.home / 'work/checkout').resolve())
        self.assertEqual(lines[1], '../target x y')
        self.assertEqual(self.rex.killed, ['coord-run1-local'])

    def test_a_held_lock_leaves_the_host_busy_and_untouched(self):
        lock = self.home / self.host.lock
        lock.mkdir(parents=True)
        (lock / 'owner.json').write_text('{"owner": "someone else"}\n')
        report = self.run_.run([job(Step('never', ('true',)))], 'abc', 'refs/x', 'bundle', {'owner': 'me'})
        self.assertEqual(report['status'], 'busy')
        self.assertIn('someone else', report['reason'])
        self.assertEqual(report['jobs'], [])
        self.assertEqual(self.rex.copied, [])
        self.assertTrue(lock.is_dir())
        self.assertEqual(self.rex.killed, ['coord-run1-prepare'])

    def test_a_failed_preparation_still_releases_the_lock(self):
        # The fake bundle cannot be fetched, so preparation fails after init and the copy.
        report = self.run_.run([job()], 'abc', 'refs/x', 'bundle', {'owner': 'me'})
        self.assertEqual(report['status'], 'error')
        self.assertIn('fetch', report['reason'])
        self.assertEqual(self.rex.copied, [('bundle', 'work/revision.bundle')])
        self.assertEqual(report['unlock']['returncode'], 0)
        self.assertFalse((self.home / self.host.lock).exists())

    def test_the_lock_script_records_its_owner_and_refuses_a_second_taker(self):
        shell = SHELLS['macos']
        held = self.run_.step('s', 'prepare', 'lock', shell.lock(self.host.lock, json.dumps({'owner': 'me'})))
        self.assertEqual(held['returncode'], 0)
        again = self.run_.step('s', 'prepare', 'lock2', shell.lock(self.host.lock, '{}'))
        self.assertEqual(again['returncode'], LOCK_HELD)
        self.assertEqual(json.loads((self.home / self.host.lock / 'owner.json').read_text()), {'owner': 'me'})

    def test_a_lock_that_cannot_be_created_is_an_error_not_busy(self):
        (self.home / 'work').write_text('a file where the lock folder belongs')
        report = self.run_.run([job()], 'abc', 'refs/x', 'bundle', {'owner': 'me'})
        self.assertEqual(report['status'], 'error')

    def jobs_run(self, jobs):
        """Run jobs on a prepared host, skipping the Git preparation the fake bundle cannot satisfy."""
        self.run_.prepare = lambda session, revision, ref, bundle: [{'name': 'prepared', 'returncode': 0}]
        return self.run_.run(jobs, 'abc', 'refs/x', 'bundle', {'owner': 'me'})

    def test_jobs_run_while_the_lock_is_held_and_it_is_released_afterwards(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        report = self.jobs_run([job(Step('locked', ('test', '-d', '../host.lock')))])
        self.assertEqual(report['status'], 'ran')
        self.assertEqual(report['jobs'][0]['steps'][0]['returncode'], 0)
        self.assertFalse((self.home / self.host.lock).exists())
        self.assertEqual(self.rex.killed, ['coord-run1-prepare', 'coord-run1-local', 'coord-run1-unlock'])

    def test_a_rex_failure_in_one_job_keeps_finished_jobs_and_runs_the_rest(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        # Blocks: 0 lock, 1 first job's step, 2 the step whose capture fails, 3 last job, 4 unlock.
        self.rex.fail_capture = 'block-2'
        first, broken, last = (Job(name, frozenset({'macos'}), frozenset(), 'host',
                                   lambda platform: [Step('ok', ('true',))]) for name in ('first', 'broken', 'last'))
        report = self.jobs_run([first, broken, last])
        self.assertEqual([job['id'] for job in report['jobs']], ['first', 'broken', 'last'])
        self.assertEqual([len(job['steps']) for job in report['jobs']], [1, 0, 1])
        self.assertIn('connection lost', report['jobs'][1]['error'])
        self.assertFalse((self.home / self.host.lock).exists())
        self.assertIn('coord-run1-broken', self.rex.killed)

if __name__ == '__main__':
    unittest.main()
