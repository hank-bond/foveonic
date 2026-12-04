"""Run one host's assigned jobs at a revision: take its lock, ship and check out the revision, prepare shared stages, then test."""
import json
from pathlib import Path
import re
import time

from coordinator.jobs import HOST_RUN, HOST_TOOL, STAGES, Step, host_tool, stage_order
from coordinator.report import job_outcome
from coordinator.rex import RexError
from coordinator.shells import LOCK_HELD, SHELLS

# A step that runs longer is stopped with its session. Full workspace builds take minutes.
STEP_SECONDS = 3 * 60 * 60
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
    """Runs steps on one host and records each one's exit status, duration and captured output."""

    def __init__(self, host, rex, directory, run_id, log=print):
        self.host, self.rex, self.directory, self.run_id, self.log = host, rex, Path(directory), run_id, log
        self.shell = SHELLS[host.platform]

    def step(self, session, folder, name, argv):
        started = time.monotonic()
        code, block = self.rex.run(session, argv, STEP_SECONDS)
        seconds = round(time.monotonic() - started, 1)
        log = self.directory / folder / f'{name}.log'
        log.parent.mkdir(parents=True, exist_ok=True)
        log.write_text(self.rex.capture(session, block))
        self.log(f"[{self.host.name}] {folder}/{name}: {'passed' if code == 0 else f'FAILED ({code})'} in {seconds} s")
        return {'name': name, 'returncode': code, 'seconds': seconds, 'log': str(log)}

    def command(self, cwd, environment, argv):
        """A command in the host's environment and command prefix, run in cwd relative to home."""
        return self.shell.command(self.host.environment, cwd, environment, [*self.host.command_prefix, *argv])

    def steps(self, session, folder, steps, cwd=None, results=None):
        """Run steps in order in cwd (default the checkout), stopping at the first failure.

        Results go into `results` as each step ends, so a caller keeps them if Rex fails later.
        """
        results = [] if results is None else results
        for step in steps:
            argv = self.command(cwd or checkout(self.host), {**checkout_environment(), **step.environment},
                                list(step.argv))
            results.append({**self.step(session, folder, step.name, argv), 'argv': list(step.argv)})
            if results[-1]['returncode']:
                break
        return results

    def session(self, label):
        return self.rex.new_session(f'coord-{self.run_id}-{label}')

    def close(self, session):
        """Kill a session, which also stops anything still running in it. A failure is only logged."""
        try:
            self.rex.kill(session)
        except RexError as error:
            self.log(f'[{self.host.name}] {error}')

    def run(self, jobs, shipment, owner, pool=None):
        """Run the host's own jobs, then take shards from `pool`, if given, until none is left for this host."""
        report = {'host': self.host.name, 'platform': self.host.platform, 'gpu': self.host.gpu,
                  'status': 'ran', 'reason': None, 'shipped': None, 'prepare': [], 'stages': [], 'jobs': [],
                  'teardown': [], 'unlock': None}
        started = time.monotonic()
        # Whether the lock step started, and whether it took the lock.
        attempted = locked = False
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
                locked = True
                self.prepare(session, shipment, report)
            finally:
                self.close(session)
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
            while pool and (shard := pool.take(self.host.name, runnable)) is not None:
                result = None
                try:
                    result = self.job(shard)
                    report['jobs'].append(result)
                finally:
                    # Hosts waiting for this shard must hear how it ended, whatever happened.
                    pool.done(shard, self.host.name, result is not None and job_outcome(result) == 'passed')
        except Exception as error:
            # A Rex failure or anything else, such as a local log write, stops this host only.
            # When the lock step itself lost contact, it may have taken the lock.
            unknown = f' (the host lock {self.host.lock} may be held)' if attempted and not report['prepare'] else ''
            report.update(status='error', reason=f'{describe(error)}{unknown}')
        finally:
            if locked:
                report['unlock'] = self.finish(any(stage['name'] == 'inputs' for stage in report['stages']),
                                               report['teardown'])
                if report['status'] == 'ran' and any(step['returncode'] for step in report['teardown']):
                    report.update(status='error', reason='a teardown command failed')
                if report['unlock']['returncode'] and report['status'] == 'ran':
                    report.update(status='error', reason=f'could not release the host lock {self.host.lock}')
            report['seconds'] = round(time.monotonic() - started, 1)
        return report

    def finish(self, cleanup, teardown):
        """Run the host's teardown commands into `teardown`, delete the run's fixture copies when
        inputs were prepared, then release the lock, from a fresh session after the sessions that
        ran under it are closed. Each teardown command runs even if an earlier one failed.
        """
        try:
            session = self.session('unlock')
        except RexError as error:
            return {'name': 'unlock', 'returncode': None, 'error': str(error)}
        try:
            for index, argv in enumerate(self.host.teardown):
                self.steps(session, 'prepare', [Step(f'teardown-{index}', argv)], '.', teardown)
            if cleanup:
                self.steps(session, 'prepare', [Step('cleanup', host_tool(self.host, 'cleanup', HOST_RUN))])
            return self.step(session, 'prepare', 'unlock', self.shell.unlock(self.host.lock))
        except Exception as error:
            return {'name': 'unlock', 'returncode': None, 'error': describe(error)}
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
        self.steps(session, 'prepare', [*(Step(f'setup-{index}', argv) for index, argv in enumerate(self.host.setup)),
                                        Step('init', ('git', 'init', '--quiet', checkout(self.host)))], '.', results)
        if results[-1]['returncode']:
            return
        # A new checkout has no HEAD yet, so this step may fail without failing preparation.
        head = self.step(session, 'prepare', 'head', self.command(
            checkout(self.host), {}, ['git', 'rev-parse', '--verify', '--quiet', 'HEAD']))
        results.append(head)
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
                if not stage['passed']:
                    break
        finally:
            self.close(session)

    def job(self, job, blocked=None):
        """Run a job in its own Rex session, then copy back its evidence. A `blocked` reason fails it unrun.

        Any failure fails this job only, keeping its finished steps.
        """
        result = {'id': job.id, 'shard_of': job.shard_of, 'planned_steps': None, 'steps': [], 'error': blocked,
                  'evidence': [], 'started': time.time()}
        started = time.monotonic()
        try:
            steps = job.steps(self.host)
            result['planned_steps'] = len(steps)
            if not blocked:
                self.run_job(job, steps, result)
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
