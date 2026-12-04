"""Run one host's assigned jobs at a revision: take its lock, ship and check out the revision, prepare shared stages, then test."""
import json
from pathlib import Path
import re
import time

from coordinator.jobs import HOST_RUN, HOST_TOOL, STAGES, Step, host_tool, stage_order
from coordinator.report import job_outcome
from coordinator.rex import RexError, StepTimeout
from coordinator.shells import LOCK_HELD, NO_LOCK, SHELLS

# A step that runs longer is stopped with its session. Full workspace builds take minutes.
STEP_SECONDS = 3 * 60 * 60
# The exit status recorded for a step stopped at that limit, as coreutils timeout reports it.
STEP_TIMED_OUT = 124
# After Rex fails, teardown and unlock get this many tries this far apart, so a short outage
# does not leave the host locked. Then the report lists what was left behind.
FINISH_ATTEMPTS = 3
FINISH_RETRY_SECONDS = 30
# Every session the coordinator opens is labelled with this, so cleanup can find them.
SESSION_PREFIX = 'coord-'
# The `owner` a coordinator run records in the lock's owner.json. Cleanup releases only such locks.
LOCK_OWNER = 'coordinate.py'
BUNDLE = 'revision.bundle'
HOST_TOOL_SOURCE = Path(__file__).with_name('host_tool.py')


def checkout(host):
    return host.work_folder + '/checkout'


def checkout_environment():
    # Relative to the checkout, where every build and test step runs, so the target
    # lives beside the checkout in the host's work folder.
    return {'CARGO_TARGET_DIR': '../target'}


def from_checkout(host, relative):
    """A path relative to the checkout, as a path relative to the host's home."""
    return host.work_folder + '/' + relative.removeprefix('../')


def prepare_steps(host, revision, ref, fetch):
    """Fetch the shipped bundle, if one was needed, into the host's own checkout and prepare its test tools.

    Windows Git defaults to CRLF checkouts, which differ from the repository's files.
    """
    bootstrap = 'python' if host.platform == 'windows' else 'python3'
    return [
        Step('autocrlf', ('git', 'config', 'core.autocrlf', 'false')),
        *([Step('fetch', ('git', 'fetch', '--quiet', '../' + BUNDLE, ref))] if fetch else []),
        Step('checkout', (bootstrap, HOST_TOOL, 'checkout', revision)),
        # Ignored folders, such as .local with the test interpreter, stay.
        Step('clean', ('git', 'clean', '--quiet', '-d', '--force')),
        Step('test-tools', (bootstrap, 'scripts/setup_tests.py', '--install')),
        Step('run-folder', host_tool(host, 'reset', HOST_RUN)),
    ]


def describe(error):
    """Rex errors explain themselves. Any other exception also names its type."""
    return str(error) if isinstance(error, RexError) else f'{type(error).__name__}: {error}'


