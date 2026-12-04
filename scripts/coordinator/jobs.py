"""Build coordinator jobs from the tested revision's test catalogs and plan which registered hosts run each one."""
from dataclasses import dataclass, field
import json
from typing import Callable

from change_gate import PYTHON_SUITES, TEST_STACK

ACCEPTANCE_CATALOG = 'scripts/profiling/acceptance_cases.json'
RUST_INVENTORY = 'scripts/profiling/rust_test_inventory.json'
TEST_INPUTS = 'scripts/profiling/test_inputs.json'
SLIDER_CASES = 'scripts/profiling/slider_cases.json'
SLIDER_THEMES = ('dark', 'light')
# Jobs whose result does not depend on the host's platform. Selected for several hosts, they
# split into shards that any of those hosts may run: the slider matrix by fixture and theme,
# and these test groups by stripes of their tests.
SHARDED_ACCEPTANCE = frozenset({'slider-matrix'})
SHARDED_GROUPS = frozenset({'core_public_original-standard', 'core_synthetic-none'})
# More stripes than hosts, so a host that finishes early takes more of the group.
GROUP_STRIPES = 6
ALL_PLATFORMS = frozenset({'macos', 'windows', 'linux'})
UNIX = frozenset({'macos', 'linux'})
# Scenario, slider and latency runners still need Unix process groups, so Windows runs only smoke jobs.
DRIVER_PLATFORMS = {'smoke': ALL_PLATFORMS, 'scenario': UNIX, 'behavioral': UNIX, 'latency': UNIX}
NATIVE_NEEDS = frozenset({'gpu', 'display', 'interactive_desktop'})
# Every GPU resource in the Rust inventory needs a working adapter.
RESOURCE_NEEDS = {'gpu': frozenset({'gpu'}), 'gpu_sdk': frozenset({'gpu'}), 'gpu_exiftool': frozenset({'gpu'}),
                  'exiftool': frozenset()}
# The selector that names every job marked for the change gate.
CHANGE_GATE = 'change-gate'
# Relative to the checkout: the copied host tool, and the folder that holds one run's shared inputs and evidence.
HOST_TOOL = '../coordinator-host.py'
HOST_RUN = '../run'


@dataclass(frozen=True)
class Step:
    """One command run in the host's checkout, with extra environment variables."""
    name: str
    argv: tuple
    environment: dict = field(default_factory=dict)


@dataclass(frozen=True)
class Stage:
    """Steps whose outputs several jobs on one host share, run once per host before those jobs."""
    requires: tuple
    steps: Callable  # Host -> list of Step


@dataclass(frozen=True)
class Job:
    id: str
    platforms: frozenset
    # Host capabilities the job requires, from the registry's capability names.
    needs: frozenset
    steps: Callable  # Host -> list of Step
    stages: tuple = ()
    # Files under the host run folder copied back after the job.
    evidence: tuple = ()
    change_gate: bool = False
    # Jobs that together cover this one when it is split across hosts, and for a shard, the job it belongs to.
    shards: tuple = ()
    shard_of: str = None
    # The catalog's reason the job needs its own app launch, where the tested revision declares one.
    # Reusing a launched app between jobs comes later.
    clean_start: str = None

    @property
    def placement(self):
        """'shardable' when the job may be split across hosts, otherwise 'host': whole on each selected host."""
        return 'shardable' if self.shards else 'host'


def test_python(platform):
    """The shared test interpreter that scripts/setup_tests.py prepares in the checkout."""
    return '.local/test-python/' + ('Scripts/python.exe' if platform == 'windows' else 'bin/python')


def host_tool(host, *arguments):
    return (test_python(host.platform), HOST_TOOL, *arguments)


def _cargo(command, *arguments):
    return ('cargo', command, '--locked', '--release', *arguments)


def _stack():
    return {'RUST_MIN_STACK': TEST_STACK}


STAGES = {
    'test-build': Stage((), lambda host: [Step('test-build', host_tool(host, 'test-build', HOST_RUN))]),
    'inputs': Stage((), lambda host: [Step('inputs', host_tool(host, 'inputs', HOST_RUN, host.example_photographs))]),
    'plan': Stage(('test-build', 'inputs'), lambda host: [Step('plan', host_tool(host, 'plan', HOST_RUN))]),
    # Two builds: one combined call with --example failed on Windows.
    'app-build': Stage((), lambda host: [
        Step('build-app', _cargo('build', '--workspace', '--bin', 'foveonic-gui')),
        Step('build-renderer', _cargo('build', '--workspace', '--example', 'profile_pipeline'))]),
}


