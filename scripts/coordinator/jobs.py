"""Declare coordinator jobs and plan which registered hosts run each selected job."""

from dataclasses import dataclass, field
from typing import Callable

from change_gate import PYTHON_SUITES, TEST_STACK
from coordinator.hosts import Host


@dataclass(frozen=True)
class Step:
    """One command run in the host's checkout, with extra environment variables."""
    name: str
    argv: tuple
    environment: dict = field(default_factory=dict)


@dataclass(frozen=True)
class Job:
    id: str
    platforms: frozenset
    # Host capabilities the job requires, from the registry's capability names.
    needs: frozenset
    # 'host' runs the job whole on each selected host. Splitting a job across hosts
    # ('shardable') and reusing a launched app between jobs (clean_start) come later.
    placement: str
    steps: Callable[[str], list]  # platform -> list of Step


def test_python(platform):
    """The shared test interpreter that scripts/setup_tests.py prepares in the checkout."""
    return '.local/test-python/' + ('Scripts/python.exe' if platform == 'windows' else 'bin/python')


def _cargo_test(*arguments):
    return ('cargo', 'test', '--locked', '--release', *arguments)


def _stack():
    return {'RUST_MIN_STACK': TEST_STACK}


JOBS = {job.id: job for job in (
    # The profiling and scripts suites fail on Windows (see the Windows release plan).
    Job('python-suites', frozenset({'macos', 'linux'}), frozenset(), 'host',
        lambda platform: [Step('python-' + suite.replace('/', '-'),
                               (test_python(platform), '-m', 'unittest', 'discover', '-s', suite, '-p', 'test_*.py'))
                          for suite in PYTHON_SUITES]),
    Job('rust-x3f', frozenset({'macos', 'windows', 'linux'}), frozenset(), 'host',
        lambda platform: [Step('x3f-tests', _cargo_test('-p', 'foveonic', '--lib', 'x3f::', '--', '--test-threads=1'),
                               _stack())]),
    Job('rust-workspace', frozenset({'macos', 'windows', 'linux'}), frozenset(), 'host',
        lambda platform: [Step('build-tests', _cargo_test('--workspace', '--no-run')),
                          Step('workspace-tests', _cargo_test('--workspace', '--', '--test-threads=1'), _stack())]),
)}


@dataclass(frozen=True)
class Assignment:
    host: Host
    job: Job


def eligible(job, host):
    return host.platform in job.platforms and job.needs <= host.capabilities


def plan(registry, selectors, jobs=JOBS):
    """Assign each selected job to hosts, in registry order.

    A selector is `JOB` (every eligible host) or `JOB@HOST` (that host only).
    """
    chosen = []
    for selector in selectors:
        job_id, _, host_name = selector.partition('@')
        if job_id not in jobs:
            raise ValueError(f'unknown job: {job_id}')
        job = jobs[job_id]
        if job.placement != 'host':
            raise ValueError(f'{job_id}: only host placement is supported')
        if host_name:
            host = registry.host(host_name)
            if not eligible(job, host):
                raise ValueError(f'{job_id} cannot run on {host_name} ({host.platform})')
            hosts = [host]
        else:
            hosts = [host for host in registry.hosts if eligible(job, host)]
            if not hosts:
                raise ValueError(f'no registered host can run {job_id}')
        chosen += [(host.name, job_id) for host in hosts]
    if len(set(chosen)) != len(chosen):
        raise ValueError('a job is selected twice for one host')
    return [Assignment(host, jobs[job_id]) for host in registry.hosts
            for name, job_id in chosen if name == host.name]