class HostRun:
    """Runs steps on one host and records each one's exit status, duration and captured output.

    The first RexError is taken as lost contact with the host: the host gets no more work, and
    the job it was running and every later one are reported not run, with that error as the reason.
    """

    def __init__(self, host, rex, directory, run_id, log=print):
        self.host, self.rex, self.directory, self.run_id, self.log = host, rex, Path(directory), run_id, log
        self.shell = SHELLS[host.platform]
        self.sleep = time.sleep
        self.lost = None
        # Sessions opened and not yet killed: ID to label.
        self.open = {}

    def step(self, session, folder, name, argv):
        """Run argv and keep its output. A step past STEP_SECONDS fails with STEP_TIMED_OUT and
        is stopped when its session is killed.
        """
        started = time.monotonic()
        log = self.directory / folder / f'{name}.log'
        log.parent.mkdir(parents=True, exist_ok=True)
        try:
            code, block = self.rex.run(session, argv, STEP_SECONDS)
        except StepTimeout as error:
            code, output = STEP_TIMED_OUT, f'{error}\n'
        else:
            try:
                output = self.rex.capture(session, block)
            except RexError as error:
                # The command ran and its exit status is known; keep it, so a lock it took is released.
                self.lose(error)
                output = f'(output not captured: {error})\n'
        seconds = round(time.monotonic() - started, 1)
        log.write_text(output)
        self.log(f"[{self.host.name}] {folder}/{name}: {'passed' if code == 0 else f'FAILED ({code})'} in {seconds} s")
        return {'name': name, 'returncode': code, 'seconds': seconds, 'log': str(log)}

    def command(self, cwd, environment, argv):
        """A command in the host's environment and command prefix, run in cwd relative to home."""
        return self.shell.command(self.host.environment, cwd, environment, [*self.host.command_prefix, *argv])

    def hook(self, session, name, argv):
        """A setup or teardown command, run from home in the plain login shell, without the host's
        environment or command prefix. Hooks are host plumbing, so a broken development environment
        cannot stop teardown from putting the host back.
        """
        return self.step(session, 'prepare', name, self.shell.command('', '.', {}, list(argv)))

    def steps(self, session, folder, steps, cwd=None, results=None):
        """Run steps in order in cwd (default the checkout), stopping at the first failure.

        Results go into `results` as each step ends, so a caller keeps them if Rex fails later.
        """
        results = [] if results is None else results
        for step in steps:
            argv = self.command(cwd or checkout(self.host), {**checkout_environment(), **step.environment},
                                list(step.argv))
            results.append({**self.step(session, folder, step.name, argv), 'argv': list(step.argv)})
            if results[-1]['returncode'] or self.lost:
                break
        return results

    def session(self, label):
        label = f'{SESSION_PREFIX}{self.run_id}-{label}'
        session = self.rex.new_session(label)
        self.open[session] = label
        return session

    def close(self, session):
        """Kill a session, which also stops anything still running in it. A failure is only logged,
        and the session stays in `open` for teardown or the report.
        """
        try:
            self.rex.kill(session)
            del self.open[session]
        except RexError as error:
            self.lose(error)

    def lose(self, error):
        """Record lost contact with the host. The first loss is the reason the host stopped."""
        self.log(f'[{self.host.name}] {error}')
        self.lost = self.lost or describe(error)

    def run(self, jobs, shipment, owner, pool=None):
        """Run the host's own jobs, then take shards from `pool`, if given, until none is left for this host."""
        report = {'host': self.host.name, 'platform': self.host.platform, 'gpu': self.host.gpu,
                  'status': 'ran', 'reason': None, 'shipped': None, 'prepare': [], 'stages': [], 'jobs': [],
                  'teardown': [], 'fixture_cleanup': None, 'unlock': None, 'left_behind': None}
        started = time.monotonic()
        # Whether the lock step started, and its result once it ended.
        attempted, lock = False, None
        try:
            session = self.session('prepare')
            try:
                attempted = True
                lock = self.step(session, 'prepare', 'lock', self.shell.lock(self.host.lock, json.dumps(owner)))
                report['prepare'].append(lock)
                if lock['returncode']:
                    report.update(status='busy' if lock['returncode'] == LOCK_HELD else 'error',
                                  reason=Path(lock['log']).read_text().strip())
                    return report
                self.prepare(session, shipment, report)
            finally:
                self.close(session)
            if self.lost:
                return report
            if report['prepare'][-1]['returncode']:
                report.update(status='error', reason=f"preparation step {report['prepare'][-1]['name']} failed")
                return report
            shardable = pool.jobs_for(self.host.name) if pool else []
            self.stages([*jobs, *shardable], report['stages'])
            passed = {stage['name'] for stage in report['stages'] if stage['passed']}

            def missing(job):
                return [name for name in stage_order([job]) if name not in passed]
            for job in jobs:
                report['jobs'].append(self.job(job, f'stage {missing(job)[0]} did not pass' if missing(job) else None))
            runnable = {job.id for job in shardable if not missing(job)}
            while pool and not self.lost and (shard := pool.take(self.host.name, runnable)) is not None:
                result = None
                try:
                    result = self.job(shard)
                    report['jobs'].append(result)
                finally:
                    # Hosts waiting for this shard must hear how it ended, whatever happened.
                    pool.done(shard, self.host.name, job_outcome(result))
        except Exception as error:
            # A Rex failure or anything else, such as a local log write, stops this host only.
            if isinstance(error, RexError):
                self.lose(error)
            report.update(status='error', reason=describe(error))
        finally:
            locked = lock is not None and lock['returncode'] == 0
            if locked:
                self.finish(any(stage['name'] == 'inputs' for stage in report['stages']), report)
            # A lock step that lost contact or ran too long may have taken the lock.
            report['left_behind'] = self.left_behind(
                report, locked, attempted and (lock is None or lock['returncode'] == STEP_TIMED_OUT))
            # Lost contact explains whatever else went wrong after it.
            if self.lost and report['status'] != 'busy':
                report.update(status='error', reason=self.lost)
            elif report['status'] == 'ran' and report['left_behind']:
                report.update(status='error', reason='the host was not put back; see left_behind')
            report['seconds'] = round(time.monotonic() - started, 1)
        return report

    def finish(self, cleanup, report):
        """Kill the sessions still open, run the host's teardown commands, delete the run's fixture
        copies when inputs were prepared, then release the lock from a fresh session. Each teardown
        command runs even if an earlier one failed. When Rex fails, the whole sequence is tried
        again, up to FINISH_ATTEMPTS times, because it is safe to repeat.
        """
        for attempt in range(1, FINISH_ATTEMPTS + 1):
            report['teardown'] = []
            try:
                # One at a time, so a session Rex no longer knows cannot stop the others or teardown.
                for stale in list(self.open):
                    self.close(stale)
                session = self.session('unlock')
                try:
                    self.teardown(session, report['teardown'])
                    if cleanup:
                        report['fixture_cleanup'] = self.steps(
                            session, 'prepare', [Step('cleanup', host_tool(self.host, 'cleanup', HOST_RUN))])[0]
                    report['unlock'] = self.step(session, 'prepare', 'unlock', self.shell.unlock(self.host.lock))
                    return
                finally:
                    self.close(session)
            except RexError as error:
                report['unlock'] = {'name': 'unlock', 'returncode': None, 'error': describe(error)}
                self.lose(error)
                self.log(f'[{self.host.name}] teardown and unlock failed, attempt {attempt} of {FINISH_ATTEMPTS}')
                if attempt < FINISH_ATTEMPTS:
                    self.sleep(FINISH_RETRY_SECONDS)
            except Exception as error:
                # Not Rex, such as a local log write, so another attempt would fail the same way.
                report['unlock'] = {'name': 'unlock', 'returncode': None, 'error': describe(error)}
                return

    def teardown(self, session, results):
        """Run every teardown command into `results`, each even if an earlier one failed."""
        for index, argv in enumerate(self.host.teardown):
            results.append(self.hook(session, f'teardown-{index}', argv))

    def left_behind(self, report, locked, lock_unknown):
        """What the run may have left on the host, or None when it put everything back.
        `locked`: the run took the lock, so `finish` ran. `lock_unknown`: the lock step lost contact.
        """
        left = {}
        if lock_unknown or locked and report['unlock']['returncode'] != 0:
            left['lock'] = self.host.lock
        hooks = self.host.teardown
        if locked and hooks and not (len(report['teardown']) == len(hooks)
                                     and all(step['returncode'] == 0 for step in report['teardown'])):
            left['teardown'] = [list(argv) for argv in hooks]
        if self.open:
            left['sessions'] = sorted(self.open.values())
        return left or None

    def clean_up(self):
        """Put back what an interrupted run left on the host: kill every coordinator session, run the
        teardown commands, then release the lock if a coordinator run holds it. Another tool's lock stays.
        """
        report = {'host': self.host.name, 'killed': [], 'teardown': [], 'lock': None, 'unlock': None}
        stale = {session: label for session, label in self.rex.sessions() if label.startswith(SESSION_PREFIX)}
        if stale:
            self.rex.kill(*stale)
            report['killed'] = sorted(stale.values())
        session = self.session('cleanup')
        try:
            self.teardown(session, report['teardown'])
            owner = self.step(session, 'cleanup', 'lock-owner', self.shell.owner(self.host.lock))
            if owner['returncode'] == NO_LOCK:
                return report
            text = Path(owner['log']).read_text().strip()
            try:
                report['lock'] = json.loads(text)
            except ValueError:
                report['lock'] = text
            if isinstance(report['lock'], dict) and report['lock'].get('owner') == LOCK_OWNER:
                report['unlock'] = self.step(session, 'cleanup', 'unlock', self.shell.unlock(self.host.lock))
            return report
        finally:
            self.close(session)

    def prepare(self, session, shipment, report):
        """Update the checkout from a bundle of the commits it lacks, then prepare its tools.

        The checkout keeps its history between runs, and its HEAD is the last tested commit,
        so the bundle holds only the commits after that one. Steps go into the report as they end.
        """
        results = report['prepare']
        # Setup runs first, so a host that cannot run tests fails before anything is shipped.
        # git init, run from home, creates the work folder and is harmless on an existing checkout.
        for index, argv in enumerate(self.host.setup):
            results.append(self.hook(session, f'setup-{index}', argv))
            if results[-1]['returncode'] or self.lost:
                return
        self.steps(session, 'prepare', [Step('init', ('git', 'init', '--quiet', checkout(self.host)))], '.', results)
        if results[-1]['returncode'] or self.lost:
            return
        # A new checkout has no HEAD yet, so this step may fail without failing preparation.
        head = self.step(session, 'prepare', 'head', self.command(
            checkout(self.host), {}, ['git', 'rev-parse', '--verify', '--quiet', 'HEAD']))
        results.append(head)
        if self.lost:
            return
        found = re.findall(r'^[0-9a-f]{40}$', Path(head['log']).read_text(), re.MULTILINE)
        bundle = self.directory / BUNDLE
        bundle.parent.mkdir(parents=True, exist_ok=True)
        try:
            report['shipped'] = shipment.bundle(found[-1] if head['returncode'] == 0 and found else None, bundle)
            if report['shipped']['kind'] != 'present':
                self.rex.copy_to(bundle, f'{self.host.work_folder}/{BUNDLE}')
        finally:
            bundle.unlink(missing_ok=True)
        self.rex.copy_to(HOST_TOOL_SOURCE, from_checkout(self.host, HOST_TOOL))
        self.steps(session, 'prepare', prepare_steps(
            self.host, shipment.revision, shipment.ref, report['shipped']['kind'] != 'present'), results=results)

    def stages(self, jobs, results):
        """Run the stages the jobs need, in one session, stopping at the first that fails.

        Each stage goes into `results` as it starts, so a caller keeps it if Rex fails later.
        """
        names = stage_order(jobs)
        if not names:
            return
        session = self.session('stages')
        try:
            for name in names:
                started = time.monotonic()
                stage = {'name': name, 'steps': [], 'passed': False, 'seconds': None}
                results.append(stage)
                self.steps(session, 'stages', STAGES[name].steps(self.host), results=stage['steps'])
                stage.update(passed=stage['steps'][-1]['returncode'] == 0,
                             seconds=round(time.monotonic() - started, 1))
                if not stage['passed'] or self.lost:
                    break
        finally:
            self.close(session)

    def job(self, job, blocked=None):
        """Run a job in its own Rex session, then copy back its evidence. A `blocked` reason fails it unrun.

        Any failure fails this job only, keeping its finished steps.
        """
        result = {'id': job.id, 'shard_of': job.shard_of, 'planned_steps': None, 'steps': [], 'error': blocked,
                  'not_run': self.lost, 'evidence': [], 'started': time.time()}
        started = time.monotonic()
        try:
            steps = job.steps(self.host)
            result['planned_steps'] = len(steps)
            if not (blocked or self.lost):
                self.run_job(job, steps, result)
                # A step whose output was lost ended the job early, so its outcome is unknown.
                result['not_run'] = self.lost
        except RexError as error:
            # Lost contact leaves this job's outcome unknown, so it did not run rather than failed.
            self.lose(error)
            result['not_run'] = self.lost
        except Exception as error:
            result['error'] = describe(error)
        result['seconds'] = round(time.monotonic() - started, 1)
        return result

    def run_job(self, job, steps, result):
        session = self.session(job.id)
        try:
            self.steps(session, job.id, steps, results=result['steps'])
            # Rex copies only while the server holds a session, so copy before closing this one.
            for relative in job.evidence:
                local = self.directory / job.id / Path(relative).name
                try:
                    self.rex.copy_from(from_checkout(self.host, f'{HOST_RUN}/{relative}'), local)
                    result['evidence'].append(str(local))
                except RexError as error:
                    self.log(f'[{self.host.name}] {job.id}: no evidence {relative}: {error}')
        finally:
            self.close(session)
