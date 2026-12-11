"""Run the host runner against a local stand-in for Rex that runs each command in a temporary home."""

from concurrent.futures import ThreadPoolExecutor
import dataclasses
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

from coordinator.jobs import STAGES, Job, Placement, Plan, Stage, Step, acceptance_jobs
from coordinator.layout import (BUILDS, CHECKOUT, TARGET, TEMPORARY, FIXTURES, INPUTS, LOCK, LOCK_OWNER, RUN, STATUS_TASK, TOOLS, WORK_FOLDER,
                                in_work_folder)
from coordinator.report import merge
from coordinator.rex import RexError, StepTimeout
from coordinator.runner import (CLOCK_TOLERANCE_SECONDS, RUN_FILES, RECONNECT_FIRST_PAUSE, RECONNECT_SECONDS, RESTORE_ATTEMPTS, RESTORE_RETRY_SECONDS,
                                LOCK_HELD_ELSEWHERE, PREPARE, STALL_POLL_SECONDS, STALL_SECONDS, STEP_SECONDS, STEP_TIMED_OUT,
                                HostRun, bootstrap, move)
from coordinator.shards import ShardPool
from coordinator.test_jobs import host as host_row, registry

LOCK_PATH = in_work_folder(LOCK)
RUN_FILES_PATHS = list(RUN_FILES)


def marked(argv, mark):
    return mark in argv


class LocalRex:
    """Runs each terminal's argv as a local process with HOME set to a temporary folder, from its cwd or home.

    Each fault is a predicate on a command's argv. `lose_contact_on` makes that command's run lose
    contact, as when the network drops: that call and the next `refusals` calls of any
    kind raise RexError, then Rex answers again. `timeout_on` makes a command run past its limit,
    and `fail_capture_on` makes reading its output back raise `capture_error`.
    """

    def __init__(self, home):
        self.home, self.labels, self.block_labels, self.killed, self.copied = home, [], [], [], []
        self.environments = {}
        # Blocks started and sessions killed, in order: ('run', session, label) and ('kill', session).
        self.events = []
        # Waits for the commands `waits_fail_on` picks that lose contact before the next one answers,
        # as when a link drops for a while.
        self.failed_waits, self.waits_fail_on = 0, lambda argv: True
        self.lose_contact_on = self.timeout_on = self.fail_capture_on = lambda argv: False
        self.capture_error, self.refusals, self.refused = RexError('connection lost'), float('inf'), 0
        # Called with a wait's limit when the wait runs out, so a test's clock can move with it.
        self.elapse = lambda seconds: None
        # Blocks by ID: (argv, exit status, output). Sessions the server holds, by ID; their IDs are their labels.
        self.blocks, self.open = {}, {}

    def reach(self):
        if self.refused:
            self.refused += 1
            if self.refused > self.refusals + 1:
                self.refused = 0
            else:
                raise RexError('agent refused operation')

    def sessions(self):
        self.reach()
        return [(session, session) for session in self.open]

    def new_session(self, label):
        self.reach()
        self.labels.append(label)
        self.open[label] = label
        return label

    def run(self, session, argv, label, cwd=None, environment=None):
        self.reach()
        self.block_labels.append(label)
        self.environments[label] = environment or {}
        self.events.append(('run', session, label))
        if self.lose_contact_on(argv):
            self.lose_contact_on, self.refused = lambda argv: False, 1
            raise RexError('agent refused operation')
        block = f'block-{len(self.blocks)}'
        if self.timeout_on(argv):
            self.blocks[block] = (argv, None, '')
            return block
        result = subprocess.run(argv, cwd=cwd or self.home,
                                env={**os.environ, 'HOME': str(self.home), **(environment or {})},
                                capture_output=True, text=True)
        self.blocks[block] = (argv, result.returncode, result.stdout + result.stderr)
        return block

    def wait(self, session, block, limit):
        self.reach()
        argv, code, _ = self.blocks[block]
        if self.failed_waits and self.waits_fail_on(argv):
            self.failed_waits -= 1
            raise RexError('server went away: operation timed out')
        if code is None:
            self.elapse(limit)
            raise StepTimeout('ran over')
        # As Rex reports it: a signal's end is status -1 with the signal named.
        return (-1, f'signal: {-code}') if code < 0 else (code, f'exit status {code}' if code else None)

    def process(self, session, block):
        self.reach()
        return {'home': str(self.home), 'last_exit': None}

    def progress(self, session, block):
        self.reach()
        return len(self.blocks[block][2]), []

    def capture(self, session, block):
        self.reach()
        argv, _, output = self.blocks[block]
        if self.fail_capture_on(argv):
            raise self.capture_error
        return output

    def copy_to(self, remote, *local):
        self.reach()
        target = self.home / remote
        folder = target if remote.endswith('/') else target.parent
        if not folder.is_dir() or any(not Path(path).is_file() for path in local):
            raise RexError(f'cannot copy to {remote}')
        for path in local:
            shutil.copy(path, target)
            self.copied.append(remote + Path(path).name if remote.endswith('/') else remote)

    def copy_from(self, remote, local):
        self.reach()
        source = self.home / remote
        if not source.is_file():
            raise RexError(f'no file {remote}')
        Path(local).write_bytes(source.read_bytes())

    def kill(self, *sessions):
        self.reach()
        # Rex finds every session before it ends any of them.
        if unknown := [session for session in sessions if session not in self.open]:
            raise RexError(f'no such session {unknown[0]}')
        for session in sessions:
            del self.open[session]
            self.killed.append(session)
            self.events.append(('kill', session))


class FakeShipment:
    """Writes a file that is not a bundle, so a fetch from it fails."""
    revision, ref = 'abc', 'refs/x'

    def __init__(self, kind='full'):
        self.bases, self.kind = [], kind

    def bundle(self, base, path):
        self.bases.append(base)
        if self.kind == 'present':
            return {'kind': 'present', 'base': base, 'bytes': 0, 'refs': []}
        Path(path).write_text('not a bundle')
        return {'kind': self.kind, 'base': base, 'bytes': 12, 'refs': [self.ref]}


def job(*steps, name='local', stages=()):
    return Job(name, frozenset({'macos'}), frozenset(), lambda host: list(steps), stages=stages)


def step(name, *argv):
    return Step(name, argv or ('true', name))