def stage_order(jobs):
    """Every stage the jobs need, with the stages each one requires before it."""
    ordered = []
    def add(name):
        for required in STAGES[name].requires:
            add(required)
        if name not in ordered:
            ordered.append(name)
    for job in jobs:
        for name in job.stages:
            add(name)
    return ordered


def fixed_jobs():
    """Jobs the coordinator defines itself, with the suites and stack of its own checkout's change gate."""
    return [
        # The profiling and scripts suites fail on Windows (see the Windows release plan).
        Job('python-suites', UNIX, frozenset(), lambda host: [
            Step('python-' + suite.replace('/', '-'),
                 (test_python(host.platform), '-m', 'unittest', 'discover', '-s', suite, '-p', 'test_*.py'))
            for suite in PYTHON_SUITES], change_gate=True),
        Job('rust-x3f', ALL_PLATFORMS, frozenset(), lambda host: [
            Step('x3f-tests', _cargo('test', '-p', 'foveonic', '--lib', 'x3f::', '--', '--test-threads=1'), _stack())]),
        Job('rust-workspace', ALL_PLATFORMS, frozenset(), lambda host: [
            Step('workspace-tests', _cargo('test', '--workspace', '--', '--test-threads=1'), _stack())],
            stages=('test-build',), change_gate=True),
        # Selecting the example across the workspace keeps the workspace's dependency features,
        # so its tests reuse the app build.
        Job('rust-renderer', ALL_PLATFORMS, frozenset(), lambda host: [
            Step('renderer-tests', _cargo('test', '--workspace', '--example', 'profile_pipeline', '--',
                                          '--test-threads=1'), _stack())],
            stages=('app-build',), change_gate=True),
    ]


def group_jobs(inventory):
    """One job per ignored-test group of the Rust inventory, run from the host's test plan.
    A sharded group's shards each run one stripe of its tests.
    """
    def group_job(group, job_id, *stripe, **fields):
        def steps(host):
            return [Step(job_id, host_tool(host, 'group', HOST_RUN, group['id'], *stripe), _stack())]
        return Job(job_id, frozenset(group.get('platforms', ALL_PLATFORMS)), RESOURCE_NEEDS[group['resource']], steps,
                   stages=('plan',), **fields)
    jobs = []
    for group in inventory['groups']:
        name = group['id']
        shards = tuple(group_job(group, f'{name}.{index + 1}-of-{GROUP_STRIPES}', '--stripe',
                                 f'{index}/{GROUP_STRIPES}', shard_of=name)
                       for index in range(GROUP_STRIPES)) if name in SHARDED_GROUPS else ()
        jobs.append(group_job(group, name, change_gate=group.get('change_gate', False), shards=shards))
    return jobs


def slider_shards(fixtures, cases):
    """(fixture, theme) pairs that select at least one slider run, in catalog order."""
    return [(fixture['name'], theme) for fixture in fixtures for theme in SLIDER_THEMES
            if any(fixture['family'] in case.get('families', [fixture['family']])
                   and theme in case.get('themes', SLIDER_THEMES) for case in cases)]


