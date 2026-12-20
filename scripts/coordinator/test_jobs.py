"""Check jobs built from the catalogs, job planning with selectors, eligibility and registry order, and the registry."""

import json
from pathlib import Path
import subprocess
import sys
import unittest

from change_gate import PYTHON_SUITES
from coordinator.hosts import parse_registry
from coordinator.jobs import (ACCEPTANCE_CATALOG, CHANGE_GATE, GATE_SETTINGS,
                              SLIDER_STRIPES, STAGES, Job,
                              acceptance_jobs, compare_job, load_jobs, plan, stage_order)
from coordinator.layout import HOST_TOOL, TOOLS, from_checkout

ROOT = Path(__file__).resolve().parents[2]
# The groups as the coordinator gets them, from the planner of the tested revision: here, this checkout.
GROUPS = json.loads(subprocess.run([sys.executable, str(ROOT / 'scripts/profiling/rust_test_inventory.py'), '--groups'],
                                  capture_output=True, text=True, check=True).stdout)
JOBS = load_jobs(lambda path: (ROOT / path).read_text(), GROUPS)


TOOL = from_checkout(TOOLS, HOST_TOOL)


def host(name, platform, **capabilities):
    return {'name': name, 'rex_address': f'ssh://user@{name}', 'platform': platform,
            'gpu': 'test GPU', 'capabilities': {'gpu': False, 'display': False, 'interactive_desktop': False,
                                                'trusted_timing': False, **capabilities},
            'command_prefix': [], 'files': {}, 'setup': [], 'teardown': [], 'trace_processor': '', 'gui_prefix': [], 'display': '',
            'startup_limit_seconds': 15}


def registry(*rows):
    return parse_registry({'schema_version': 4, 'rex_cli': 'rex', 'example_photographs': '.', 'hosts': list(rows)})


DESKTOP = {'gpu': True, 'display': True, 'interactive_desktop': True}
REGISTRY = registry(host('mac', 'macos', gpu=True), host('win', 'windows'), host('linux', 'linux', gpu=True, display=True))
DESKTOPS = registry(host('mac', 'macos', **DESKTOP), host('win', 'windows', **DESKTOP), host('linux', 'linux', **DESKTOP))


def pairs(planned):
    """(host, job) for each job run whole, hosts in registry order."""
    return [(host.name, job.id) for host in planned.hosts for job in planned.whole_jobs(host)]


def split(planned):
    return [(p.job.id, tuple(host.name for host in p.hosts)) for p in planned.split()]


