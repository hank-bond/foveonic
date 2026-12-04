"""Run the host runner against a local stand-in for Rex that executes POSIX scripts in a temporary home."""

from concurrent.futures import ThreadPoolExecutor
import dataclasses
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

from coordinator.hosts import parse_registry
from coordinator.jobs import STAGES, Assignment, Job, Plan, Stage, Step
from coordinator.report import job_outcome, merge
from coordinator.runner import (FINISH_ATTEMPTS, FINISH_RETRY_SECONDS, HOST_TOOL_SOURCE, LOCK_OWNER, STEP_TIMED_OUT,
                                HostRun)
from coordinator.rex import RexError, StepTimeout
from coordinator.shells import LOCK_HELD, SHELLS
from coordinator.shards import ShardPool
from coordinator.test_jobs import REGISTRY, host as host_row


class LocalRex:
    """Runs each terminal's argv as a local process with HOME set to a temporary folder.

    `fail_capture` names a block whose capture raises `capture_error`. `lose_contact_at` names
    the block whose run loses contact, as when the SSH agent stops signing: that call and the
    next `refusals` calls of any kind raise RexError, then Rex answers again.
    """

    def __init__(self, home, fail_capture=None):
        self.home, self.outputs, self.labels, self.killed, self.copied = home, {}, [], [], []
        self.fail_capture, self.capture_error = fail_capture, RexError('connection lost')
        self.lose_contact_at, self.refusals, self.refused = None, float('inf'), 0
        # A block whose command runs past its time limit.
        self.timeout_at = None
        # Sessions the server holds, by ID. Their IDs are their labels.
        self.open = {}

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

    def run(self, session, argv, timeout):
        self.reach()
        if f'block-{len(self.outputs)}' == self.lose_contact_at:
            self.lose_contact_at, self.refused = None, 1
            raise RexError('agent refused operation')
        if f'block-{len(self.outputs)}' == self.timeout_at:
            self.outputs[self.timeout_at] = ''
            raise StepTimeout('ran over')
        result = subprocess.run(argv, cwd=self.home, env={**os.environ, 'HOME': str(self.home)},
                                capture_output=True, text=True, timeout=timeout)
        block = f'block-{len(self.outputs)}'
        self.outputs[block] = result.stdout + result.stderr
        return result.returncode, block

    def capture(self, session, block):
        self.reach()
        if block == self.fail_capture:
            raise self.capture_error
        return self.outputs[block]

    def copy_to(self, local, remote):
        self.reach()
        self.copied.append((local, remote))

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


class FakeShipment:
    """Writes a file that is not a bundle, so a fetch from it fails."""
    revision, ref = 'abc', 'refs/x'

    def __init__(self, kind='full'):
        self.bases, self.kind = [], kind

    def bundle(self, base, path):
        self.bases.append(base)
        if self.kind == 'present':
            return {'kind': 'present', 'base': base, 'bytes': 0}
        Path(path).write_text('not a bundle')
        return {'kind': self.kind, 'base': base, 'bytes': 12}


def job(*steps, name='local', stages=()):
    return Job(name, frozenset({'macos'}), frozenset(), lambda host: list(steps), stages=stages)


