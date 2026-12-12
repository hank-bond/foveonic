"""Build coordinator jobs from the tested revision's test catalogs and plan which registered hosts run each one."""
from dataclasses import dataclass, field
import json
from pathlib import Path
import sys
from typing import Callable

from coordinator.layout import COMPARISON, HOST_TOOL, TOOLS, WEB_CHECK, from_checkout

# The test planner derives the ignored-test groups from the markers in the tested revision's sources.
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'profiling'))
from rust_test_inventory import declared_tests, groups as test_groups  # noqa: E402

ACCEPTANCE_CATALOG = 'scripts/profiling/acceptance_cases.json'
RUST_INVENTORY = 'scripts/profiling/rust_test_inventory.json'
# The change gate's Python suites and test stack. A revision without it predates the coordinator.
GATE_SETTINGS = 'scripts/change_gate.json'
# Jobs whose result does not depend on the host's platform. Selected for several hosts, they
# split into stripes that any of those hosts may run: the slider matrix by (fixture, theme)
# pairs of its selection, as behavioral.py stripes it, and the test groups the inventory gives
# shards by their tests, as the test planner stripes them. More stripes than hosts, so a host that
# finishes early takes more.
SHARDED_ACCEPTANCE = frozenset({'slider-matrix'})
SLIDER_STRIPES = 10
ALL_PLATFORMS = frozenset({'macos', 'windows', 'linux'})
UNIX = frozenset({'macos', 'linux'})
# Scenario and slider runners still need Unix process groups, so Windows runs only smoke jobs.
DRIVER_PLATFORMS = {'smoke': ALL_PLATFORMS, 'scenario': UNIX, 'behavioral': UNIX}
NATIVE_NEEDS = frozenset({'gpu', 'display', 'interactive_desktop'})
# A comparison times the app, so its host must be trusted for timing.
COMPARE = 'compare'
COMPARE_NEEDS = NATIVE_NEEDS | {'trusted_timing'}
# The job and step of one command run by hand on a host.
EXEC, EXEC_STEP = 'exec', 'command'
# The selector that names every job marked for the change gate.
CHANGE_GATE = 'change-gate'


@dataclass(frozen=True)
class Step:
    """One command run in the host's checkout, with extra environment variables."""
    name: str
    argv: tuple
    environment: dict = field(default_factory=dict)
    # Seconds without progress after which the step is stopped, or None for the runner's STALL_SECONDS.
    stall_seconds: int | None = None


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
    # The evidence file whose `jobs_passed` must be true for the job to pass. A host's GUI prefix,
    # such as kde-inhibit, can exit 0 whatever its command returned, so the exit status alone
    # cannot pass a GUI job.
    verdict: str = None
    change_gate: bool = False
    # Jobs that together cover this one when it is split across hosts, and for a shard, the job it belongs to.
    shards: tuple = ()
    shard_of: str = None


def bootstrap_python(platform):
    """The host's own Python, which runs the host tool until the checkout's test interpreter exists."""
    return 'python' if platform == 'windows' else 'python3'


def test_python(platform):
    """The shared test interpreter that scripts/setup_tests.py prepares in the checkout. Windows `cmd`
    reads a forward slash in a command's name as a switch, so the Windows path uses backslashes.
    """
    return '.local\\test-python\\Scripts\\python.exe' if platform == 'windows' else '.local/test-python/bin/python'


def host_tool(host, *arguments, python=test_python):
    return (python(host.platform), from_checkout(TOOLS, HOST_TOOL), *arguments)


def _cargo(command, *arguments):
    return ('cargo', command, '--locked', '--release', *arguments)


# The app's build, by the app-build stage and for the base of a comparison, so both are built alike.
APP_BUILD = _cargo('build', '--workspace', '--bin', 'foveonic-gui')