class PlanTests(unittest.TestCase):
    def test_a_bare_job_runs_on_every_eligible_host(self):
        self.assertEqual(pairs(plan(REGISTRY, ['python-suites'], JOBS)),
                         [('mac', 'python-suites'), ('linux', 'python-suites')])

    def test_a_host_selector_narrows_the_job_to_that_host(self):
        self.assertEqual(pairs(plan(REGISTRY, ['rust-workspace@win'], JOBS)), [('win', 'rust-workspace')])

    def test_hosts_follow_registry_order_and_each_host_its_jobs_in_selector_order(self):
        selected = plan(REGISTRY, ['rust-workspace@win', 'python-suites@mac', 'rust-x3f@mac'], JOBS)
        self.assertEqual([host.name for host in selected.hosts], ['win', 'mac'])
        self.assertEqual([job.id for job in selected.whole_jobs(REGISTRY.host('mac'))], ['python-suites', 'rust-x3f'])

    def test_a_host_without_the_platform_or_capability_is_refused(self):
        with self.assertRaisesRegex(ValueError, 'cannot run on win'):
            plan(REGISTRY, ['python-suites@win'], JOBS)
        jobs = {**JOBS, 'display': Job('display', frozenset({'macos', 'linux'}), frozenset({'display'}),
                                       lambda host: [])}
        self.assertEqual(pairs(plan(REGISTRY, ['display'], jobs)), [('linux', 'display')])
        with self.assertRaisesRegex(ValueError, 'cannot run on mac'):
            plan(REGISTRY, ['display@mac'], jobs)

    def test_unknown_duplicate_and_unplaceable_selections_fail(self):
        for selectors, message in ((['nope'], 'unknown job'), (['rust-x3f@nowhere'], 'unknown host'),
                                   (['rust-x3f', 'rust-x3f@mac'], 'selected twice')):
            with self.subTest(selectors), self.assertRaisesRegex(ValueError, message):
                plan(REGISTRY, selectors, JOBS)
        jobs = {'gpu-only': Job('gpu-only', frozenset({'windows'}), frozenset({'gpu'}), lambda host: [])}
        with self.assertRaisesRegex(ValueError, 'no registered host'):
            plan(REGISTRY, ['gpu-only'], jobs)

    def test_a_shardable_job_on_several_hosts_is_split_across_them_and_on_one_host_runs_whole(self):
        planned = plan(REGISTRY, ['foveonic-gpu', 'rust-x3f@win'], JOBS)
        self.assertEqual(pairs(planned), [('win', 'rust-x3f')])
        self.assertEqual(split(planned), [('foveonic-gpu', ('mac', 'linux'))])
        self.assertEqual([host.name for host in planned.hosts], ['mac', 'linux', 'win'])
        alone = plan(REGISTRY, ['foveonic-gpu@linux'], JOBS)
        self.assertEqual((pairs(alone), split(alone)), ([('linux', 'foveonic-gpu')], []))
        with self.assertRaisesRegex(ValueError, 'selected twice'):
            plan(REGISTRY, ['foveonic-gpu', 'foveonic-gpu@mac'], JOBS)

    def test_the_change_gate_places_each_of_its_jobs_on_every_host_that_can_run_it(self):
        planned = plan(DESKTOPS, [CHANGE_GATE], JOBS)
        assigned = pairs(planned)
        # Every host can run the shardable gate group, so it is split between them.
        self.assertEqual(split(planned), [('foveonic-gpu', ('mac', 'win', 'linux'))])
        windows = {job for name, job in assigned if name == 'win'}
        # Every smoke job belongs to the gate, and smoke jobs are the only acceptance jobs Windows runs.
        # A smoke job that names its platforms runs only there.
        entries = json.loads((ROOT / ACCEPTANCE_CATALOG).read_text())['jobs']
        smoke = {entry['id'] for entry in entries if entry['driver'] == 'smoke' and 'platforms' not in entry}
        linux_only = {entry['id'] for entry in entries if entry.get('platforms') == ['linux']}
        self.assertEqual(linux_only, {'smoke-display-x11'})
        gate_groups = {'foveonic-gui-gpu', 'foveonic-gui-gpu-originals', 'foveonic-gui-originals', 'foveonic-slow'}
        self.assertEqual(windows, {'rust-workspace', 'rust-renderer', *gate_groups, *smoke})
        mac = {job for name, job in assigned if name == 'mac'}
        self.assertEqual(mac, {job.id for job in JOBS.values() if job.change_gate} - {'foveonic-gpu', *linux_only})
        self.assertLessEqual(linux_only, {job for name, job in assigned if name == 'linux'})
        self.assertIn('slider-matrix-change-gate', mac)
        self.assertIn('node-lint', mac)
        self.assertIn('browser-lint', mac)
        self.assertIn('web-check', mac)
        self.assertNotIn('slider-matrix', mac)
        on_win = {job for _, job in pairs(plan(DESKTOPS, [CHANGE_GATE + '@win'], JOBS))}
        self.assertEqual(on_win, windows | {'foveonic-gpu'})

    def test_lints_use_the_gate_settings_commands_and_environments(self):
        settings = json.loads((ROOT / GATE_SETTINGS).read_text())
        for name in ('node-lint', 'browser-lint'):
            with self.subTest(name=name):
                lint = settings[name.replace('-', '_')]
                [step] = JOBS[name].steps(REGISTRY.hosts[0])
                self.assertTrue((ROOT / step.environment['CLIPPY_CONF_DIR'] / 'clippy.toml').is_file())
                self.assertEqual((step.name, step.argv, step.environment),
                                 (name, tuple(lint['argv']), lint['environment']))

    def test_the_web_check_runs_the_gate_settings_script_after_the_originals_arrive(self):
        script = json.loads((ROOT / GATE_SETTINGS).read_text())['web_check']
        job = JOBS['web-check']
        [step] = job.steps(REGISTRY.hosts[0])
        self.assertEqual(step.argv[-2:], ('web-check', script))
        self.assertEqual((job.platforms, job.stages, job.evidence), (frozenset({'macos'}), ('inputs',), ('web-check/heap.json',)))

    def test_the_change_gate_on_a_host_that_can_run_none_of_it_places_nothing(self):
        planned = plan(registry(host('win', 'windows')), [CHANGE_GATE + '@win'], {'smoke': JOBS['smoke-workspace']})
        self.assertEqual((planned.placements, planned.hosts), ((), ()))

    def test_a_change_gate_job_no_host_can_run_fails_the_plan(self):
        with self.assertRaisesRegex(ValueError, 'no registered host can run smoke-workspace'):
            plan(REGISTRY, [CHANGE_GATE], JOBS)


