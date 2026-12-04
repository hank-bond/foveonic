"""Run the host runner against a local stand-in for Rex that executes POSIX scripts in a temporary home."""

import dataclasses
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from unittest import mock

from coordinator.jobs import STAGES, Job, Stage, Step
from coordinator.runner import HOST_TOOL_SOURCE, HostRun
from coordinator.rex import RexError
from coordinator.shells import LOCK_HELD, SHELLS
from coordinator.shards import ShardPool
from coordinator.test_jobs import REGISTRY


class LocalRex:
    """Runs each terminal's argv as a local process with HOME set to a temporary folder.

    `fail_capture` names a block whose capture raises `capture_error`, as when Rex loses its connection.
    """

    def __init__(self, home, fail_capture=None):
        self.home, self.outputs, self.sessions, self.killed, self.copied = home, {}, [], [], []
        self.fail_capture, self.capture_error = fail_capture, RexError('connection lost')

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
            raise self.capture_error
        return self.outputs[block]

    def copy_to(self, local, remote):
        self.copied.append((local, remote))

    def copy_from(self, remote, local):
        source = self.home / remote
        if not source.is_file():
            raise RexError(f'no file {remote}')
        Path(local).write_bytes(source.read_bytes())

    def kill(self, session):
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
        (self.home / 'work').write_text('a file where the lock folder belongs')
        report = self.run_.run([job()], self.shipment, {'owner': 'me'})
        self.assertEqual(report['status'], 'error')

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

    def test_a_rex_failure_in_one_job_keeps_finished_jobs_and_runs_the_rest(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        # Blocks: 0 lock, 1 first job's step, 2 the step whose capture fails, 3 last job, 4 unlock.
        self.rex.fail_capture = 'block-2'
        first, broken, last = (job(Step('ok', ('true',)), name=name) for name in ('first', 'broken', 'last'))
        report = self.jobs_run([first, broken, last])
        self.assertEqual([job['id'] for job in report['jobs']], ['first', 'broken', 'last'])
        self.assertEqual([len(job['steps']) for job in report['jobs']], [1, 0, 1])
        self.assertIn('connection lost', report['jobs'][1]['error'])
        self.assertFalse((self.home / self.host.lock).exists())
        self.assertIn('coord-run1-broken', self.rex.killed)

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
        self.assertEqual((report['status'], report['reason']), ('error', 'a teardown command failed'))

    def test_the_command_prefix_comes_before_every_step(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        self.run_.host = dataclasses.replace(self.host, command_prefix=('env', 'PREFIXED=yes'))
        report = self.run_.job(job(Step('show', ('sh', '-c', 'echo $PREFIXED'))))
        self.assertEqual(Path(report['steps'][0]['log']).read_text().strip(), 'yes')

    def test_after_its_own_jobs_a_host_runs_shards_until_none_is_left(self):
        (self.home / 'work/checkout').mkdir(parents=True)
        shards = tuple(Job(f'split.{index}', frozenset({'macos'}), frozenset(), shard_of='split',
                           steps=lambda host, index=index: [Step('s', ('sh', '-c', f'exit {index}'))])
                       for index in range(2))
        split = Job('split', frozenset({'macos'}), frozenset(), lambda host: [], shards=shards)
        pool = ShardPool([(split, ('mac', 'other'))])
        self.run_.prepare = lambda session, shipment, report: [{'name': 'prepared', 'returncode': 0}]
        report = self.run_.run([job(Step('own', ('true',)))], self.shipment, {'owner': 'me'}, pool)
        self.assertEqual([(job['id'], job['shard_of']) for job in report['jobs']],
                         [('local', None), ('split.0', 'split'), ('split.1', 'split')])
        # The failed shard waits for the other host, never this one.
        self.assertIsNone(pool.take('mac', {'split'}))
        self.assertEqual(pool.take('other', {'split'}).id, 'split.1')


if __name__ == '__main__':
    unittest.main()