STAGES = {
    'test-build': Stage((), lambda host: [Step('test-build', host_tool(host, 'test-build'))]),
    'inputs': Stage((), lambda host: [Step('inputs', host_tool(host, 'inputs'))]),
    'plan': Stage(('test-build', 'inputs'), lambda host: [Step('plan', host_tool(host, 'plan'))]),
    # Two builds: one combined call with --example failed on Windows.
    'app-build': Stage((), lambda host: [
        Step('build-app', APP_BUILD),
        Step('build-renderer', _cargo('build', '--workspace', '--example', 'profile_pipeline'))]),
    # The key drive needs the app built with its feature. That build is kept under its own name and
    # the ordinary build restored, so the other jobs test the app as published.
    'key-drive-build': Stage(('app-build',), lambda host: [
        Step('build-key-drive', (*APP_BUILD, '--features', 'foveonic-gui/key-drive')),
        Step('keep-key-drive', host_tool(host, 'keep-build', 'key-drive')),
        Step('restore-app', APP_BUILD)]),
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


def fixed_jobs(settings):
    """Jobs the coordinator defines itself, with the tested revision's change-gate suites and stack."""
    stack = {'RUST_MIN_STACK': settings['test_stack']}
    jobs = [
        # The profiling and scripts suites fail on Windows (see the Windows release plan).
        Job('python-suites', UNIX, frozenset(), lambda host: [
            Step('python-' + suite.replace('/', '-'),
                 (test_python(host.platform), '-m', 'unittest', 'discover', '-s', suite, '-p', 'test_*.py'))
            for suite in settings['python_suites']], change_gate=True),
        Job('rust-x3f', ALL_PLATFORMS, frozenset(), lambda host: [
            Step('x3f-tests', _cargo('test', '-p', 'foveonic', '--lib', 'x3f::', '--', '--test-threads=1'), stack)]),
        Job('rust-workspace', ALL_PLATFORMS, frozenset(), lambda host: [
            Step('workspace-tests', _cargo('test', '--workspace', '--', '--test-threads=1'), stack)],
            stages=('test-build',), change_gate=True),
        # Selecting the example across the workspace keeps the workspace's dependency features,
        # so its tests reuse the app build.
        Job('rust-renderer', ALL_PLATFORMS, frozenset(), lambda host: [
            Step('renderer-tests', _cargo('test', '--workspace', '--example', 'profile_pipeline', '--',
                                          '--test-threads=1'), stack)],
            stages=('app-build',), change_gate=True),
    ]
    # Revisions before the browser build have no browser lint. Only the macOS install script
    # adds the browser target.
    if lint := settings.get('browser_lint'):
        jobs.append(Job('browser-lint', frozenset({'macos'}), frozenset(), lambda host: [
            Step('browser-lint', tuple(lint['argv']), lint['environment'])], change_gate=True))
    # The browser check runs headless Chrome for Testing, which Playwright installs on the macOS
    # host. Its heap readings are written last, so their return shows the whole check finished.
    # The inputs stage stands in for shipping the example originals it opens, which only that
    # stage does; the macOS gate runs it for the acceptance jobs anyway. Only heap.json comes
    # back; the frame measurements stay on the host.
    if script := settings.get('web_check'):
        jobs.append(Job('web-check', frozenset({'macos'}), frozenset({'gpu'}), lambda host: [
            Step('web-check', host_tool(host, 'web-check', script))],
            stages=('inputs',), evidence=(f'{WEB_CHECK}/heap.json',), change_gate=True))
    return jobs


def group_jobs(groups, settings):
    """One job per ignored-test group, run from the host's test plan, on the platforms its markers
    name. A group marked `gpu` needs a working adapter. A group with shards splits into that many
    jobs, each running one stripe of its tests.
    """
    stack = {'RUST_MIN_STACK': settings['test_stack']}

    def group_job(name, group, job_id, *stripe, **fields):
        def steps(host):
            return [Step(job_id, host_tool(host, 'group', name, *stripe), stack)]
        return Job(job_id, group['platforms'], frozenset(group['markers']) & {'gpu'}, steps,
                   stages=('plan',), **fields)
    jobs = []
    for name, group in groups.items():
        count = group['shards']
        shards = tuple(group_job(name, group, f'{name}.{index + 1}-of-{count}', '--stripe', f'{index}/{count}',
                                 shard_of=name) for index in range(count)) if count > 1 else ()
        jobs.append(group_job(name, group, name, change_gate=group['change_gate'], shards=shards))
    return jobs


def acceptance_jobs(catalog):
    """One job per acceptance catalog job. A job the change gate narrows, such as the slider
    matrix, also gets a `-change-gate` job with the gate's selection. The slider matrix has
    SLIDER_STRIPES shards, each one stripe of its declared selection.
    """
    gate = catalog['change_gate']['jobs']
    # Jobs that compare two builds are the comparison's workflows rather than jobs.
    compared = catalog['build_comparison']['driver']
    jobs = []

    def acceptance_job(entry, job_id, *selection, **fields):
        def steps(host):
            options = [*selection, *(['--trace-processor', host.trace_processor] if host.trace_processor else [])]
            return [Step(job_id, (*host.gui_prefix, *host_tool(host, 'acceptance', entry['id'], job_id, *options)),
                         gui_environment(host))]
        report = f'acceptance/{job_id}/acceptance.json'
        platforms = DRIVER_PLATFORMS[entry['driver']] & frozenset(entry.get('platforms', ALL_PLATFORMS))
        build = f"{entry['binary']}-build" if 'binary' in entry else 'app-build'
        return Job(job_id, platforms, NATIVE_NEEDS, steps, stages=(build, 'inputs'),
                   evidence=(report,), verdict=report, **fields)

    for entry in catalog['jobs']:
        if entry['driver'] == compared:
            continue
        if entry['driver'] not in DRIVER_PLATFORMS:
            raise ValueError(f"acceptance job {entry['id']}: unknown driver {entry['driver']}")
        shards = tuple(acceptance_job(entry, f"{entry['id']}.{index + 1}-of-{SLIDER_STRIPES}", '--slider-stripe',
                                      f'{index}/{SLIDER_STRIPES}', shard_of=entry['id'])
                       for index in range(SLIDER_STRIPES)) if entry['id'] in SHARDED_ACCEPTANCE else ()
        # When the gate narrows a job, only the narrowed variant belongs to the gate.
        jobs.append(acceptance_job(entry, entry['id'], change_gate=entry['id'] in gate and not gate[entry['id']],
                                   shards=shards))
        if gate.get(entry['id']):
            jobs.append(acceptance_job(entry, entry['id'] + '-change-gate', '--change-gate', change_gate=True))
    return jobs


def startup_environment(host):
    """Native GUI launches fail when not ready within the host's startup limit, which the app reads
    from FOVEONIC_STARTUP_LIMIT_SECONDS; the acceptance and comparison runners pass it through."""
    return {'FOVEONIC_STARTUP_LIMIT_SECONDS': str(host.startup_limit_seconds)}


def gui_environment(host):
    """Acceptance commands open their windows on the host's display, which the app reads from
    FOVEONIC_DISPLAY, and keep the host's startup limit."""
    return {**startup_environment(host), **({'FOVEONIC_DISPLAY': host.display} if host.display else {})}


def compare_job(base, options):
    """The comparison of the tested revision's app with the base commit's on one host: build the base
    unless the host has it, then run perf_compare.py with `options`, its workflow and trial selection.
    It runs where the scenario driver does.
    """
    def steps(host):
        return [Step('base-build', host_tool(host, 'base-build', base, *APP_BUILD)),
                Step(COMPARE, (*host.gui_prefix, *host_tool(host, COMPARE, base, *options)),
                     startup_environment(host))]
    return Job(COMPARE, DRIVER_PLATFORMS['scenario'], COMPARE_NEEDS, steps, stages=('app-build', 'inputs'),
               evidence=(f'{COMPARISON}/comparison.json', f'{COMPARISON}/summary.txt'))


def command_job(argv, stall_seconds=None):
    """One command, run in the host's checkout through its command prefix, on any host. It needs no
    stage, so nothing is built that the command does not build itself.
    """
    return Job(EXEC, ALL_PLATFORMS, frozenset(),
               lambda host: [Step(EXEC_STEP, tuple(argv), stall_seconds=stall_seconds)])


def load_jobs(read, read_sources):
    """Every job of a revision, by ID. `read(path)` returns a repository file's text at that revision,
    or None when the revision has no such file, and `read_sources(paths)` the text of each Rust file
    under the paths, by path.
    """
    settings = read(GATE_SETTINGS)
    if settings is None:
        raise ValueError(f'the revision predates the test coordinator: it has no {GATE_SETTINGS}. '
                         'Test a revision from the coordinator\'s merge on.')
    settings = json.loads(settings)
    jobs = {}
    inventory = json.loads(read(RUST_INVENTORY))
    groups = test_groups(inventory, declared_tests(inventory, read_sources))
    for job in [*fixed_jobs(settings), *group_jobs(groups, settings),
                *acceptance_jobs(json.loads(read(ACCEPTANCE_CATALOG)))]:
        if job.id == CHANGE_GATE:
            raise ValueError(f'{CHANGE_GATE} is reserved for the change-gate selector')
        if job.id in jobs:
            raise ValueError(f'two jobs are named {job.id}')
        jobs[job.id] = job
    return jobs


@dataclass(frozen=True)
class Placement:
    """A job and the hosts that run it, in registry order: whole on each, or `split` into its shards across them."""
    job: Job
    hosts: tuple
    split: bool


@dataclass(frozen=True)
class Plan:
    placements: tuple

    @property
    def hosts(self):
        """Every host with work."""
        return tuple(dict.fromkeys(host for placement in self.placements for host in placement.hosts))

    def whole_jobs(self, host):
        """The jobs host runs whole, in plan order."""
        return [p.job for p in self.placements if not p.split and host in p.hosts]

    def split(self):
        return [p for p in self.placements if p.split]


def eligible(job, host):
    return host.platform in job.platforms and job.needs <= host.capabilities


def plan(registry, selectors, jobs):
    """Place each selected job on hosts.

    A selector is `JOB` (every eligible host) or `JOB@HOST` (that host only). `change-gate`
    selects every change-gate job; with `@HOST` it keeps those the host can run. A shardable
    job placed on several hosts is split across them; on one host it runs whole.
    """
    chosen = {}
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
            already = chosen.setdefault(job, [])
            if set(already) & set(placed):
                raise ValueError(f'{job.id} is selected twice for one host')
            already += placed
    placements = []
    for job, placed in chosen.items():
        hosts = tuple(host for host in registry.hosts if host in placed)
        if hosts:
            placements.append(Placement(job, hosts, split=bool(job.shards) and len(hosts) > 1))
    return Plan(tuple(placements))
