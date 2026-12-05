"""Run one host's work at a revision: take it, ship the revision, prepare stages, test, then put it back."""
import json
from pathlib import Path
import shlex
import threading
import time

from coordinator.jobs import STAGES, Step, bootstrap_python, host_tool, stage_order
from coordinator.layout import (BUNDLE, CHECKOUT, FIXTURES, HOST_TOOL, INPUTS, LOCK, LOCK_OWNER, PHOTOGRAPH_LIST,
                                PHOTOGRAPHS, RUN, STATUS_RUN, STATUS_TASK, TARGET, TOOLS, WORK_FOLDER, from_checkout,
                                in_work_folder)
from coordinator.rex import RexError, StepTimeout

# A step that runs longer is stopped with its session. Full workspace builds take minutes.
STEP_SECONDS = 3 * 60 * 60
# The exit status recorded for a step stopped at that limit, as coreutils timeout reports it.
STEP_TIMED_OUT = 124
# When Rex fails while putting a host back, the whole sequence gets this many tries this far apart,
# so a short outage does not leave the host locked. Then the report lists what was left behind.
RESTORE_ATTEMPTS = 3
RESTORE_RETRY_SECONDS = 30
# A step's wait and capture outlast a dropped link this long, retried with growing pauses, before the
# host counts as lost: long enough for a tailnet or network blip, short of hiding a host that is gone.
RECONNECT_SECONDS = 5 * 60
RECONNECT_FIRST_PAUSE = 5
RECONNECT_LONGEST_PAUSE = 60
# Preparation steps report no program status, so the run shows one record for each stage and job.
PREPARE = 'prepare'
# The stage that reads the example originals.
INPUTS_STAGE = 'inputs'
# Every session the coordinator opens is labelled with this, so putting a host back finds them all.
SESSION_PREFIX = 'coord-'
# The coordinator's own files, copied into every host's tools folder beside the registry's files.
TOOL_FILES = ((HOST_TOOL, Path(__file__).with_name('host_tool.py')), ('layout.py', Path(__file__).with_name('layout.py')))
# macOS Finder's folder settings, the one file in the example originals' folder not to copy.
FINDER_METADATA = '.DS_Store'
# The host lock: not taken, held by this run, or possibly taken by a lock step that lost contact.
FREE, HELD, UNKNOWN = 'free', 'held', 'unknown'
# The bootstrap's exit status when another run holds the lock, which may not have recorded its owner yet.
LOCK_HELD_ELSEWHERE = 3


def bootstrap(platform, lock):
    """The first command on a host. Nothing is shipped yet, so it uses only the host's own shell: make
    the tools and checkout folders, and take the lock if asked. Creating the lock folder fails when it
    exists, so only one run takes it. A lock that is already there exits with LOCK_HELD_ELSEWHERE.
    """
    folders, lock_folder = [in_work_folder(TOOLS), in_work_folder(CHECKOUT)], in_work_folder(LOCK)
    if platform == 'windows':
        return ['powershell', '-NoProfile', '-NonInteractive', '-Command',
                f"New-Item -ItemType Directory -Force {', '.join(folders)} | Out-Null"
                + (f'; New-Item -ItemType Directory {lock_folder} -ErrorAction SilentlyContinue | Out-Null'
                   f'; if (-not $?) {{ if (Test-Path {lock_folder}) {{ exit {LOCK_HELD_ELSEWHERE} }}; exit 1 }}'
                   if lock else '')]
    # Creating the folder decides who takes the lock; only after a failed create does the existing
    # folder tell a held lock from one that could not be made.
    taking = (f"{{ {shlex.join(['mkdir', lock_folder])} || {{ [ -d {shlex.quote(lock_folder)} ] "
              f"&& exit {LOCK_HELD_ELSEWHERE}; exit 1; }}; }}")
    return ['sh', '-c', ' && '.join([shlex.join(['mkdir', '-p', *folders]), *([taking] if lock else [])])]