@unittest.skipIf(sys.platform == 'win32', 'runs POSIX shell scripts')
class HostRunTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.home = Path(temporary.name)
        self.rex = LocalRex(self.home)
        self.host = REGISTRY.host('mac')
        self.shipment = FakeShipment()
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
        report = self.run_.run([job(Step('never', ('true',)))], self.shipment, {'owner': 'me'})
        self.assertEqual(report['status'], 'busy')
        self.assertIn('someone else', report['reason'])
        self.assertEqual(report['jobs'], [])
        self.assertEqual(self.rex.copied, [])
        self.assertTrue(lock.is_dir())
        self.assertEqual(self.rex.killed, ['coord-run1-prepare'])

    def test_a_failed_preparation_still_releases_the_lock(self):
        # The fake bundle cannot be fetched, so preparation fails after init and the copy.
        report = self.run_.run([job()], self.shipment, {'owner': 'me'})
        self.assertEqual(report['status'], 'error')
        self.assertIn('fetch', report['reason'])
        self.assertEqual([remote for local, remote in self.rex.copied],
                         ['work/revision.bundle', 'work/coordinator-host.py'])
        self.assertEqual(self.rex.copied[1][0], HOST_TOOL_SOURCE)
        # A new checkout has no HEAD, so the whole history ships, and the local bundle is removed.
        self.assertEqual(self.shipment.bases, [None])
        self.assertEqual(report['shipped']['kind'], 'full')
        self.assertFalse((self.home / 'results' / 'revision.bundle').exists())
        self.assertEqual(report['unlock']['returncode'], 0)
        self.assertFalse((self.home / self.host.lock).exists())

    def test_a_host_that_has_the_revision_gets_no_bundle_and_no_fetch(self):
        self.shipment.kind = 'present'
        report = self.run_.run([job()], self.shipment, {'owner': 'me'})
        self.assertEqual([remote for local, remote in self.rex.copied], ['work/coordinator-host.py'])
        names = [step['name'] for step in report['prepare']]
        self.assertNotIn('fetch', names)
        self.assertEqual(names[:5], ['lock', 'init', 'head', 'autocrlf', 'checkout'])

    def test_a_failure_during_the_stages_keeps_the_finished_ones_and_still_cleans_up(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        # Blocks: 0 lock, 1 the inputs stage, 2 the stage whose capture fails.
        self.rex.fail_capture, self.rex.capture_error = 'block-2', OSError('disk full')
        stages = {'inputs': Stage((), lambda host: [Step('inputs', ('true',))]),
                  'later': Stage(('inputs',), lambda host: [Step('later', ('true',))])}
        with mock.patch.dict(STAGES, stages):
            report = self.jobs_run([job(Step('never', ('true',)), stages=('later',))])
        self.assertEqual((report['status'], report['reason']), ('error', 'OSError: disk full'))
        self.assertEqual([(stage['name'], stage['passed']) for stage in report['stages']],
                         [('inputs', True), ('later', False)])
        self.assertTrue((self.home / 'results/prepare/cleanup.log').exists())
        self.assertFalse((self.home / self.host.lock).exists())

    def test_the_lock_script_records_its_owner_and_refuses_a_second_taker(self):
        shell = SHELLS['macos']
        held = self.run_.step('s', 'prepare', 'lock', shell.lock(self.host.lock, json.dumps({'owner': 'me'})))
        self.assertEqual(held['returncode'], 0)
        again = self.run_.step('s', 'prepare', 'lock2', shell.lock(self.host.lock, '{}'))
        self.assertEqual(again['returncode'], LOCK_HELD)
        self.assertEqual(json.loads((self.home / self.host.lock / 'owner.json').read_text()), {'owner': 'me'})

    def test_a_lock_that_cannot_be_created_is_an_error_not_busy(self):
        # The lock's parent exists but refuses new folders.
        (self.home / 'work').mkdir()
        (self.home / 'work').chmod(0o555)
        self.addCleanup((self.home / 'work').chmod, 0o755)
        report = self.run_.run([job()], self.shipment, {'owner': 'me'})
        self.assertEqual(report['status'], 'error')
        self.assertEqual([(step['name'], step['returncode']) for step in report['prepare']], [('lock', 1)])

    def jobs_run(self, jobs):
        """Run jobs on a prepared host, skipping the Git preparation the fake bundle cannot satisfy."""
        self.run_.prepare = lambda session, shipment, report: [{'name': 'prepared', 'returncode': 0}]
        return self.run_.run(jobs, self.shipment, {'owner': 'me'})

    def test_jobs_run_while_the_lock_is_held_and_it_is_released_afterwards(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        report = self.jobs_run([job(Step('locked', ('test', '-d', '../host.lock')))])
        self.assertEqual(report['status'], 'ran')
        self.assertEqual(report['jobs'][0]['steps'][0]['returncode'], 0)
        self.assertFalse((self.home / self.host.lock).exists())
        self.assertEqual(self.rex.killed, ['coord-run1-prepare', 'coord-run1-local', 'coord-run1-unlock'])

    def lose_contact(self, refusals=float('inf')):
        """Lose contact at block 2, the second job's step after the lock and the first job's step."""
        (self.home / 'work/checkout').mkdir(parents=True)
        self.rex.lose_contact_at, self.rex.refusals = 'block-2', refusals
        self.run_.host = dataclasses.replace(self.host, teardown=(('touch', 'torn'),))
        self.slept = []
        self.run_.sleep = self.slept.append
        first, broken, last = (job(Step('ok', ('true',)), name=name) for name in ('first', 'broken', 'last'))
        return self.jobs_run([first, broken, last])

    def test_after_losing_contact_a_host_runs_nothing_more_and_reports_what_it_left(self):
        report = self.lose_contact()
        self.assertEqual([(job['id'], job_outcome(job)) for job in report['jobs']],
                         [('first', 'passed'), ('broken', 'not-run'), ('last', 'not-run')])
        self.assertIn('agent refused', report['jobs'][2]['not_run'])
        self.assertEqual((report['status'], report['reason']), ('error', report['jobs'][1]['not_run']))
        # No session for the last job; the unlock session was tried with a pause between attempts.
        self.assertEqual(self.rex.labels, ['coord-run1-prepare', 'coord-run1-first', 'coord-run1-broken'])
        self.assertEqual(self.slept, [FINISH_RETRY_SECONDS] * (FINISH_ATTEMPTS - 1))
        self.assertEqual(report['left_behind'], {'lock': self.host.lock, 'teardown': [['touch', 'torn']],
                                                 'sessions': ['coord-run1-broken']})
        self.assertTrue((self.home / self.host.lock).is_dir())

    def test_teardown_and_unlock_are_retried_until_contact_returns(self):
        # Refused: the broken job's close, then the first unlock attempt's close and new session.
        report = self.lose_contact(refusals=3)
        self.assertEqual(self.slept, [FINISH_RETRY_SECONDS])
        self.assertTrue((self.home / 'torn').exists())
        self.assertFalse((self.home / self.host.lock).exists())
        self.assertEqual(self.rex.open, {})
        self.assertIsNone(report['left_behind'])
        self.assertEqual(report['status'], 'error')

    def test_a_lock_step_that_loses_contact_leaves_the_lock_reported(self):
        self.rex.lose_contact_at = 'block-0'
        self.run_.sleep = lambda seconds: None
        report = self.run_.run([job()], self.shipment, {'owner': 'me'})
        self.assertEqual(report['status'], 'error')
        self.assertEqual(report['left_behind'], {'lock': self.host.lock, 'sessions': ['coord-run1-prepare']})

    def test_a_lock_taken_before_contact_was_lost_is_still_released(self):
        # The lock step ran, but its output could not be read back.
        self.rex.fail_capture = 'block-0'
        report = self.run_.run([job()], self.shipment, {'owner': 'me'})
        self.assertEqual((report['status'], report['reason']), ('error', 'connection lost'))
        self.assertEqual(report['unlock']['returncode'], 0)
        self.assertFalse((self.home / self.host.lock).exists())
        self.assertIsNone(report['left_behind'])

    def test_a_host_left_behind_after_passing_jobs_is_an_error(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        # Blocks: 0 lock, 1 the job, 2 the teardown hook, where contact is lost for good.
        self.rex.lose_contact_at = 'block-2'
        self.run_.host = dataclasses.replace(self.host, teardown=(('touch', 'torn'),))
        self.run_.sleep = lambda seconds: None
        report = self.jobs_run([job(Step('ok', ('true',)))])
        self.assertEqual(job_outcome(report['jobs'][0]), 'passed')
        self.assertEqual((report['status'], report['reason']), ('error', 'agent refused operation'))
        self.assertEqual(report['left_behind'], {'lock': self.host.lock, 'teardown': [['touch', 'torn']],
                                                 'sessions': ['coord-run1-unlock']})

    def test_a_session_rex_no_longer_knows_does_not_stop_teardown_and_unlock(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        self.run_.host = dataclasses.replace(self.host, teardown=(('touch', 'torn'),))
        self.run_.sleep = lambda seconds: None
        self.run_.open['ghost'] = 'coord-run1-ghost'
        report = self.jobs_run([job(Step('ok', ('true',)))])
        self.assertTrue((self.home / 'torn').exists())
        self.assertFalse((self.home / self.host.lock).exists())
        self.assertEqual(report['left_behind'], {'sessions': ['coord-run1-ghost']})

    def test_a_teardown_command_that_runs_too_long_does_not_stop_the_next_or_the_unlock(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        # Blocks: 0 lock, 1 the job, 2 the first teardown command.
        self.rex.timeout_at = 'block-2'
        self.run_.host = dataclasses.replace(self.host, teardown=(('true',), ('touch', 'torn')))
        report = self.jobs_run([job(Step('ok', ('true',)))])
        self.assertEqual([step['returncode'] for step in report['teardown']], [STEP_TIMED_OUT, 0])
        self.assertTrue((self.home / 'torn').exists())
        self.assertFalse((self.home / self.host.lock).exists())
        self.assertEqual(report['left_behind'], {'teardown': [['true'], ['touch', 'torn']]})

    def test_a_stage_that_runs_too_long_fails_its_jobs_and_the_host_goes_on(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        self.rex.timeout_at = 'block-1'
        stages = {'built': Stage((), lambda host: [Step('build', ('true',))])}
        with mock.patch.dict(STAGES, stages):
            report = self.jobs_run([job(Step('never', ('true',)), name='needs', stages=('built',)),
                                    job(Step('ok', ('true',)), name='plain')])
        self.assertEqual(report['status'], 'ran')
        self.assertEqual([job_outcome(job) for job in report['jobs']], ['failed', 'passed'])

    def test_a_job_stops_at_a_step_whose_output_was_lost(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        self.rex.fail_capture = 'block-1'
        self.run_.sleep = lambda seconds: None
        report = self.jobs_run([job(Step('a', ('true',)), Step('b', ('touch', '../b-ran')))])
        self.assertEqual(job_outcome(report['jobs'][0]), 'not-run')
        self.assertFalse((self.home / 'work/b-ran').exists())

    def test_a_step_that_runs_too_long_fails_its_job_only(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        self.rex.timeout_at = 'block-2'
        first, broken, last = (job(Step('ok', ('true',)), name=name) for name in ('first', 'broken', 'last'))
        report = self.jobs_run([first, broken, last])
        self.assertEqual([job_outcome(job) for job in report['jobs']], ['passed', 'failed', 'passed'])
        self.assertEqual(report['status'], 'ran')

    def test_any_other_failure_in_a_job_fails_that_job_only_and_the_result_still_merges(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        self.rex.fail_capture, self.rex.capture_error = 'block-2', OSError('disk full')
        first, broken, last = (job(Step('ok', ('true',)), name=name) for name in ('first', 'broken', 'last'))
        report = self.jobs_run([first, broken, last])
        self.assertEqual(report['status'], 'ran')
        self.assertEqual(report['jobs'][1]['error'], 'OSError: disk full')
        self.assertEqual([len(job['steps']) for job in report['jobs']], [1, 0, 1])
        self.assertFalse((self.home / self.host.lock).exists())

    def test_a_failure_outside_jobs_is_reported_and_the_lock_released(self):
        def prepare(*arguments):
            raise OSError('no space for the bundle')
        self.run_.prepare = prepare
        report = self.run_.run([job()], self.shipment, {'owner': 'me'})
        self.assertEqual((report['status'], report['reason']), ('error', 'OSError: no space for the bundle'))
        self.assertFalse((self.home / self.host.lock).exists())

    def test_a_failed_stage_fails_the_jobs_that_need_it_and_the_others_still_run(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        stages = {'built': Stage((), lambda host: [Step('build', ('sh', '-c', 'echo built > ../built'))]),
                  'broken': Stage(('built',), lambda host: [Step('break', ('false',))])}
        jobs = [job(Step('uses', ('test', '-f', '../built')), name='needs-built', stages=('built',)),
                job(Step('never', ('true',)), name='needs-broken', stages=('broken',)),
                job(Step('ok', ('true',)), name='plain')]
        with mock.patch.dict(STAGES, stages):
            report = self.jobs_run(jobs)
        self.assertEqual([(stage['name'], stage['passed']) for stage in report['stages']],
                         [('built', True), ('broken', False)])
        self.assertEqual([len(job['steps']) for job in report['jobs']], [1, 0, 1])
        self.assertEqual(report['jobs'][0]['steps'][0]['returncode'], 0)
        self.assertEqual(report['jobs'][1]['error'], 'stage broken did not pass')

    def test_job_evidence_is_copied_back_when_it_exists(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        evidence = Job('evidence', frozenset({'macos'}), frozenset(), evidence=('out/a.json', 'out/missing.json'),
                       steps=lambda host: [Step('write', ('sh', '-c', 'mkdir -p ../run/out; echo {} > ../run/out/a.json'))])
        result = self.jobs_run([evidence])['jobs'][0]
        self.assertEqual([Path(path).name for path in result['evidence']], ['a.json'])
        self.assertEqual(Path(result['evidence'][0]).read_text(), '{}\n')

    def test_setup_runs_from_home_first_and_teardown_runs_even_after_a_failed_preparation(self):
        host = dataclasses.replace(self.host, setup=(('sh', '-c', 'pwd > setup-ran'),),
                                   teardown=(('sh', '-c', 'echo torn > teardown-ran; exit 2'), ('touch', 'second')))
        run = HostRun(host, self.rex, self.home / 'results', 'run1', log=lambda line: None)
        # The fake bundle cannot be fetched, so preparation fails.
        report = run.run([job()], self.shipment, {'owner': 'me'})
        self.assertEqual([step['name'] for step in report['prepare']][:3], ['lock', 'setup-0', 'init'])
        self.assertEqual(Path((self.home / 'setup-ran').read_text().strip()).resolve(), self.home.resolve())
        self.assertEqual([step['returncode'] for step in report['teardown']], [2, 0])
        self.assertTrue((self.home / 'second').exists())
        # Preparation failed first, so that stays the reason; the lock is still released.
        self.assertIn('fetch', report['reason'])
        self.assertFalse((self.home / self.host.lock).exists())

    def test_a_failed_teardown_after_passing_jobs_is_an_error(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        self.run_.host = dataclasses.replace(self.host, teardown=(('false',),))
        report = self.jobs_run([job(Step('ok', ('true',)))])
        self.assertEqual(report['status'], 'error')
        self.assertEqual(report['left_behind'], {'teardown': [['false']]})

    def test_the_command_prefix_comes_before_every_step(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        self.run_.host = dataclasses.replace(self.host, command_prefix=('env', 'PREFIXED=yes'))
        report = self.run_.job(job(Step('show', ('sh', '-c', 'echo $PREFIXED'))))
        self.assertEqual(Path(report['steps'][0]['log']).read_text().strip(), 'yes')

    def test_hooks_run_without_the_command_prefix(self):
        # A prefix that fails every command it wraps must not stop the hooks that put the host back.
        host = dataclasses.replace(self.host, command_prefix=('false',), setup=(('touch', 'set-up'),),
                                   teardown=(('touch', 'torn'),))
        report = HostRun(host, self.rex, self.home / 'results', 'run1', log=lambda line: None).run(
            [job()], self.shipment, {'owner': 'me'})
        self.assertEqual([step['name'] for step in report['prepare']][:3], ['lock', 'setup-0', 'init'])
        self.assertEqual([step['returncode'] for step in report['prepare']][:2], [0, 0])
        self.assertEqual([step['returncode'] for step in report['teardown']], [0])
        self.assertTrue((self.home / 'set-up').exists() and (self.home / 'torn').exists())
        self.assertIsNone(report['left_behind'])

    def held(self, owner):
        lock = self.home / self.host.lock
        lock.mkdir(parents=True)
        (lock / 'owner.json').write_text(json.dumps(owner) + '\n')
        return lock

    def test_cleanup_kills_coordinator_sessions_runs_teardown_and_releases_a_coordinator_lock(self):
        lock = self.held({'owner': LOCK_OWNER, 'run': 'old'})
        self.rex.open = {'coord-old-a': 'coord-old-a', 'coord-old-b': 'coord-old-b', 'mine': 'mine'}
        self.run_.host = dataclasses.replace(self.host, command_prefix=('false',),
                                             teardown=(('sh', '-c', 'exit 3'), ('touch', 'torn')))
        report = self.run_.clean_up()
        self.assertEqual(report['killed'], ['coord-old-a', 'coord-old-b'])
        self.assertEqual(list(self.rex.open), ['mine'])
        self.assertEqual([step['returncode'] for step in report['teardown']], [3, 0])
        self.assertTrue((self.home / 'torn').exists())
        self.assertEqual(report['lock'], {'owner': LOCK_OWNER, 'run': 'old'})
        self.assertEqual(report['unlock']['returncode'], 0)
        self.assertFalse(lock.exists())

    def test_cleanup_leaves_a_lock_another_tool_holds_and_reports_a_missing_one(self):
        lock = self.held({'owner': 'remote.sh'})
        report = self.run_.clean_up()
        self.assertEqual((report['lock'], report['unlock']), ({'owner': 'remote.sh'}, None))
        self.assertTrue(lock.is_dir())
        (lock / 'owner.json').unlink()
        lock.rmdir()
        report = self.run_.clean_up()
        self.assertEqual((report['lock'], report['unlock']), (None, None))

    def shards(self, count):
        shards = tuple(Job(f'split.{index}', frozenset({'macos'}), frozenset(), shard_of='split',
                           steps=lambda host, index=index: [Step('s', ('sh', '-c', f'exit {index}'))])
                       for index in range(count))
        return Job('split', frozenset({'macos'}), frozenset(), lambda host: [], shards=shards)

    def test_a_host_that_loses_contact_gives_its_shard_back_and_takes_no_more(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        pool = ShardPool([(self.shards(2), ('mac', 'other'))])
        # Blocks: 0 lock, 1 the host's own job, 2 the first shard.
        self.rex.lose_contact_at = 'block-2'
        self.run_.sleep = lambda seconds: None
        self.run_.prepare = lambda session, shipment, report: [{'name': 'prepared', 'returncode': 0}]
        report = self.run_.run([job(Step('own', ('true',)))], self.shipment, {'owner': 'me'}, pool)
        self.assertEqual([(job['id'], job_outcome(job)) for job in report['jobs']],
                         [('local', 'passed'), ('split.0', 'not-run')])
        # The other host gets both, the given-back shard first, as untried work.
        self.assertEqual([pool.take('other', {'split'}).id for _ in range(2)], ['split.0', 'split.1'])

    def test_a_lost_host_leaves_its_own_jobs_not_run_and_its_shards_to_the_other_host(self):
        registry = parse_registry({'schema_version': 1, 'rex_cli': 'rex', 'hosts': [
            {**host_row('a', 'macos'), 'work_folder': 'work'}, {**host_row('b', 'macos'), 'work_folder': 'work'}]})
        own = job(Step('own', ('true',)), name='own')
        split = dataclasses.replace(self.shards(4), shards=tuple(
            dataclasses.replace(shard, steps=lambda host: [Step('s', ('true',))]) for shard in self.shards(4).shards))
        planned = Plan(assignments=tuple(Assignment(host, own) for host in registry.hosts),
                       sharded=((split, ('a', 'b')),), hosts=registry.hosts)
        pool, runs = ShardPool(planned.sharded), []
        for host in registry.hosts:
            home = self.home / host.name
            (home / 'work/checkout').mkdir(parents=True)
            run = HostRun(host, LocalRex(home), home / 'results', 'run1', log=lambda line: None)
            run.prepare = lambda session, shipment, report: [{'name': 'prepared', 'returncode': 0}]
            run.sleep = lambda seconds: None
            runs.append(run)
        # Host a loses contact for good at its first step after the lock: its own job.
        runs[0].rex.lose_contact_at = 'block-1'
        with ThreadPoolExecutor(2) as executor:
            reports = list(executor.map(lambda run: run.run([own], self.shipment, {'owner': 'me'}, pool), runs))
        result = merge('abc', planned, reports)
        self.assertEqual([(job['host'], job['outcome']) for job in result['jobs']],
                         [('a', 'not-run'), ('b', 'passed'), (None, 'passed')])
        self.assertIn('agent refused', result['jobs'][0]['reason'])
        self.assertEqual({attempt['host'] for shard in result['jobs'][2]['shards'] for attempt in shard['attempts']},
                         {'b'})
        self.assertEqual(result['left_behind'], {'a': {'lock': 'work/host.lock', 'sessions': ['coord-run1-own']}})

    def test_after_its_own_jobs_a_host_runs_shards_until_none_is_left(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        pool = ShardPool([(self.shards(2), ('mac', 'other'))])
        self.run_.prepare = lambda session, shipment, report: [{'name': 'prepared', 'returncode': 0}]
        report = self.run_.run([job(Step('own', ('true',)))], self.shipment, {'owner': 'me'}, pool)
        self.assertEqual([(job['id'], job['shard_of']) for job in report['jobs']],
                         [('local', None), ('split.0', 'split'), ('split.1', 'split')])
        # The failed shard waits for the other host, never this one.
        self.assertIsNone(pool.take('mac', {'split'}))
        self.assertEqual(pool.take('other', {'split'}).id, 'split.1')


if __name__ == '__main__':
    unittest.main()
