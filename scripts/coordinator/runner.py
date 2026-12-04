"""Run one host's assigned jobs at a revision: take its lock, ship and check out the revision, build and test."""

import json
from pathlib import Path
import time

from coordinator.jobs import Step, test_python
from coordinator.rex import RexError
from coordinator.shells import LOCK_HELD, SHELLS

# A step that runs longer is stopped with its session. Full workspace builds take minutes.
STEP_SECONDS = 3 * 60 * 60
BUNDLE = 'revision.bundle'


def checkout(host):
    return host.work_folder + '/checkout'


def checkout_environment():
    # Relative to the checkout, where every build and test step runs, so the target
    # lives beside the checkout in the host's work folder.
    return {'CARGO_TARGET_DIR': '../target'}


def prepare_steps(host, revision, ref):
    """Fetch the shipped bundle into the host's own checkout and prepare its test tools.

    Windows Git defaults to CRLF checkouts, which differ from the repository's files.
    """
    bootstrap = 'python' if host.platform == 'windows' else 'python3'
    return [
        Step('autocrlf', ('git', 'config', 'core.autocrlf', 'false')),
        Step('fetch', ('git', 'fetch', '--quiet', '../' + BUNDLE, ref)),
        Step('checkout', ('git', 'checkout', '--quiet', '--force', '--detach', revision)),
        # Ignored folders, such as .local with the test interpreter, stay.
        Step('clean', ('git', 'clean', '--quiet', '-d', '--force')),
        *(Step(f'setup-{index}', argv) for index, argv in enumerate(host.setup)),
        Step('test-tools', (bootstrap, 'scripts/setup_tests.py', '--install')),
        Step('interpreter', (test_python(host.platform), '--version')),
    ]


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

    def steps(self, session, folder, steps, cwd=None, results=None):
        """Run steps in order in cwd (default the checkout), stopping at the first failure.

        Results go into `results` as each step ends, so a caller keeps them if Rex fails later.
        """
        results = [] if results is None else results
        for step in steps:
            argv = self.shell.command(self.host.environment, cwd or checkout(self.host),
                                      {**checkout_environment(), **step.environment}, list(step.argv))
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

    def run(self, jobs, revision, ref, bundle, owner):
        report = {'host': self.host.name, 'platform': self.host.platform, 'gpu': self.host.gpu,
                  'status': 'ran', 'reason': None, 'prepare': [], 'jobs': [], 'unlock': None}
        started = time.monotonic()
        locked = False
        try:
            session = self.session('prepare')
            try:
                lock = self.step(session, 'prepare', 'lock', self.shell.lock(self.host.lock, json.dumps(owner)))
                report['prepare'].append(lock)
                if lock['returncode']:
                    report.update(status='busy' if lock['returncode'] == LOCK_HELD else 'error',
                                  reason=Path(lock['log']).read_text().strip())
                    return report
                locked = True
                report['prepare'] += self.prepare(session, revision, ref, bundle)
            finally:
                self.close(session)
            if report['prepare'][-1]['returncode']:
                report.update(status='error', reason=f"preparation step {report['prepare'][-1]['name']} failed")
                return report
            for job in jobs:
                report['jobs'].append(self.job(job))
        except RexError as error:
            # When the lock step itself lost contact, it may have taken the lock.
            unknown = '' if locked or report['prepare'] else f' (the host lock {self.host.lock} may be held)'
            report.update(status='error', reason=f'{error}{unknown}')
        finally:
            if locked:
                report['unlock'] = self.unlock()
                if report['unlock']['returncode'] and report['status'] == 'ran':
                    report.update(status='error', reason=f'could not release the host lock {self.host.lock}')
            report['seconds'] = round(time.monotonic() - started, 1)
        return report

    def unlock(self):
        """Release the lock from a fresh session, after the sessions that ran under it are closed."""
        try:
            session = self.session('unlock')
        except RexError as error:
            return {'name': 'unlock', 'returncode': None, 'error': str(error)}
        try:
            return self.step(session, 'prepare', 'unlock', self.shell.unlock(self.host.lock))
        except RexError as error:
            return {'name': 'unlock', 'returncode': None, 'error': str(error)}
        finally:
            self.close(session)

    def prepare(self, session, revision, ref, bundle):
        # git init, run from home, creates the work folder and is harmless on an existing checkout.
        results = self.steps(session, 'prepare', [Step('init', ('git', 'init', '--quiet', checkout(self.host)))], '.')
        if results[-1]['returncode']:
            return results
        self.rex.copy_to(bundle, f'{self.host.work_folder}/{BUNDLE}')
        return results + self.steps(session, 'prepare', prepare_steps(self.host, revision, ref))

    def job(self, job):
        """Run a job in its own Rex session. A Rex failure fails this job only, keeping its finished steps."""
        steps = job.steps(self.host.platform)
        result = {'id': job.id, 'planned_steps': len(steps), 'steps': [], 'error': None}
        started = time.monotonic()
        try:
            session = self.session(job.id)
            try:
                self.steps(session, job.id, steps, results=result['steps'])
            finally:
                self.close(session)
        except RexError as error:
            result['error'] = str(error)
        result['seconds'] = round(time.monotonic() - started, 1)
        return result