@unittest.skipIf(sys.platform == 'win32', 'runs POSIX commands')
class HostRunTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.home = Path(temporary.name).resolve()
        self.work = self.home / WORK_FOLDER
        self.rex = LocalRex(self.home)
        self.host = registry(host_row('mac', 'macos')).host('mac')
        self.shipment = FakeShipment()
        # A clock that moves only when the run sleeps or a test moves it.
        self.slept, self.now = [], 0
        self.rex.elapse = self.elapse
        self.run_ = self.host_run(self.host)

    def elapse(self, seconds):
        self.now += seconds

    def sleep(self, seconds):
        self.slept.append(seconds)
        self.now += seconds

    def host_run(self, host, rex=None, home=None):
        home = home or self.home
        return HostRun(host, rex or self.rex, home / 'results', 'run1', log=lambda line: None, sleep=self.sleep,
                       clock=lambda: self.now)

    def run_host(self, jobs=(), pool=None, run=None):
        return (run or self.run_).run(list(jobs), self.shipment, {'run': 'run1'}, pool or ShardPool([]))

    def jobs_run(self, jobs, pool=None, run=None):
        """Run jobs on a taken host, skipping the Git update the fake bundle cannot satisfy."""
        run = run or self.run_
        run.update_checkout = lambda session, shipment, photographs: True
        return self.run_host(jobs, pool, run)

    def test_steps_run_in_the_checkout_with_their_environment_and_stop_at_the_first_failure(self):
        self.run_.home = str(self.home)
        (self.work / CHECKOUT).mkdir(parents=True)
        steps = [Step('where', ('sh', '-c', 'pwd; echo "$CARGO_TARGET_DIR $EXTRA"'), {'EXTRA': 'x y'}),
                 Step('fails', ('sh', '-c', 'exit 4')), step('never')]
        self.run_.job(job(*steps))
        report = self.run_.report['jobs'][0]
        self.assertEqual([step['returncode'] for step in report['steps']], [0, 4])
        self.assertEqual((report['outcome'], report['reason']), ('failed', 'step fails failed'))
        lines = Path(report['steps'][0]['log']).read_text().splitlines()
        self.assertEqual(Path(lines[0]), self.work / CHECKOUT)
        self.assertEqual(lines[1], '../target x y')
        self.assertEqual(self.rex.killed, ['coord-run1-local'])

    def test_the_bootstrap_makes_the_folders_and_takes_the_lock_once(self):
        argv = bootstrap('macos', lock=True)
        self.assertEqual(subprocess.run(argv, cwd=self.home, capture_output=True).returncode, 0)
        self.assertTrue((self.work / TOOLS).is_dir() and (self.work / CHECKOUT).is_dir() and (self.work / LOCK).is_dir())
        self.assertEqual(subprocess.run(argv, cwd=self.home, capture_output=True).returncode, LOCK_HELD_ELSEWHERE)
        self.assertEqual(subprocess.run(bootstrap('macos', lock=False), cwd=self.home, capture_output=True).returncode, 0)
        self.assertIn(f'New-Item -ItemType Directory {LOCK_PATH} -ErrorAction SilentlyContinue',
                      bootstrap('windows', lock=True)[-1])

    def test_a_held_lock_leaves_the_host_busy_and_untouched(self):
        lock = self.work / LOCK
        lock.mkdir(parents=True)
        (lock / LOCK_OWNER).write_text('{"run": "someone else"}\n')
        report = self.run_host([job(step('never'))])
        self.assertEqual(report['status'], 'busy')
        self.assertIn('someone else', report['reason'])
        self.assertEqual((report['jobs'], report['restore'], self.rex.copied), ([], None, []))
        self.assertTrue(lock.is_dir())
        self.assertEqual(self.rex.killed, ['coord-run1-prepare'])

    def test_a_lock_whose_owner_is_not_recorded_yet_still_leaves_the_host_busy(self):
        (self.work / LOCK).mkdir(parents=True)
        report = self.run_host([job(step('never'))])
        self.assertEqual((report['status'], report['reason']),
                         ('busy', 'the host lock is held: its owner is not recorded yet'))
        self.assertTrue((self.work / LOCK).is_dir())

    def hold_lock(self, owner):
        lock = self.work / LOCK
        lock.mkdir(parents=True)
        (lock / LOCK_OWNER).write_text(owner + '\n')
        return lock

    def hold_abandoned_lock(self):
        ended = subprocess.Popen(['true'])
        ended.wait()
        self.hold_lock(json.dumps({'run': 'dead', 'coordinator': socket.gethostname(), 'pid': ended.pid}))

    def test_a_lock_left_by_a_dead_coordinator_on_this_machine_is_reclaimed_and_the_run_goes_on(self):
        self.hold_abandoned_lock()
        fixtures = self.work / 'run/inputs/rust-fixtures'
        fixtures.mkdir(parents=True)
        self.rex.open = {'coord-dead-local': 'coord-dead-local', 'coord-other-prepare': 'coord-other-prepare'}
        lines = []
        run = HostRun(self.host, self.rex, self.home / 'results', 'run1', log=lines.append, sleep=self.sleep,
                      clock=lambda: self.now)
        # The job sees the lock recorded as this run's.
        report = self.jobs_run([job(Step('mine', ('grep', '-q', 'run1', f'../{LOCK}/{LOCK_OWNER}')))], run=run)
        self.assertEqual((report['status'], report['jobs'][0]['outcome']), ('ran', 'passed'))
        self.assertEqual((report['reclaimed']['run'], report['reclaimed']['left_behind']), ('dead', None))
        self.assertEqual(report['reclaimed']['restore']['killed'], ['coord-dead-local'])
        self.assertIn('coord-other-prepare', self.rex.open)
        self.assertFalse(fixtures.exists() or (self.work / LOCK).exists())
        self.assertIsNone(report['left_behind'])
        self.assertIn('[mac] reclaimed the lock abandoned by run dead', lines)

    def test_a_reclaim_that_cannot_put_the_host_back_stops_the_host(self):
        self.hold_abandoned_lock()
        run = self.host_run(dataclasses.replace(self.host, teardown=(('sh', '-c', 'exit 3'),)))
        report = self.jobs_run([job(step('never'))], run=run)
        self.assertEqual((report['status'], report['jobs']), ('error', []))
        self.assertIn('abandoned run dead left things behind', report['reason'])
        self.assertEqual(report['reclaimed']['left_behind'], {'teardown': [['sh', '-c', 'exit 3']]})
        self.assertIsNone(report['left_behind'])

    def race(self, first_moves):
        """Another run reads the abandoned owner, then `first_moves` runs before it goes on. Return that
        run's report."""
        self.hold_abandoned_lock()
        second = HostRun(self.host, self.rex, self.home / 'second', 'run2', log=lambda line: None, sleep=self.sleep,
                         clock=lambda: self.now)
        reading = second.lock_holder

        def read_then_lose_the_race(name=LOCK_OWNER):
            holder = reading(name)
            if name == LOCK_OWNER:
                first_moves()
            return holder
        second.lock_holder = read_then_lose_the_race
        second.take_lock(second.session(PREPARE), {'run': 'run2'})
        return second.report

    def test_a_run_that_read_the_abandoned_owner_after_another_run_reclaimed_the_lock_is_busy(self):
        first = self.host_run(self.host)
        report = self.race(lambda: self.assertTrue(first.take_lock(first.session(PREPARE), {'run': 'run1'})))
        self.assertEqual((report['status'], report['reclaimed']), ('busy', None))
        self.assertEqual(json.loads((self.work / LOCK / LOCK_OWNER).read_text()), {'run': 'run1'})
        self.assertEqual(first.report['reclaimed']['run'], 'dead')

    def test_a_run_that_read_the_abandoned_owner_while_another_run_claims_it_is_busy(self):
        owner = self.work / LOCK / LOCK_OWNER
        report = self.race(lambda: owner.rename(owner.with_name('reclaiming-run1.json')))
        self.assertEqual((report['status'], report['reclaimed']), ('busy', None))
        self.assertEqual(sorted(path.name for path in (self.work / LOCK).iterdir()), ['reclaiming-run1.json'])
        self.assertIn('Move-Item -ErrorAction Stop', move('windows', 'a', 'b')[-1])

    def test_a_lock_held_by_a_live_or_remote_coordinator_or_an_unreadable_owner_stays_busy(self):
        here = socket.gethostname()
        owners = [('live here', json.dumps({'run': 'other', 'coordinator': here, 'pid': os.getpid()})),
                  ('elsewhere', json.dumps({'run': 'other', 'coordinator': 'another-machine', 'pid': 2 ** 22 + 1})),
                  ('no pid', json.dumps({'run': 'other', 'coordinator': here})),
                  ('pid out of range', json.dumps({'run': 'other', 'coordinator': here, 'pid': 2 ** 64})),
                  ('not an object', '[]'),
                  ('not JSON', 'not json')]
        for name, owner in owners:
            with self.subTest(name):
                shutil.rmtree(self.work / LOCK, ignore_errors=True)
                lock = self.hold_lock(owner)
                report = self.host_run(self.host).run([job(step('never'))], self.shipment, {'run': 'run1'},
                                                      ShardPool([]))
                self.assertEqual((report['status'], report['jobs'], report['reclaimed']), ('busy', [], None))
                self.assertEqual((lock / LOCK_OWNER).read_text(), owner + '\n')

    def test_a_lock_that_cannot_be_created_is_an_error_not_busy(self):
        # The work folder exists but refuses new folders.
        self.work.mkdir()
        self.work.chmod(0o555)
        self.addCleanup(self.work.chmod, 0o755)
        report = self.run_host([job()])
        self.assertEqual(report['status'], 'error')
        self.assertEqual([(step['name'], step['returncode']) for step in report['prepare']], [('bootstrap', 1)])
        self.assertIsNone(report['left_behind'])

    def test_a_failed_preparation_still_puts_the_host_back(self):
        # The fake bundle cannot be fetched, so preparation fails after the copies.
        report = self.run_host([job()])
        self.assertEqual(report['status'], 'error')
        self.assertIn('fetch', report['reason'])
        self.assertEqual(self.rex.copied[0], in_work_folder(LOCK, LOCK_OWNER))
        self.assertEqual(self.rex.copied[1:3], [in_work_folder(TOOLS, 'host_tool.py'), in_work_folder(TOOLS, 'layout.py')])
        self.assertIn(in_work_folder('revision.bundle'), self.rex.copied)
        self.assertEqual([step['name'] for step in report['prepare']], ['bootstrap', 'tools', 'prune', 'state', 'init', 'fetch'])
        # A new checkout has no HEAD yet, so the whole history ships, and the local bundle is removed.
        self.assertEqual(self.shipment.bases, [None])
        self.assertEqual(report['shipped']['kind'], 'full')
        self.assertFalse((self.home / 'results' / 'revision.bundle').exists())
        self.assertEqual(report['restore']['unlock']['returncode'], 0)
        self.assertFalse((self.work / LOCK).exists())
        self.assertIsNone(report['left_behind'])

    def test_a_host_at_the_revision_gets_no_bundle_and_no_fetch(self):
        self.shipment.kind = 'present'
        report = self.run_host([job()])
        self.assertNotIn(in_work_folder('revision.bundle'), self.rex.copied)
        self.assertEqual([step['name'] for step in report['prepare']][:6], ['bootstrap', 'tools', 'prune', 'state', 'init', 'checkout'])

    def test_only_the_example_originals_the_host_lacks_are_copied(self):
        local = self.home / 'local-photographs'
        local.mkdir()
        for name, text in (('kept.x3f', 'same'), ('changed.x3f', 'new size'), ('new.x3f', 'x'), ('.DS_Store', ''),
                           ('.release-assets.json', '{}')):
            (local / name).write_text(text)
        (local / 'damaged').mkdir()
        run = HostRun(self.host, self.rex, self.home / 'results', 'run1', local, log=lambda line: None)
        run.home = str(self.home)
        cache, listing = self.work / 'photographs', self.work / 'run/photographs.json'
        cache.mkdir(parents=True)
        listing.parent.mkdir()
        listing.write_text(json.dumps({'kept.x3f': 4, 'changed.x3f': 3}))
        run.report['shipped'] = {}
        run.ship_photographs()
        shipped = ['.release-assets.json', 'changed.x3f', 'new.x3f']
        self.assertEqual(run.report['shipped']['photographs'], shipped)
        self.assertEqual(sorted(path.name for path in cache.iterdir()), shipped)

    def test_the_checkout_head_is_the_base_of_the_next_bundle(self):
        self.run_.home = str(self.home)
        checkout = self.work / CHECKOUT
        checkout.mkdir(parents=True)
        subprocess.run(['git', 'init', '-q'], cwd=checkout, check=True)
        self.assertIsNone(self.run_.checkout_head())
        (checkout / '.git/HEAD').write_text('a' * 40 + '\n')
        self.assertEqual(self.run_.checkout_head(), 'a' * 40)

    def test_a_host_clock_off_by_more_than_the_tolerance_stops_the_host_before_its_checkout(self):
        for offset, verdict in ((CLOCK_TOLERANCE_SECONDS / 2, None), (-2 * CLOCK_TOLERANCE_SECONDS, 'ahead of'),
                                (2 * CLOCK_TOLERANCE_SECONDS, 'behind')):
            with self.subTest(offset=offset):
                run = HostRun(self.host, self.rex, self.home / f'results{offset}', 'run1', log=lambda line: None,
                              sleep=self.sleep, wall_clock=lambda: time.time() + offset)
                report = self.run_host([job()], run=run)
                names = [step['name'] for step in report['prepare']]
                self.assertEqual(names[:4], ['bootstrap', 'tools', 'prune', 'state'])
                if verdict is None:
                    # The fake bundle fails later, after the clock passed.
                    self.assertIn('fetch', names)
                    continue
                self.assertEqual(names, ['bootstrap', 'tools', 'prune', 'state'])
                self.assertEqual(report['status'], 'error')
                self.assertIn(f"clock is {abs(offset):.0f} s {verdict} this machine's", report['reason'])
                # The host is still put back.
                self.assertEqual(report['restore']['unlock']['returncode'], 0)

    def test_the_host_disk_is_reported_and_too_little_free_space_stops_the_host_before_its_checkout(self):
        report = self.run_host([job()])
        self.assertGreater(report['disk']['free_bytes'], 0)
        with mock.patch('coordinator.runner.DISK_FLOOR_BYTES', 1 << 60):
            report = self.run_host([job()], run=self.host_run(self.host))
        self.assertEqual([step['name'] for step in report['prepare']], ['bootstrap', 'tools', 'prune', 'state'])
        self.assertEqual(report['status'], 'error')
        self.assertIn('GiB free, below the', report['reason'])
        self.assertEqual(report['restore']['unlock']['returncode'], 0)

    def test_build_output_dated_ahead_of_the_host_clock_stops_the_host_with_the_recovery(self):
        output = self.work / TARGET / 'release/app'
        output.parent.mkdir(parents=True)
        output.write_bytes(b'x')
        ahead = time.time() + 3600
        os.utime(output, (ahead, ahead))
        report = self.run_host([job()])
        self.assertEqual(report['status'], 'error')
        self.assertIn('1 file of build output dated after the host', report['reason'])
        self.assertIn(f'with coordinate.py clean --host {self.host.name}', report['reason'])

    def test_steps_keep_temporary_files_in_the_work_folder_and_the_restore_deletes_them(self):
        temporary = self.work / TEMPORARY
        report = self.jobs_run([job(Step('t', ('sh', '-c', 'touch "$TMPDIR/left" && test -e ../tmp/left')))])
        self.assertEqual(report['jobs'][0]['outcome'], 'passed')
        self.assertFalse(temporary.exists())

    def test_a_windows_host_gets_its_temporary_folder_with_its_own_separators(self):
        run = self.host_run(dataclasses.replace(self.host, platform='windows'))
        run.home = 'C:\\Users\\tester'
        self.assertEqual(run.temporary_folder, f'C:\\Users\\tester\\{WORK_FOLDER}\\{TEMPORARY}')
        self.run_.home = '/home/tester'
        self.assertEqual(self.run_.temporary_folder, f'/home/tester/{WORK_FOLDER}/{TEMPORARY}')

    def test_setup_runs_in_the_checkout_first_and_teardown_runs_after_a_failed_preparation(self):
        host = dataclasses.replace(self.host, setup=(('sh', '-c', 'pwd > ../setup-ran'),),
                                   teardown=(('sh', '-c', 'echo torn > ../torn; exit 2'), ('touch', '../second')))
        report = self.run_host([job()], run=self.host_run(host))
        self.assertEqual([step['name'] for step in report['prepare']][:5], ['bootstrap', 'setup-0', 'tools', 'prune', 'state'])
        self.assertEqual(Path((self.work / 'setup-ran').read_text().strip()), self.work / CHECKOUT)
        self.assertEqual([step['returncode'] for step in report['restore']['teardown']], [2, 0])
        self.assertTrue((self.work / 'second').exists())
        # Preparation failed first, so that stays the reason; the lock is still released.
        self.assertIn('fetch', report['reason'])
        self.assertFalse((self.work / LOCK).exists())

    def test_the_command_prefix_comes_before_every_step_but_never_a_hook_or_the_restore(self):
        # A prefix that fails every command it wraps must not stop the hooks or the restore.
        host = dataclasses.replace(self.host, command_prefix=('false',), setup=(('touch', '../set-up'),),
                                   teardown=(('touch', '../torn'),))
        report = self.run_host([job()], run=self.host_run(host))
        self.assertEqual([(step['name'], step['returncode']) for step in report['prepare']],
                         [('bootstrap', 0), ('setup-0', 0), ('tools', 1)])
        self.assertEqual([step['returncode'] for step in report['restore']['teardown']], [0])
        self.assertTrue((self.work / 'set-up').exists() and (self.work / 'torn').exists())
        self.assertFalse((self.work / LOCK).exists())
        self.assertIsNone(report['left_behind'])
        prefixed = self.host_run(dataclasses.replace(self.host, command_prefix=('env', 'PREFIXED=yes')))
        prefixed.home = str(self.home)
        prefixed.job(job(Step('show', ('sh', '-c', 'echo $PREFIXED'))))
        self.assertEqual(Path(prefixed.report['jobs'][0]['steps'][0]['log']).read_text().strip(), 'yes')

    def test_jobs_run_while_the_lock_is_held_and_it_is_released_afterwards(self):
        report = self.jobs_run([job(Step('locked', ('test', '-d', f'../{LOCK}')))])
        self.assertEqual((report['status'], report['jobs'][0]['outcome']), ('ran', 'passed'))
        self.assertFalse((self.work / LOCK).exists())
        self.assertEqual(self.rex.killed, ['coord-run1-prepare', 'coord-run1-local', 'coord-run1-restore'])

    def test_a_failure_during_the_stages_keeps_the_finished_ones_and_still_puts_the_host_back(self):
        self.rex.fail_capture_on = lambda argv: 'later' in argv
        self.rex.capture_error = OSError('disk full')
        stages = {'inputs': Stage((), lambda host: [step('inputs')]),
                  'later': Stage(('inputs',), lambda host: [step('later')])}
        with mock.patch.dict(STAGES, stages):
            report = self.jobs_run([job(step('never'), stages=('later',))])
        self.assertEqual((report['status'], report['reason']), ('error', 'OSError: disk full'))
        self.assertEqual([(stage['name'], stage['passed']) for stage in report['stages']],
                         [('inputs', True), ('later', False)])
        self.assertEqual(report['restore']['drop_run_files']['returncode'], 0)
        self.assertFalse((self.work / LOCK).exists())

    def lose_contact(self, refusals=float('inf')):
        """Lose contact at the second of three jobs, on a host with a teardown command."""
        self.rex.lose_contact_on, self.rex.refusals = (lambda argv: 'broken' in argv), refusals
        run = self.host_run(dataclasses.replace(self.host, teardown=(('touch', '../torn'),)))
        return self.jobs_run([job(step(name), name=name) for name in ('first', 'broken', 'last')], run=run)

    def test_after_losing_contact_a_host_starts_nothing_more_and_reports_what_it_left(self):
        report = self.lose_contact()
        self.assertEqual([(job['id'], job['outcome']) for job in report['jobs']],
                         [('first', 'passed'), ('broken', 'not-run')])
        self.assertIn('agent refused', report['jobs'][1]['reason'])
        self.assertEqual((report['status'], report['reason']), ('error', report['jobs'][1]['reason']))
        self.assertEqual(self.rex.labels, ['coord-run1-prepare', 'coord-run1-first', 'coord-run1-broken'])
        self.assertEqual(self.slept, [RESTORE_RETRY_SECONDS] * (RESTORE_ATTEMPTS - 1))
        self.assertEqual(report['left_behind'], {'lock': LOCK_PATH, 'teardown': [['touch', '../torn']],
                                                 'run_files': RUN_FILES_PATHS, 'sessions': ['coord-run1-broken']})
        self.assertTrue((self.work / LOCK).is_dir())

    def test_putting_the_host_back_is_retried_until_contact_returns(self):
        # Refused: the broken job's close, then the first restore attempt's session list.
        report = self.lose_contact(refusals=2)
        self.assertEqual(self.slept, [RESTORE_RETRY_SECONDS])
        self.assertTrue((self.work / 'torn').exists())
        self.assertFalse((self.work / LOCK).exists())
        self.assertEqual(self.rex.open, {})
        self.assertIsNone(report['left_behind'])
        self.assertEqual(report['status'], 'error')

    def test_a_lock_step_that_loses_contact_leaves_the_lock_reported(self):
        self.rex.lose_contact_on = lambda argv: argv == bootstrap('macos', lock=True)
        report = self.run_host([job()])
        self.assertEqual((report['status'], report['restore']), ('error', None))
        self.assertEqual(report['left_behind'], {'lock': LOCK_PATH, 'sessions': ['coord-run1-prepare']})

    def test_a_lock_taken_before_its_output_was_lost_is_still_released(self):
        self.rex.fail_capture_on = lambda argv: argv == bootstrap('macos', lock=True)
        report = self.run_host([job()])
        self.assertEqual((report['status'], report['reason']), ('error', 'connection lost'))
        self.assertEqual(report['restore']['unlock']['returncode'], 0)
        self.assertFalse((self.work / LOCK).exists())
        self.assertIsNone(report['left_behind'])

    def test_a_host_not_put_back_after_passing_jobs_is_an_error(self):
        self.rex.lose_contact_on = lambda argv: argv == ['touch', '../torn']
        run = self.host_run(dataclasses.replace(self.host, teardown=(('touch', '../torn'),)))
        report = self.jobs_run([job(step('ok'))], run=run)
        self.assertEqual(report['jobs'][0]['outcome'], 'passed')
        self.assertEqual((report['status'], report['reason']), ('error', 'the host was not put back; see left_behind'))
        self.assertEqual(report['left_behind'], {'lock': LOCK_PATH, 'teardown': [['touch', '../torn']],
                                                 'run_files': RUN_FILES_PATHS,
                                                 'sessions': ['coord-run1-restore', 'coord-run1-restore-teardown-0']})

    def test_a_session_rex_no_longer_holds_does_not_stop_the_restore(self):
        self.run_.open['ghost'] = 'coord-run1-ghost'
        report = self.jobs_run([job(step('ok'))])
        self.assertFalse((self.work / LOCK).exists())
        self.assertIsNone(report['left_behind'])

    def test_a_teardown_command_that_runs_too_long_does_not_stop_the_next_or_the_unlock(self):
        self.rex.timeout_on = lambda argv: argv == ['true', 'slow']
        run = self.host_run(dataclasses.replace(self.host, teardown=(('true', 'slow'), ('touch', '../torn'))))
        report = self.jobs_run([job(step('ok'))], run=run)
        self.assertEqual([step['returncode'] for step in report['restore']['teardown']], [STEP_TIMED_OUT, 0])
        self.assertTrue((self.work / 'torn').exists())
        self.assertFalse((self.work / LOCK).exists())
        self.assertEqual(report['left_behind'], {'teardown': [['true', 'slow'], ['touch', '../torn']]})
        # The slow command's session is closed, which stops it, before the next command starts.
        events = self.rex.events
        self.assertLess(events.index(('kill', 'coord-run1-restore-teardown-0')),
                        events.index(('run', 'coord-run1-restore-teardown-1', 'restore/teardown-1')))

    def test_a_failed_teardown_after_passing_jobs_is_an_error(self):
        run = self.host_run(dataclasses.replace(self.host, teardown=(('false',),)))
        report = self.jobs_run([job(step('ok'))], run=run)
        self.assertEqual(report['status'], 'error')
        self.assertEqual(report['left_behind'], {'teardown': [['false']]})

    def test_a_stage_that_runs_too_long_fails_its_jobs_and_the_host_goes_on(self):
        self.rex.timeout_on = lambda argv: 'build' in argv
        stages = {'built': Stage((), lambda host: [step('build')])}
        with mock.patch.dict(STAGES, stages):
            report = self.jobs_run([job(step('never'), name='needs', stages=('built',)), job(step('ok'), name='plain')])
        self.assertEqual(report['status'], 'ran')
        self.assertEqual([(job['outcome'], job['reason']) for job in report['jobs']],
                         [('failed', 'stage built failed'), ('passed', None)])

    def test_a_stage_step_past_its_limit_is_stopped_before_the_next_stage(self):
        # A hung test build would otherwise keep the Cargo target locked for the app build.
        self.rex.timeout_on = lambda argv: 'build' in argv
        stages = {'built': Stage((), lambda host: [step('build')]), 'app': Stage((), lambda host: [step('app')])}
        with mock.patch.dict(STAGES, stages):
            self.jobs_run([job(step('a'), name='a', stages=('built', 'app'))])
        events = self.rex.events
        self.assertLess(events.index(('kill', 'coord-run1-stages-built')),
                        events.index(('run', 'coord-run1-stages-app', 'stages/app')))

    def test_a_job_whose_output_was_lost_is_not_run_and_stops_the_host(self):
        self.rex.fail_capture_on = lambda argv: 'a' in argv
        report = self.jobs_run([job(step('a'), Step('b', ('touch', '../b-ran')))])
        self.assertEqual(report['jobs'][0]['outcome'], 'not-run')
        self.assertFalse((self.work / 'b-ran').exists())
        self.assertEqual(report['status'], 'error')

    def test_a_job_keeps_its_outcome_when_closing_its_session_loses_contact(self):
        pool = self.pool(self.shards(1), 'mac', 'other')
        real_kill = self.rex.kill

        def kill(*sessions):
            if 'coord-run1-split.0' in sessions:
                self.rex.refused = 1
                raise RexError('agent refused operation')
            real_kill(*sessions)
        self.rex.kill = kill
        report = self.jobs_run([], pool)
        self.assertEqual((report['jobs'][0]['outcome'], report['status']), ('passed', 'error'))
        # The finished shard is not run again.
        self.assertIsNone(pool.take('other', {'split'}))

    def test_a_crashed_step_fails_its_job_only_and_names_the_signal(self):
        report = self.jobs_run([job(Step('crash', ('sh', '-c', 'kill -SEGV $$')), name='crash'), job(step('ok'))])
        self.assertEqual([job['outcome'] for job in report['jobs']], ['failed', 'passed'])
        self.assertEqual(report['jobs'][0]['steps'][0]['returncode'], -1)
        self.assertIn('signal', Path(report['jobs'][0]['steps'][0]['log']).read_text())
        self.assertEqual(report['status'], 'ran')

    def test_a_stopped_run_starts_no_more_steps_and_puts_the_host_back(self):
        pool = self.pool(self.shards(2), 'mac', 'other')
        run = self.host_run(self.host)
        run.stopping = pool.stopping
        stopping = Step('stop', ('true', 'stop'))
        real_command = run.command

        def command(session, folder, step):
            if step is stopping:
                pool.stop()
            return real_command(session, folder, step)
        run.command = command
        report = self.jobs_run([job(stopping, Step('never', ('touch', '../never'))), job(step('later'), name='later')],
                               pool, run)
        self.assertEqual((report['status'], report['reason']), ('stopped', 'the coordinator was stopped'))
        self.assertEqual([(job['id'], job['outcome']) for job in report['jobs']], [('local', 'not-run')])
        self.assertFalse((self.work / 'never').exists())
        self.assertFalse((self.work / LOCK).exists())
        self.assertIsNone(report['left_behind'])
        self.assertIsNone(pool.take('other', {'split'}))

    def test_a_dropped_link_while_waiting_is_retried_until_the_step_ends(self):
        self.rex.failed_waits, self.rex.waits_fail_on = 2, lambda argv: 'exit 3' in argv
        report = self.jobs_run([job(Step('ok', ('sh', '-c', 'exit 3')), name='flaky')])
        self.assertEqual((report['status'], report['jobs'][0]['steps'][0]['returncode']), ('ran', 3))
        self.assertEqual(self.slept, [RECONNECT_FIRST_PAUSE, 2 * RECONNECT_FIRST_PAUSE])

    def test_a_link_down_past_the_reconnect_window_loses_the_host(self):
        self.rex.failed_waits, self.rex.waits_fail_on = 1000, lambda argv: 'lost' in argv
        report = self.jobs_run([job(step('lost'), name='lost')])
        self.assertEqual((report['status'], report['jobs'][0]['outcome']), ('error', 'not-run'))
        self.assertIn('server went away', report['reason'])
        # Every pause here is a reconnect pause, and together they end the window.
        self.assertEqual(sum(self.slept), RECONNECT_SECONDS)

    def test_the_reconnect_window_counts_the_failed_requests_own_time(self):
        # A silent drop: each failing wait itself takes a minute to give up.
        real_wait = self.rex.wait

        def wait(session, block, limit):
            if 'lost' not in self.rex.blocks[block][0]:
                return real_wait(session, block, limit)
            self.now += 60
            raise RexError('server went away: operation timed out')
        self.rex.wait = wait
        report = self.jobs_run([job(step('lost'), name='lost')])
        self.assertEqual(report['jobs'][0]['outcome'], 'not-run')
        # The window opens at the first failure, a minute in, and the last request may take its minute.
        self.assertLessEqual(self.now, 60 + RECONNECT_SECONDS + 60)
        # And the retries went on until the window closed.
        self.assertGreaterEqual(self.now, 60 + RECONNECT_SECONDS)

    def test_steps_are_labelled_by_folder_and_name_and_told_the_run_and_task(self):
        report = self.jobs_run([job(Step('show', ('sh', '-c', 'echo "$COORDINATOR_RUN $COORDINATOR_TASK"')),
                                    name='labelled')])
        self.assertIn('labelled/show', self.rex.block_labels)
        self.assertEqual(Path(report['jobs'][0]['steps'][0]['log']).read_text().strip(), 'run1 show')

    def test_preparation_steps_are_told_no_run_or_task(self):
        # Only stages and jobs report a status, one record each.
        self.run_.home = str(self.home)
        (self.work / CHECKOUT).mkdir(parents=True)
        self.run_.steps('session', PREPARE, [step('tools')], [])
        self.run_.steps('session', 'stages', [step('plan')], [])
        self.assertNotIn(STATUS_TASK, self.rex.environments[f'{PREPARE}/tools'])
        self.assertEqual(self.rex.environments['stages/plan'][STATUS_TASK], 'plan')

    def test_a_step_that_runs_too_long_fails_its_job_only(self):
        self.rex.timeout_on = lambda argv: 'broken' in argv
        report = self.jobs_run([job(step(name), name=name) for name in ('first', 'broken', 'last')])
        self.assertEqual([job['outcome'] for job in report['jobs']], ['passed', 'failed', 'passed'])
        self.assertEqual(report['status'], 'ran')

    def stalled_step(self, step_):
        """The report of the one step of a job, and the log it left."""
        report = self.jobs_run([job(step_, name='slow')])
        result = report['jobs'][0]['steps'][0]
        return result, Path(result['log']).read_text()

    def test_a_step_whose_terminal_shows_no_progress_is_stopped_at_the_stall_limit(self):
        self.rex.timeout_on = lambda argv: 'hung' in argv
        result, log = self.stalled_step(step('hung'))
        self.assertEqual(result['returncode'], STEP_TIMED_OUT)
        self.assertIn(f'no progress for {STALL_SECONDS} s', log)
        # Counted from the first look at its terminal, one turn in.
        self.assertEqual(self.now, STALL_POLL_SECONDS + STALL_SECONDS)

    def test_the_stall_limit_counts_from_the_last_progress_and_a_step_can_set_its_own(self):
        # Output that grows for an hour, then stops.
        self.rex.timeout_on = lambda argv: 'quiet' in argv
        self.rex.progress = lambda session, block: (min(self.now, 3600), [])
        result, log = self.stalled_step(Step('quiet', ('true', 'quiet'), stall_seconds=600))
        self.assertEqual(result['returncode'], STEP_TIMED_OUT)
        self.assertIn('no progress for 600 s', log)
        self.assertEqual(self.now, 3600 + 600)

    def test_a_step_that_keeps_making_progress_runs_past_the_stall_limit_to_its_end(self):
        real_wait = self.rex.wait

        def wait(session, block, limit):
            if 'long' in self.rex.blocks[block][0] and self.now < 2 * STALL_SECONDS:
                self.now += limit
                raise StepTimeout('still running')
            return real_wait(session, block, limit)
        self.rex.wait = wait
        # A changed program status alone is progress.
        self.rex.progress = lambda session, block: (0, [{'msg': f'{self.now // 600} cases'}])
        result, _ = self.stalled_step(step('long'))
        self.assertEqual(result['returncode'], 0)
        self.assertEqual(self.now, 2 * STALL_SECONDS)

    def test_a_step_that_never_stops_making_progress_is_stopped_at_the_step_limit(self):
        self.rex.timeout_on = lambda argv: 'endless' in argv
        self.rex.progress = lambda session, block: (self.now, [])
        result, log = self.stalled_step(step('endless'))
        self.assertEqual(result['returncode'], STEP_TIMED_OUT)
        self.assertIn(f'time limit of {STEP_SECONDS} s', log)
        self.assertLessEqual(self.now, STEP_SECONDS + 1)

    def test_any_other_failure_in_a_job_fails_that_job_only(self):
        self.rex.fail_capture_on, self.rex.capture_error = (lambda argv: 'broken' in argv), OSError('disk full')
        report = self.jobs_run([job(step(name), name=name) for name in ('first', 'broken', 'last')])
        self.assertEqual(report['status'], 'ran')
        self.assertEqual([(job['outcome'], job['reason']) for job in report['jobs']],
                         [('passed', None), ('failed', 'OSError: disk full'), ('passed', None)])
        self.assertFalse((self.work / LOCK).exists())

    def test_a_failure_outside_jobs_is_reported_and_the_host_put_back(self):
        def update_checkout(session, shipment, photographs):
            raise OSError('no space for the bundle')
        self.run_.update_checkout = update_checkout
        report = self.run_host([job()])
        self.assertEqual((report['status'], report['reason']), ('error', 'OSError: no space for the bundle'))
        self.assertFalse((self.work / LOCK).exists())

    def test_a_failed_stage_fails_the_jobs_that_need_it_and_the_others_still_run(self):
        stages = {'built': Stage((), lambda host: [Step('build', ('sh', '-c', 'echo built > ../built'))]),
                  'broken': Stage(('built',), lambda host: [Step('break', ('false',))])}
        jobs = [job(Step('uses', ('test', '-f', '../built')), name='needs-built', stages=('built',)),
                job(step('never'), name='needs-broken', stages=('broken',)), job(step('ok'), name='plain')]
        with mock.patch.dict(STAGES, stages):
            report = self.jobs_run(jobs)
        self.assertEqual([(stage['name'], stage['passed']) for stage in report['stages']],
                         [('built', True), ('broken', False)])
        self.assertEqual([(job['outcome'], len(job['steps'])) for job in report['jobs']],
                         [('passed', 1), ('failed', 0), ('passed', 1)])
        self.assertEqual(report['jobs'][1]['reason'], 'stage broken failed')

    def test_a_failed_stage_blocks_only_the_stages_that_need_it(self):
        stages = {'compile': Stage((), lambda host: [Step('compile', ('false',))]),
                  'plan': Stage(('compile',), lambda host: [step('plan')]),
                  'app': Stage((), lambda host: [Step('app', ('touch', '../app-built'))])}
        jobs = [job(step('group'), name='group', stages=('plan',)), job(step('smoke'), name='smoke', stages=('app',))]
        with mock.patch.dict(STAGES, stages):
            report = self.jobs_run(jobs)
        self.assertEqual([(stage['name'], stage['passed'], stage['blocked_by']) for stage in report['stages']],
                         [('compile', False, None), ('plan', False, 'compile'), ('app', True, None)])
        self.assertTrue((self.work / 'app-built').exists())
        self.assertEqual([(job['outcome'], job['reason']) for job in report['jobs']],
                         [('failed', 'stage compile failed'), ('passed', None)])

    def test_job_evidence_is_copied_back_and_a_passed_job_without_it_fails(self):
        evidence = Job('evidence', frozenset({'macos'}), frozenset(), evidence=('out/a.json', 'out/missing.json'),
                       steps=lambda host: [Step('write', ('sh', '-c', 'mkdir -p ../run/out; echo {} > ../run/out/a.json'))])
        result = self.jobs_run([evidence])['jobs'][0]
        self.assertEqual([Path(path).name for path in result['evidence']], ['a.json'])
        self.assertEqual(Path(result['evidence'][0]).read_text(), '{}\n')
        self.assertEqual(result['outcome'], 'failed')
        self.assertRegex(result['reason'], '^its evidence out/missing.json did not come back')

    def test_an_acceptance_job_passes_only_when_its_verdict_says_so(self):
        # Like kde-inhibit, the host's GUI prefix exits 0 whatever its command returns.
        inhibit = ('sh', '-c', '"$@"; exit 0', 'inhibit')
        catalog = {'jobs': [{'id': 'smoke-a', 'driver': 'smoke'}], 'change_gate': {'jobs': {}},
                   'build_comparison': {'driver': 'latency'}}
        [acceptance] = acceptance_jobs(catalog)

        def outcome(jobs_passed):
            report = json.dumps({'jobs_passed': jobs_passed})
            write = f"mkdir -p ../run/acceptance/smoke-a; echo '{report}' > ../run/acceptance/smoke-a/acceptance.json"
            ran = dataclasses.replace(acceptance, stages=(), steps=lambda host: [
                Step('smoke-a', (*inhibit, 'sh', '-c', f"{write}; exit {0 if jobs_passed else 1}"))])
            result = self.jobs_run([ran], run=self.host_run(self.host))['jobs'][0]
            return result['outcome'], result['reason']

        self.assertEqual(outcome(True), ('passed', None))
        self.assertEqual(outcome('true'), ('failed', 'its verdict acceptance/smoke-a/acceptance.json does not show it passed'))
        self.assertEqual(outcome(False), ('failed', 'its verdict acceptance/smoke-a/acceptance.json does not show it passed'))

    def test_a_failed_job_without_evidence_keeps_its_own_reason(self):
        evidence = Job('evidence', frozenset({'macos'}), frozenset(), evidence=('out/missing.json',),
                       steps=lambda host: [Step('fails', ('sh', '-c', 'exit 2'))])
        result = self.jobs_run([evidence])['jobs'][0]
        self.assertEqual((result['outcome'], result['reason']), ('failed', 'step fails failed'))

    def test_emptying_the_caches_holds_the_lock_keeps_the_checkout_and_reports_the_disk(self):
        for name in (TARGET, BUILDS, CHECKOUT):
            (self.work / name).mkdir(parents=True)
        report = self.run_.empty_caches({'run': 'clean'})
        self.assertEqual([step['name'] for step in report['prepare']], ['bootstrap', 'clean', 'state'])
        self.assertEqual((report['status'], report['left_behind']), ('ran', None))
        self.assertGreater(report['disk']['free_bytes'], 0)
        # Putting the host back deleted the temporary folder.
        self.assertEqual(sorted(path.name for path in self.work.iterdir()), [CHECKOUT, TOOLS])
        (self.work / LOCK).mkdir()
        self.assertEqual(self.host_run(self.host).empty_caches({'run': 'clean'})['status'], 'busy')
        self.assertTrue((self.work / LOCK).exists())

    def test_cleanup_kills_coordinator_sessions_runs_teardown_and_releases_any_lock(self):
        (self.work / LOCK).mkdir(parents=True)
        (self.work / LOCK / LOCK_OWNER).write_text('{"run": "old"}')
        fixtures = self.work / 'run/inputs/rust-fixtures'
        fixtures.mkdir(parents=True)
        self.rex.open = {'coord-old-a': 'coord-old-a', 'coord-old-b': 'coord-old-b', 'mine': 'mine'}
        run = self.host_run(dataclasses.replace(self.host, command_prefix=('false',),
                                                teardown=(('sh', '-c', 'exit 3'), ('touch', '../torn'))))
        restored = run.restore(every_run=True)
        self.assertEqual(restored['killed'], ['coord-old-a', 'coord-old-b'])
        self.assertEqual(list(self.rex.open), ['mine'])
        self.assertEqual([step['returncode'] for step in restored['teardown']], [3, 0])
        self.assertTrue((self.work / 'torn').exists())
        self.assertEqual((restored['unlock']['returncode'], restored['error']), (0, None))
        self.assertFalse((self.work / LOCK).exists() or fixtures.exists())
        # Nothing left to put back is fine too.
        self.assertEqual(run.restore(every_run=True)['unlock']['returncode'], 0)

    def test_a_run_puts_back_only_its_own_sessions(self):
        self.rex.open = {'coord-other-prepare': 'coord-other-prepare'}
        report = self.jobs_run([job(step('ok'))])
        self.assertEqual(list(self.rex.open), ['coord-other-prepare'])
        self.assertIsNone(report['left_behind'])

    def test_run_files_that_could_not_be_deleted_are_left_behind(self):
        self.rex.timeout_on = lambda argv: argv[:2] == ['rm', '-rf'] and 'rust-fixtures' in argv[2]
        report = self.jobs_run([job(step('ok'))])
        self.assertEqual(report['left_behind'], {'run_files': RUN_FILES_PATHS})

    def shards(self, count):
        shards = tuple(Job(f'split.{index}', frozenset({'macos'}), frozenset(), shard_of='split',
                           steps=lambda host, index=index: [Step('s', ('sh', '-c', f'exit {index}', f'shard-{index}'))])
                       for index in range(count))
        return Job('split', frozenset({'macos'}), frozenset(), lambda host: [], shards=shards)

    def pool(self, job, *names):
        return ShardPool([Placement(job, tuple(registry(*(host_row(name, 'macos') for name in names)).hosts), True)])

    def test_example_originals_go_only_to_a_host_whose_own_or_shared_jobs_need_the_inputs_stage(self):
        asked = []

        def prepare(session, shipment, owner, photographs):
            asked.append(photographs)
            return False
        split = self.shards(1)
        needing = dataclasses.replace(split, stages=('inputs',))
        for jobs, pool in (([job()], ShardPool([])), ([job(stages=('inputs',))], ShardPool([])),
                           ([job()], self.pool(split, 'mac')), ([job()], self.pool(needing, 'mac'))):
            run = self.host_run(self.host)
            run.prepare = prepare
            run.run(jobs, self.shipment, {'run': 'run1'}, pool)
        self.assertEqual(asked, [False, True, False, True])

    def test_without_example_originals_the_checkout_neither_lists_nor_copies_them(self):
        names = []

        def steps(session, folder, steps, results):
            names.extend(step.name for step in steps)
            return True
        self.shipment.kind = 'present'
        self.run_.steps, self.run_.checkout_head = steps, lambda: None
        self.run_.ship_photographs = lambda: self.fail('copied the example originals')
        self.assertTrue(self.run_.update_checkout('session', self.shipment, photographs=False))
        self.assertNotIn('photographs', names)

    def test_a_host_that_loses_contact_gives_its_shard_back_and_takes_no_more(self):
        pool = self.pool(self.shards(2), 'mac', 'other')
        self.rex.lose_contact_on = lambda argv: 'shard-0' in argv
        report = self.jobs_run([job(step('own'))], pool)
        self.assertEqual([(job['id'], job['outcome']) for job in report['jobs']],
                         [('local', 'passed'), ('split.0', 'not-run')])
        # The other host gets both, the given-back shard first, as untried work.
        self.assertEqual([pool.take('other', {'split'}).id for _ in range(2)], ['split.0', 'split.1'])

    def test_after_its_own_jobs_a_host_runs_shards_until_none_is_left(self):
        pool = self.pool(self.shards(2), 'mac', 'other')
        report = self.jobs_run([job(step('own'))], pool)
        self.assertEqual([(job['id'], job['shard_of']) for job in report['jobs']],
                         [('local', None), ('split.0', 'split'), ('split.1', 'split')])
        # The failed shard waits for the other host, never this one.
        self.assertIsNone(pool.take('mac', {'split'}))
        self.assertEqual(pool.take('other', {'split'}).id, 'split.1')

    def test_a_lost_host_leaves_its_own_jobs_not_run_and_its_shards_to_the_other_host(self):
        hosts = registry(host_row('a', 'macos'), host_row('b', 'macos'))
        own = job(step('own'), name='own')
        split = dataclasses.replace(self.shards(4), shards=tuple(
            dataclasses.replace(shard, steps=lambda host: [step('s')]) for shard in self.shards(4).shards))
        planned = Plan((Placement(own, hosts.hosts, False), Placement(split, hosts.hosts, True)))
        pool, runs = ShardPool(planned.split()), []
        for host in hosts.hosts:
            home = self.home / host.name
            home.mkdir()
            runs.append(self.host_run(host, LocalRex(home), home))
        # Host a loses contact for good at its own job.
        runs[0].rex.lose_contact_on = lambda argv: 'own' in argv
        with ThreadPoolExecutor(2) as executor:
            reports = list(executor.map(lambda run: self.jobs_run([own], pool, run), runs))
        result = merge('abc', planned, reports, pool.results())
        self.assertEqual([(job['host'], job['outcome']) for job in result['jobs']],
                         [('a', 'not-run'), ('b', 'passed'), (None, 'passed')])
        self.assertIn('agent refused', result['jobs'][0]['reason'])
        self.assertEqual({attempt['host'] for shard in result['jobs'][2]['shards'] for attempt in shard['attempts']},
                         {'b'})
        self.assertEqual(result['left_behind'], {'a': {'lock': LOCK_PATH, 'run_files': RUN_FILES_PATHS,
                                                       'sessions': ['coord-run1-own']}})


if __name__ == '__main__':
    unittest.main()