def remove(platform, path):
    """Delete a folder relative to home, if it exists, with the host's own shell, so putting a host back
    needs neither its wrapper nor Python.
    """
    if platform == 'windows':
        return ['powershell', '-NoProfile', '-NonInteractive', '-Command',
                f'Remove-Item -Recurse -Force -ErrorAction SilentlyContinue {path}; exit 0']
    return ['rm', '-rf', path]


def reported_passed(report):
    """Whether a copied-back acceptance report says all its jobs passed."""
    try:
        return json.loads(report.read_text()).get('jobs_passed') is True
    except (OSError, ValueError, AttributeError):
        return False


class Stopped(Exception):
    """The coordinator was stopped. The host starts nothing more and is put back."""


def describe(error):
    """Rex errors and stops explain themselves. Any other exception also names its type."""
    return str(error) if isinstance(error, (RexError, Stopped)) else f'{type(error).__name__}: {error}'


class HostRun:
    """Runs steps on one host and records each one's exit status, duration and captured output.

    A RexError is lost contact with the host. It ends the host's work: the job it interrupts is not
    run, the host's later jobs are never started, and the host is put back if the lock was taken.
    """

    def __init__(self, host, rex, directory, run_id, photographs=None, stopping=None, log=print, sleep=time.sleep,
                 clock=time.monotonic):
        """`photographs`: the coordinating machine's example originals, which a run copies to the host.
        `stopping`: the run's stop flag, read before every step.
        """
        self.host, self.rex, self.directory, self.run_id, self.photographs, self.log, self.sleep, self.clock = (
            host, rex, Path(directory), run_id, photographs, log, sleep, clock)
        self.stopping = stopping or threading.Event()
        self.directory.mkdir(parents=True, exist_ok=True)
        self.lock = FREE
        # The host's home folder, which the bootstrap step reports.
        self.home = None
        # Sessions opened and not yet killed: ID to label.
        self.open = {}
        self.report = {'host': host.name, 'platform': host.platform, 'gpu': host.gpu, 'status': 'ran',
                       'reason': None, 'shipped': None, 'prepare': [], 'stages': [], 'jobs': [], 'restore': None,
                       'left_behind': None, 'seconds': None}

    def session(self, label):
        label = f'{SESSION_PREFIX}{self.run_id}-{label}'
        session = self.rex.new_session(label)
        self.open[session] = label
        return session

    def close(self, session):
        """Kill a session, which also stops anything still running in it."""
        self.rex.kill(session)
        del self.open[session]

    def reconnecting(self, request):
        """Repeat a Rex request that is safe to repeat, such as a wait, while contact is lost, pausing
        longer each time, until RECONNECT_SECONDS after the first failure, counting the failed
        requests' own time. Then the RexError stands.
        """
        deadline, pause = None, RECONNECT_FIRST_PAUSE
        while True:
            try:
                return request()
            except RexError as error:
                if deadline is None:
                    deadline = self.clock() + RECONNECT_SECONDS
                remaining = deadline - self.clock()
                if remaining <= 0:
                    raise
                pause = min(pause, remaining)
                self.log(f'[{self.host.name}] lost contact, trying again in {pause:.0f} s: {error}')
                self.sleep(pause)
                pause = min(2 * pause, RECONNECT_LONGEST_PAUSE)

    def step(self, session, folder, name, argv, cwd=None, environment=None, exited=None):
        """Run argv and keep its output. A step past STEP_SECONDS fails with STEP_TIMED_OUT and
        is stopped when its session is killed. Waiting for the step and reading its output back
        outlast a dropped link (see `reconnecting`). `exited` hears the exit status before the
        output is read back.
        """
        started = time.monotonic()
        block = self.rex.run(session, argv, f'{folder}/{name}', cwd, environment)
        try:
            code, ended = self.reconnecting(
                lambda: self.rex.wait(session, block, max(started + STEP_SECONDS - time.monotonic(), 1)))
            # Only Rex can say that a signal ended the command.
            note = f'{ended}\n' if code and ended else ''
        except StepTimeout as error:
            code, note = STEP_TIMED_OUT, f'{error}\n'
        if exited:
            exited(code)
        output = self.reconnecting(lambda: self.rex.capture(session, block)) + note
        seconds = round(time.monotonic() - started, 1)
        log = self.directory / folder / f'{name}.log'
        log.parent.mkdir(parents=True, exist_ok=True)
        log.write_text(output)
        self.log(f"[{self.host.name}] {folder}/{name}: {'passed' if code == 0 else f'FAILED ({code})'} in {seconds} s")
        return {'name': name, 'returncode': code, 'seconds': seconds, 'log': str(log), 'block': block}

    @property
    def checkout(self):
        return f'{self.home}/{WORK_FOLDER}/{CHECKOUT}'

    def command(self, session, folder, step):
        """Run a step in the checkout through the host's command prefix."""
        status = {} if folder == PREPARE else {STATUS_RUN: self.run_id, STATUS_TASK: step.name}
        environment = {'CARGO_TARGET_DIR': from_checkout(TARGET), **status, **step.environment}
        return {**self.step(session, folder, step.name, [*self.host.command_prefix, *step.argv], self.checkout,
                            environment), 'argv': list(step.argv)}

    def hook(self, session, folder, name, argv):
        """A setup or teardown command, run in the checkout without the command prefix, so a broken
        development environment cannot stop teardown from putting the host back.
        """
        return self.step(session, folder, name, list(argv), self.checkout)

    def steps(self, session, folder, steps, results):
        """Run steps in order, stopping at the first that fails, and say whether all passed. Each
        result goes into `results` as its step ends, so finished steps stay when Rex fails later.
        """
        for step in steps:
            if self.stopping.is_set():
                raise Stopped('the coordinator was stopped')
            results.append(self.command(session, folder, step))
            if results[-1]['returncode']:
                return False
        return True

    def find_home(self, session, folder, lock=False):
        """Run the bootstrap step and keep the home folder its terminal reports. When it takes the
        lock, the lock is held from the moment the step exits successfully, even if its output is
        then lost.
        """
        def exited(code):
            if lock:
                self.lock = HELD if code == 0 else UNKNOWN if code == STEP_TIMED_OUT else FREE
        result = self.step(session, folder, 'bootstrap', bootstrap(self.host.platform, lock), exited=exited)
        if result['returncode'] == 0:
            self.home = self.reconnecting(lambda: self.rex.process(session, result['block']))['home']
        return result

    def tool(self, *arguments):
        """The host tool run by the host's own Python, which works before the checkout's test interpreter exists."""
        return host_tool(self.host, *arguments, python=bootstrap_python)

    def ship_tools(self):
        for name, source in (*TOOL_FILES, *self.host.files):
            self.rex.copy_to(in_work_folder(TOOLS, name), source)

    def lock_holder(self):
        """The held lock's owner, or None when it cannot be read."""
        local = self.directory / 'lock-owner.json'
        try:
            self.rex.copy_from(in_work_folder(LOCK, LOCK_OWNER), local)
        except RexError:
            return None
        return local.read_text().strip()

    def run(self, jobs, shipment, owner, pool):
        """Run the host's whole jobs, then take shards from `pool` until none is left for this host,
        and put the host back whenever the lock was taken.
        """
        started = time.monotonic()
        try:
            shardable = pool.jobs_for(self.host.name)
            stages = stage_order([*jobs, *shardable])
            # Only the inputs stage reads the example originals.
            photographs = INPUTS_STAGE in stages
            session = self.session(PREPARE)
            try:
                prepared = self.prepare(session, shipment, owner, photographs)
            finally:
                self.close(session)
            if prepared:
                self.test(jobs, shardable, stages, pool)
        except Exception as error:
            # A stop, lost contact or anything else, such as a local log write, stops this host only.
            self.log(f'[{self.host.name}] {describe(error)}')
            self.report.update(status='stopped' if isinstance(error, Stopped) else 'error', reason=describe(error))
        finally:
            if self.lock == HELD:
                self.report['restore'] = self.restore()
            self.report['left_behind'] = self.left_behind()
            if self.report['status'] == 'ran' and self.report['left_behind']:
                self.report.update(status='error', reason='the host was not put back; see left_behind')
            self.report['seconds'] = round(time.monotonic() - started, 1)
        return self.report

    def stop(self, status, reason):
        self.report.update(status=status, reason=reason)
        return False

    def prepare(self, session, shipment, owner, photographs):
        """Take the host, then bring its checkout to the revision, with the example originals when
        `photographs`. Say whether the host is ready to test.
        """
        return self.take_host(session, owner) and self.update_checkout(session, shipment, photographs)

    def take_host(self, session, owner):
        """Take the lock, ship the tools, run setup and check the host's tools."""
        results = self.report['prepare']
        self.lock = UNKNOWN
        results.append(self.find_home(session, PREPARE, lock=True))
        if self.lock == UNKNOWN:
            return self.stop('error', 'the lock step ran too long, so the lock may be held')
        if self.lock == FREE:
            if results[-1]['returncode'] != LOCK_HELD_ELSEWHERE:
                return self.stop('error', Path(results[-1]['log']).read_text().strip())
            holder = self.lock_holder() or 'its owner is not recorded yet'
            return self.stop('busy', f'the host lock is held: {holder}')
        owner_file = self.directory / LOCK_OWNER
        owner_file.write_text(json.dumps(owner) + '\n')
        self.rex.copy_to(in_work_folder(LOCK, LOCK_OWNER), owner_file)
        self.ship_tools()
        # Setup runs before the revision is shipped, so a host that cannot run tests fails early.
        for index, argv in enumerate(self.host.setup):
            results.append(self.hook(session, PREPARE, f'setup-{index}', argv))
            if results[-1]['returncode']:
                return self.stop('error', f'setup command {index} failed')
        if not self.steps(session, PREPARE, [Step('tools', self.tool('check-tools'))], results):
            return self.stop('error', 'the host lacks a build or test tool; see the tools step')
        return True

    def update_checkout(self, session, shipment, photographs):
        """Update the checkout from a bundle of the commits it lacks, then prepare its test tools and,
        when `photographs`, the example originals.

        The checkout keeps its history between runs, and its HEAD is the last tested commit, so the
        bundle holds only the commits after that one.
        """
        results = self.report['prepare']
        if not self.steps(session, PREPARE, [Step('init', self.tool('init'))], results):
            return self.stop('error', 'preparation step init failed')
        bundle = self.directory / BUNDLE
        try:
            self.report['shipped'] = shipment.bundle(self.checkout_head(), bundle)
            if self.report['shipped']['kind'] != 'present':
                self.rex.copy_to(in_work_folder(BUNDLE), bundle)
        finally:
            bundle.unlink(missing_ok=True)
        fetch = self.report['shipped']['kind'] != 'present'
        steps = [*([Step('fetch', ('git', 'fetch', '--quiet', from_checkout(BUNDLE), shipment.ref))] if fetch else []),
                 Step('checkout', self.tool('checkout', shipment.revision)),
                 # Ignored folders, such as .local with the test interpreter, stay.
                 Step('clean', ('git', 'clean', '--quiet', '-d', '--force')),
                 Step('test-tools', (bootstrap_python(self.host.platform), 'scripts/setup_tests.py', '--install')),
                 Step('reset', self.tool('reset')),
                 *([Step('photographs', self.tool('photographs'))] if photographs else [])]
        if not self.steps(session, PREPARE, steps, results):
            return self.stop('error', f"preparation step {results[-1]['name']} failed")
        if photographs:
            self.ship_photographs()
        return True

    def ship_photographs(self):
        """Copy the example originals the host's cache lacks. Downloading them needs GitHub credentials,
        which hosts do not hold, so they come from the coordinating machine, once per host.
        """
        listing = self.directory / PHOTOGRAPH_LIST
        self.rex.copy_from(in_work_folder(RUN, PHOTOGRAPH_LIST), listing)
        present = json.loads(listing.read_text())
        # The hidden release and sample inventories go too: offline verification reads them.
        missing = [path for path in sorted(self.photographs.iterdir())
                   if path.is_file() and path.name != FINDER_METADATA and present.get(path.name) != path.stat().st_size]
        if missing:
            self.rex.copy_to(in_work_folder(PHOTOGRAPHS) + '/', *missing)
        self.report['shipped']['photographs'] = [path.name for path in missing]

    def checkout_head(self):
        """The commit the checkout last checked out, or None for a new checkout, whose HEAD names a branch."""
        local = self.directory / 'HEAD'
        self.rex.copy_from(in_work_folder(CHECKOUT, '.git', 'HEAD'), local)
        head = local.read_text().strip()
        local.unlink()
        return None if head.startswith('ref:') else head

    def test(self, jobs, shardable, stages, pool):
        """Run the `stages` that the host's jobs and the `shardable` jobs it may share need, then its
        jobs, then the shards it takes from `pool`.
        """
        self.stages(stages)
        stages = {stage['name']: stage for stage in self.report['stages']}

        def blocked(job):
            """Why the job cannot run: the stage that failed, its own or one it needs."""
            failed = [stages[name]['blocked_by'] or name for name in stage_order([job]) if not stages[name]['passed']]
            return f'stage {failed[0]} failed' if failed else None
        for job in jobs:
            self.job(job, blocked(job))
        runnable = {job.id for job in shardable if not blocked(job)}
        while (shard := pool.take(self.host.name, runnable)) is not None:
            try:
                self.job(shard)
            finally:
                # Hosts waiting for this shard must hear how it ended, whatever happened.
                pool.done(shard, self.host.name, self.report['jobs'][-1])

    def stages(self, names):
        """Run the named stages in order, each in its own session, so closing it stops a step that ran
        past its limit before the next stage starts. A stage whose required stage failed does not
        run, and records that failed stage as `blocked_by`; the others still run.
        """
        failed = {}
        for name in names:
            stage = {'name': name, 'steps': [], 'passed': False, 'blocked_by': None, 'seconds': None}
            self.report['stages'].append(stage)
            stage['blocked_by'] = next((failed[required] for required in STAGES[name].requires
                                        if required in failed), None)
            if stage['blocked_by']:
                failed[name] = stage['blocked_by']
                continue
            started = time.monotonic()
            session = self.session(f'stages-{name}')
            try:
                stage['passed'] = self.steps(session, 'stages', STAGES[name].steps(self.host), stage['steps'])
            finally:
                self.close(session)
            stage['seconds'] = round(time.monotonic() - started, 1)
            if not stage['passed']:
                failed[name] = name

    def job(self, job, blocked=None):
        """Run a job in its own Rex session, then copy back its evidence. A `blocked` reason fails it
        unrun. Lost contact before its steps end leaves the job not run; any lost contact ends the
        host's work. Any other failure fails this job only, keeping its finished steps.
        """
        result = {'id': job.id, 'shard_of': job.shard_of, 'outcome': None, 'reason': blocked, 'steps': [],
                  'evidence': [], 'seconds': None}
        self.report['jobs'].append(result)
        started = time.monotonic()
        try:
            if blocked:
                result['outcome'] = 'failed'
            else:
                session = self.session(job.id)
                try:
                    self.run_job(session, job, result)
                finally:
                    # A failure here comes after the outcome, which stays.
                    self.close(session)
        except (RexError, Stopped) as error:
            if result['outcome'] is None:
                result.update(outcome='not-run', reason=describe(error))
            raise
        except Exception as error:
            if result['outcome'] is None:
                result.update(outcome='failed', reason=describe(error))
        finally:
            result['seconds'] = round(time.monotonic() - started, 1)

    def run_job(self, session, job, result):
        """Run the job's steps, set its outcome, then copy back its evidence. A passed job whose
        evidence did not come back, or whose report does not say it passed, fails.
        """
        if self.steps(session, job.id, job.steps(self.host), result['steps']):
            result['outcome'] = 'passed'
        else:
            result.update(outcome='failed', reason=f"step {result['steps'][-1]['name']} failed")
        # Rex copies only while the server holds a session, so copy before closing this one.
        for relative in job.evidence:
            local = self.directory / job.id / Path(relative).name
            try:
                self.rex.copy_from(in_work_folder(RUN, relative), local)
                result['evidence'].append(str(local))
            except RexError as error:
                # A job that failed early may have written no evidence.
                self.log(f'[{self.host.name}] {job.id}: no evidence {relative}: {error}')
                if result['outcome'] == 'passed':
                    result.update(outcome='failed', reason=f'its evidence {relative} did not come back: {error}')
        if result['outcome'] == 'passed' and job.report:
            if not reported_passed(self.directory / job.id / Path(job.report).name):
                result.update(outcome='failed', reason=f'its report {job.report} does not show it passed')

    def restore(self, every_run=False):
        """Put the host back: kill this run's sessions, or with `every_run` every coordinator session on
        the host, run its teardown commands, delete the run's fixture copies, then release the lock. A
        run and the cleanup command share this.

        Each teardown command runs even if an earlier one failed. When Rex fails, the whole sequence
        is tried again, up to RESTORE_ATTEMPTS times, because it is safe to repeat.
        """
        for attempt in range(1, RESTORE_ATTEMPTS + 1):
            restored = {'killed': [], 'teardown': [], 'drop_fixtures': None, 'unlock': None, 'error': None}
            try:
                listed = dict(self.rex.sessions())
                prefix = SESSION_PREFIX if every_run else f'{SESSION_PREFIX}{self.run_id}-'
                stale = {session: label for session, label in listed.items() if label.startswith(prefix)}
                if stale:
                    self.rex.kill(*stale)
                restored['killed'] = sorted(stale.values())
                # Whatever the server no longer holds is closed, including sessions it lost on its own.
                self.open = {session: label for session, label in self.open.items()
                             if session in listed and session not in stale}
                session = self.session('restore')
                try:
                    if self.home is None:
                        found = self.find_home(session, 'restore')
                        if found['returncode']:
                            restored['error'] = 'the bootstrap step failed'
                            return restored
                    self.ship_tools()
                    # Each teardown command has its own session, so one that ran past its limit is
                    # stopped before the next starts.
                    for index, argv in enumerate(self.host.teardown):
                        own = self.session(f'restore-teardown-{index}')
                        try:
                            restored['teardown'].append(self.hook(own, 'restore', f'teardown-{index}', argv))
                        finally:
                            self.close(own)
                    platform = self.host.platform
                    restored['drop_fixtures'] = self.step(session, 'restore', 'drop-fixtures',
                                                         remove(platform, in_work_folder(RUN, INPUTS, FIXTURES)))
                    restored['unlock'] = self.step(session, 'restore', 'unlock', remove(platform, in_work_folder(LOCK)))
                    if restored['unlock']['returncode'] == 0:
                        self.lock = FREE
                    return restored
                finally:
                    self.close(session)
            except RexError as error:
                restored['error'] = describe(error)
                self.log(f'[{self.host.name}] putting the host back failed, attempt {attempt} of {RESTORE_ATTEMPTS}: '
                         f'{error}')
                if attempt < RESTORE_ATTEMPTS:
                    self.sleep(RESTORE_RETRY_SECONDS)
            except Exception as error:
                # Not Rex, such as a local log write, so another attempt would fail the same way.
                restored['error'] = describe(error)
                return restored
        return restored

    def left_behind(self):
        """What the run may have left on the host, or None when it put everything back."""
        left = {}
        if self.lock != FREE:
            left['lock'] = in_work_folder(LOCK)
        restored, hooks = self.report['restore'], self.host.teardown
        if restored and hooks and not (len(restored['teardown']) == len(hooks)
                                       and all(step['returncode'] == 0 for step in restored['teardown'])):
            left['teardown'] = [list(argv) for argv in hooks]
        if restored and not (restored['drop_fixtures'] and restored['drop_fixtures']['returncode'] == 0):
            left['fixtures'] = in_work_folder(RUN, INPUTS, FIXTURES)
        if self.open:
            left['sessions'] = sorted(self.open.values())
        return left or None