class CatalogJobTests(unittest.TestCase):
    def test_every_catalog_job_and_inventory_group_becomes_a_job_but_the_compared_workflows(self):
        catalog = json.loads((ROOT / ACCEPTANCE_CATALOG).read_text())
        for entry in catalog['jobs']:
            self.assertEqual(entry['id'] in JOBS, entry.get('driver') != 'latency')
        for name in catalog['change_gate']['jobs']:
            self.assertTrue(JOBS[name].change_gate or JOBS[name + '-change-gate'].change_gate)
        for name, group in GROUPS.items():
            self.assertEqual((JOBS[name].change_gate, len(JOBS[name].shards)),
                             (group['change_gate'], group['shards'] if group['shards'] > 1 else 0))

    def test_platforms_and_needs_follow_the_driver_and_markers(self):
        self.assertEqual(JOBS['smoke-workspace'].platforms, frozenset({'macos', 'windows', 'linux'}))
        self.assertEqual(JOBS['scenario-initial'].platforms, frozenset({'macos', 'linux'}))
        self.assertEqual(JOBS['smoke-workspace'].needs, frozenset({'gpu', 'display', 'interactive_desktop'}))
        self.assertEqual(JOBS['foveonic-gpu-macos'].platforms, frozenset({'macos'}))
        self.assertEqual(JOBS['foveonic-gpu'].needs, frozenset({'gpu'}))
        self.assertEqual(JOBS['foveonic-exiftool'].needs, frozenset())

    def test_a_comparison_builds_the_base_then_compares_on_a_desktop_trusted_for_timing(self):
        job = compare_job('b' * 40, ['--workflow', 'latency-initial-1'])
        self.assertEqual((job.platforms, job.needs), (frozenset({'macos', 'linux'}),
                                                      frozenset({*DESKTOP, 'trusted_timing'})))
        mac = registry({**host('mac', 'macos', **DESKTOP), 'gui_prefix': ['caffeinate', '-u']}).host('mac')
        build, compare = job.steps(mac)
        # The base is built as the app-build stage builds the tested app.
        self.assertEqual(build.argv, ('.local/test-python/bin/python', TOOL, 'base-build', 'b' * 40,
                                      *STAGES['app-build'].steps(mac)[0].argv))
        self.assertEqual(compare.argv, ('caffeinate', '-u', '.local/test-python/bin/python', TOOL, 'compare', 'b' * 40,
                                        '--workflow', 'latency-initial-1'))
        self.assertEqual(stage_order([job]), ['app-build', 'inputs'])

    def test_acceptance_steps_carry_the_gate_selection_and_the_host_settings(self):
        mac = registry({**host('mac', 'macos', **DESKTOP), 'trace_processor': 'tools/tp',
                        'gui_prefix': ['caffeinate', '-u']}).host('mac')
        argv = JOBS['slider-matrix-change-gate'].steps(mac)[0].argv
        # The GUI prefix wraps the host tool, and so the app it starts.
        self.assertEqual(argv[:4], ('caffeinate', '-u', '.local/test-python/bin/python', TOOL))
        self.assertEqual(argv[4:], ('acceptance', 'slider-matrix', 'slider-matrix-change-gate', '--change-gate',
                                    '--trace-processor', 'tools/tp'))
        self.assertNotIn('--change-gate', JOBS['slider-matrix'].steps(mac)[0].argv)
        # A host's display and startup limit reach the app it starts; without a display the app chooses.
        self.assertEqual(JOBS['slider-matrix'].steps(mac)[0].environment, {'FOVEONIC_STARTUP_LIMIT_SECONDS': '15'})
        linux = registry({**host('linux', 'linux', **DESKTOP), 'display': 'HDMI-A-5',
                          'startup_limit_seconds': 30}).host('linux')
        self.assertEqual(JOBS['smoke-display'].steps(linux)[0].environment,
                         {'FOVEONIC_STARTUP_LIMIT_SECONDS': '30', 'FOVEONIC_DISPLAY': 'HDMI-A-5'})
        # Comparisons keep the default workspace, the geometry of the base build and the baselines,
        # but not the default startup limit of a slower host.
        self.assertEqual(compare_job('b' * 40, []).steps(linux)[1].environment, {'FOVEONIC_STARTUP_LIMIT_SECONDS': '30'})
        self.assertEqual(JOBS['slider-matrix-change-gate'].evidence,
                         ('acceptance/slider-matrix-change-gate/acceptance.json',))

    def test_a_revision_older_than_the_coordinator_is_refused_by_name(self):
        def older(path):
            return None if path == GATE_SETTINGS else (ROOT / path).read_text()
        with self.assertRaisesRegex(ValueError, 'predates the test coordinator'):
            load_jobs(older, GROUPS)

    def test_an_unknown_driver_fails(self):
        with self.assertRaisesRegex(ValueError, 'unknown driver'):
            acceptance_jobs({'jobs': [{'id': 'a', 'driver': 'pending'}], 'change_gate': {'jobs': {}},
                             'build_comparison': {'driver': 'latency'}})

    def test_stages_come_with_the_stages_they_require_once_each(self):
        self.assertEqual(stage_order([JOBS['smoke-workspace'], JOBS['foveonic-gpu'], JOBS['rust-workspace']]),
                         ['app-build', 'inputs', 'test-build', 'plan'])
        self.assertEqual(stage_order([JOBS['rust-x3f']]), [])

    def test_a_job_naming_a_build_runs_after_that_build_keeps_its_app(self):
        self.assertEqual(stage_order([JOBS['smoke-keys']]), ['app-build', 'key-drive-build', 'inputs'])
        steps = STAGES['key-drive-build'].steps(DESKTOPS.hosts[0])
        self.assertEqual([step.name for step in steps], ['build-key-drive', 'keep-key-drive', 'restore-app'])
        self.assertEqual(tuple(steps[1].argv[-2:]), ('keep-build', 'key-drive'))

    def test_shards_are_stripes_of_the_slider_matrix_and_the_groups(self):
        mac = REGISTRY.host('mac')
        slider = JOBS['slider-matrix']
        self.assertEqual([s.id for s in slider.shards][-1], f'slider-matrix.{SLIDER_STRIPES}-of-{SLIDER_STRIPES}')
        shard = slider.shards[1]
        self.assertEqual((shard.shard_of, shard.needs, shard.stages, shard.evidence),
                         ('slider-matrix', slider.needs, slider.stages,
                          (f'acceptance/slider-matrix.2-of-{SLIDER_STRIPES}/acceptance.json',)))
        self.assertEqual(shard.steps(mac)[0].argv[2:], ('acceptance', 'slider-matrix', shard.id,
                                                        '--slider-stripe', f'1/{SLIDER_STRIPES}'))
        group = JOBS['foveonic-gpu-originals']
        self.assertEqual([s.id for s in group.shards][-1], 'foveonic-gpu-originals.6-of-6')
        self.assertEqual(group.shards[0].steps(mac)[0].argv[2:], ('group', 'foveonic-gpu-originals', '--stripe', '0/6'))
        self.assertEqual((JOBS['slider-matrix-change-gate'].shards, JOBS['foveonic-gui-gpu'].shards), ((), ()))

    def test_python_steps_use_the_platform_test_interpreter(self):
        steps = JOBS['python-suites'].steps(REGISTRY.host('mac'))
        self.assertEqual(steps[0].argv[0], '.local/test-python/bin/python')
        # Windows cmd reads a forward slash in a command's name as a switch.
        self.assertNotIn('/', JOBS['rust-workspace'].steps(REGISTRY.host('win'))[0].argv[0])
        self.assertNotIn('/', JOBS['smoke-workspace'].steps(REGISTRY.host('win'))[0].argv[0])
        self.assertEqual(len(steps), len(PYTHON_SUITES))