def acceptance_jobs(catalog, slider=()):
    """One job per acceptance catalog job. A job the change gate narrows, such as the slider
    matrix, also gets a `-change-gate` job with the gate's selection. The slider matrix has one
    shard per (fixture, theme) pair of `slider`.
    """
    gate = catalog['change_gate']['jobs']
    jobs = []

    def acceptance_job(entry, job_id, *selection, **fields):
        def steps(host):
            options = [*selection, *(['--trace-processor', host.trace_processor] if host.trace_processor else [])]
            prefix = [f'--prefix={argument}' for argument in host.gui_prefix]
            return [Step(job_id, host_tool(host, 'acceptance', HOST_RUN, entry['id'], job_id, *options, *prefix))]
        needs = NATIVE_NEEDS | ({'trusted_timing'} if entry['driver'] == 'latency' else frozenset())
        return Job(job_id, DRIVER_PLATFORMS[entry['driver']], needs, steps, stages=('app-build', 'inputs'),
                   evidence=(f'acceptance/{job_id}/acceptance.json',), **fields)

    for entry in catalog['jobs']:
        if entry['driver'] not in DRIVER_PLATFORMS:
            raise ValueError(f"acceptance job {entry['id']}: unknown driver {entry['driver']}")
        shards = tuple(acceptance_job(entry, f"{entry['id']}.{fixture}.{theme}", '--slider-fixture', fixture,
                                      '--slider-theme', theme, shard_of=entry['id'])
                       for fixture, theme in slider) if entry['id'] in SHARDED_ACCEPTANCE else ()
        # When the gate narrows a job, only the narrowed variant belongs to the gate.
        jobs.append(acceptance_job(entry, entry['id'], change_gate=entry['id'] in gate and not gate[entry['id']],
                                   clean_start=entry.get('clean_start'), shards=shards))
        if gate.get(entry['id']):
            jobs.append(acceptance_job(entry, entry['id'] + '-change-gate', '--change-gate', change_gate=True,
                                       clean_start=entry.get('clean_start')))
    return jobs


def load_jobs(read):
    """Every job of a revision, by ID. `read(path)` returns a repository file's text at that revision."""
    jobs = {}
    slider = slider_shards(json.loads(read(TEST_INPUTS))['fixtures'], json.loads(read(SLIDER_CASES)))
    for job in [*fixed_jobs(), *group_jobs(json.loads(read(RUST_INVENTORY))),
                *acceptance_jobs(json.loads(read(ACCEPTANCE_CATALOG)), slider)]:
        if job.id == CHANGE_GATE:
            raise ValueError(f'{CHANGE_GATE} is reserved for the change-gate selector')
        if job.id in jobs:
            raise ValueError(f'two jobs are named {job.id}')
        jobs[job.id] = job
    return jobs


@dataclass(frozen=True)
class Assignment:
    host: object
    job: Job


@dataclass(frozen=True)
class Plan:
    # Jobs run whole on a host, in registry order.
    assignments: tuple
    # (job, host names) for shardable jobs split across those hosts.
    sharded: tuple
    # Every host with work, in registry order.
    hosts: tuple


def eligible(job, host):
    return host.platform in job.platforms and job.needs <= host.capabilities


def plan(registry, selectors, jobs):
    """Assign each selected job to hosts.

    A selector is `JOB` (every eligible host) or `JOB@HOST` (that host only). `change-gate`
    selects every change-gate job; with `@HOST` it keeps those the host can run. A shardable
    job placed on several hosts is split across them; on one host it runs whole.
    """
    chosen = []
    for selector in selectors:
        name, _, host_name = selector.partition('@')
        hosts = [registry.host(host_name)] if host_name else list(registry.hosts)
        if name == CHANGE_GATE:
            selected = [job for job in jobs.values() if job.change_gate]
        elif name in jobs:
            selected = [jobs[name]]
        else:
            raise ValueError(f'unknown job: {name}')
        for job in selected:
            placed = [host for host in hosts if eligible(job, host)]
            # The gate on one host keeps the jobs that host can run; anything else must be placeable.
            if not placed and not (name == CHANGE_GATE and host_name):
                raise ValueError(f'{job.id} cannot run on {host_name} ({hosts[0].platform})' if host_name
                                 else f'no registered host can run {job.id}')
            chosen += [(host.name, job.id) for host in placed]
    if len(set(chosen)) != len(chosen):
        raise ValueError('a job is selected twice for one host')
    placements = {}
    for host_name, job_id in chosen:
        placements.setdefault(job_id, []).append(host_name)
    split = {job_id: names for job_id, names in placements.items()
             if jobs[job_id].placement == 'shardable' and len(names) > 1}
    used = {host_name for host_name, _ in chosen}
    return Plan(assignments=tuple(Assignment(host, jobs[job_id]) for host in registry.hosts
                                  for host_name, job_id in chosen if host_name == host.name and job_id not in split),
                sharded=tuple((jobs[job_id], tuple(host.name for host in registry.hosts if host.name in names))
                              for job_id, names in split.items()),
                hosts=tuple(host for host in registry.hosts if host.name in used))