class RegistryTests(unittest.TestCase):
    def test_misspelled_or_missing_settings_fail(self):
        row = host('mac', 'macos')
        for change, message in (({'platfrom': 'macos'}, 'needs exactly'), ({'platform': 'beos'}, 'platform'),
                                ({'capabilities': {'gpu': True}}, 'capabilities'),
                                ({'setup': [[]]}, 'setup'), ({'gui_prefix': ['']}, 'gui_prefix'), ({'display': 1}, 'display'),
                                ({'startup_limit_seconds': 0}, 'startup_limit_seconds'),
                                ({'startup_limit_seconds': '15'}, 'startup_limit_seconds'),
                                ({'teardown': ['x']}, 'teardown'), ({'command_prefix': 'run'}, 'command_prefix'),
                                ({'files': {'run.sh': 'no/such/file'}}, 'no file'),
                                ({'files': {'../run.sh': __file__}}, 'simple file names')):
            broken = {**row, **change}
            if 'platfrom' in change:
                del broken['platform']
            with self.subTest(change), self.assertRaisesRegex(ValueError, message):
                registry(broken)

    def test_host_files_resolve_against_the_registry_folder(self):
        row = {**host('mac', 'macos'), 'files': {'run.sh': Path(__file__).name}}
        mac = parse_registry({'schema_version': 4, 'rex_cli': 'rex', 'example_photographs': '.', 'hosts': [row]},
                             Path(__file__).parent).host('mac')
        self.assertEqual(mac.files, (('run.sh', Path(__file__).resolve()),))

    def test_host_names_are_unique(self):
        with self.assertRaisesRegex(ValueError, 'unique'):
            registry(host('a', 'macos'), host('a', 'linux'))

    def test_capabilities_keep_only_the_true_ones(self):
        self.assertEqual(REGISTRY.host('linux').capabilities, frozenset({'gpu', 'display'}))


if __name__ == '__main__':
    unittest.main()
