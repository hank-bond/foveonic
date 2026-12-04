"""Check jobs built from the catalogs, job planning with selectors, eligibility and registry order, and the registry."""

import json
from pathlib import Path
import unittest

from change_gate import PYTHON_SUITES
from coordinator.hosts import parse_registry
from coordinator.jobs import (ACCEPTANCE_CATALOG, CHANGE_GATE, RUST_INVENTORY, Job, acceptance_jobs, load_jobs, plan,
                              stage_order)

ROOT = Path(__file__).resolve().parents[2]
JOBS = load_jobs(lambda path: (ROOT / path).read_text())


def host(name, platform, **capabilities):
    return {'name': name, 'rex_address': f'ssh://user@{name}', 'rex_cli': 'rex', 'platform': platform,
            'gpu': 'test GPU', 'capabilities': {'gpu': False, 'display': False, 'interactive_desktop': False,
                                                'trusted_timing': False, **capabilities},
            'work_folder': 'work', 'environment': '', 'lock': 'work/host.lock', 'setup': [],
            'example_photographs': 'photos', 'trace_processor': '', 'gui_prefix': []}


DESKTOP = {'gpu': True, 'display': True, 'interactive_desktop': True}
REGISTRY = parse_registry({'schema_version': 1, 'rex_cli': 'rex', 'hosts': [
    host('mac', 'macos', gpu=True), host('win', 'windows'), host('linux', 'linux', gpu=True, display=True)]})
DESKTOPS = parse_registry({'schema_version': 1, 'rex_cli': 'rex', 'hosts': [
    host('mac', 'macos', **DESKTOP), host('win', 'windows', **DESKTOP)]})


def pairs(assignments):
    return [(a.host.name, a.job.id) for a in assignments]


class PlanTests(unittest.TestCase):
    def test_a_bare_job_runs_on_every_eligible_host(self):
        self.assertEqual(pairs(plan(REGISTRY, ['python-suites'], JOBS)),
                         [('mac', 'python-suites'), ('linux', 'python-suites')])

    def test_a_host_selector_narrows_the_job_to_that_host(self):
        self.assertEqual(pairs(plan(REGISTRY, ['rust-workspace@win'], JOBS)), [('win', 'rust-workspace')])

    def test_assignments_follow_registry_order_not_selector_order(self):
        selected = plan(REGISTRY, ['rust-workspace@win', 'python-suites@mac', 'rust-x3f@mac'], JOBS)
        self.assertEqual(pairs(selected), [('mac', 'python-suites'), ('mac', 'rust-x3f'), ('win', 'rust-workspace')])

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

    def test_only_whole_host_placement_is_planned(self):
        jobs = {'shards': Job('shards', frozenset({'macos'}), frozenset(), lambda host: [], placement='shardable')}
        with self.assertRaisesRegex(ValueError, 'only host placement'):
            plan(REGISTRY, ['shards'], jobs)

    def test_the_change_gate_places_each_of_its_jobs_on_every_host_that_can_run_it(self):
        assigned = pairs(plan(DESKTOPS, [CHANGE_GATE], JOBS))
        windows = {job for name, job in assigned if name == 'win'}
        self.assertEqual(windows, {'rust-workspace', 'rust-renderer', 'core_synthetic-none',
                                   'gui_correctness-standard', 'smoke-workspace', 'smoke-multi'})
        mac = {job for name, job in assigned if name == 'mac'}
        self.assertEqual(mac, {job.id for job in JOBS.values() if job.change_gate})
        self.assertIn('slider-matrix-change-gate', mac)
        self.assertNotIn('slider-matrix', mac)
        self.assertEqual(pairs(plan(DESKTOPS, [CHANGE_GATE + '@win'], JOBS)), [('win', job) for job in
                         [a for n, a in assigned if n == 'win']])

    def test_a_change_gate_job_no_host_can_run_fails_the_plan(self):
        with self.assertRaisesRegex(ValueError, 'no registered host can run change-gate job smoke-workspace'):
            plan(REGISTRY, [CHANGE_GATE], JOBS)


class CatalogJobTests(unittest.TestCase):
    def test_every_catalog_job_and_inventory_group_becomes_a_job(self):
        catalog = json.loads((ROOT / ACCEPTANCE_CATALOG).read_text())
        inventory = json.loads((ROOT / RUST_INVENTORY).read_text())
        for entry in [*catalog['jobs'], *inventory['groups']]:
            self.assertIn(entry['id'], JOBS)
        for name in catalog['change_gate']['jobs']:
            self.assertTrue(JOBS[name].change_gate or JOBS[name + '-change-gate'].change_gate)
        for group in inventory['groups']:
            self.assertEqual(JOBS[group['id']].change_gate, group.get('change_gate', False))

    def test_platforms_and_needs_follow_the_driver_and_resource(self):
        self.assertEqual(JOBS['smoke-workspace'].platforms, frozenset({'macos', 'windows', 'linux'}))
        self.assertEqual(JOBS['scenario-initial'].platforms, frozenset({'macos', 'linux'}))
        self.assertIn('trusted_timing', JOBS['latency-initial-1'].needs)
        self.assertEqual(JOBS['smoke-workspace'].needs, frozenset({'gpu', 'display', 'interactive_desktop'}))
        self.assertEqual(JOBS['core_synthetic-none-macos'].platforms, frozenset({'macos'}))
        self.assertEqual(JOBS['core_synthetic-none'].needs, frozenset({'gpu'}))
        self.assertEqual(JOBS['encoding_options'].needs, frozenset())

    def test_acceptance_steps_carry_the_gate_selection_and_the_host_settings(self):
        mac = parse_registry({'schema_version': 1, 'rex_cli': 'rex', 'hosts': [
            {**host('mac', 'macos', **DESKTOP), 'trace_processor': 'tools/tp', 'gui_prefix': ['caffeinate', '-u']}]}
        ).host('mac')
        argv = JOBS['slider-matrix-change-gate'].steps(mac)[0].argv
        self.assertEqual(argv[2:7], ('acceptance', '../run', 'slider-matrix', 'slider-matrix-change-gate',
                                     '--change-gate'))
        self.assertEqual(argv[7:], ('--trace-processor', 'tools/tp', '--prefix=caffeinate', '--prefix=-u'))
        self.assertNotIn('--change-gate', JOBS['slider-matrix'].steps(mac)[0].argv)
        self.assertEqual(JOBS['slider-matrix-change-gate'].evidence,
                         ('acceptance/slider-matrix-change-gate/acceptance.json',))

    def test_clean_start_comes_from_the_catalog_when_declared(self):
        catalog = {'jobs': [{'id': 'a', 'driver': 'smoke', 'clean_start': 'times a new launch'},
                            {'id': 'b', 'driver': 'smoke'}], 'change_gate': {'jobs': {}}}
        self.assertEqual([job.clean_start for job in acceptance_jobs(catalog)], ['times a new launch', None])

    def test_an_unknown_driver_fails(self):
        with self.assertRaisesRegex(ValueError, 'unknown driver'):
            acceptance_jobs({'jobs': [{'id': 'a', 'driver': 'pending'}], 'change_gate': {'jobs': {}}})

    def test_stages_come_with_the_stages_they_require_once_each(self):
        self.assertEqual(stage_order([JOBS['smoke-workspace'], JOBS['core_synthetic-none'], JOBS['rust-workspace']]),
                         ['app-build', 'inputs', 'test-build', 'plan'])
        self.assertEqual(stage_order([JOBS['rust-x3f']]), [])

    def test_python_steps_use_the_platform_test_interpreter(self):
        steps = JOBS['python-suites'].steps(REGISTRY.host('mac'))
        self.assertEqual(steps[0].argv[0], '.local/test-python/bin/python')
        self.assertEqual(len(steps), len(PYTHON_SUITES))


class RegistryTests(unittest.TestCase):
    def test_misspelled_or_missing_settings_fail(self):
        row = host('mac', 'macos')
        for change, message in (({'platfrom': 'macos'}, 'needs exactly'), ({'platform': 'beos'}, 'platform'),
                                ({'capabilities': {'gpu': True}}, 'capabilities'),
                                ({'setup': [[]]}, 'setup'), ({'work_folder': ' '}, 'work_folder'),
                                ({'gui_prefix': ['']}, 'gui_prefix'), ({'example_photographs': ''}, 'photographs')):
            broken = {**row, **change}
            if 'platfrom' in change:
                del broken['platform']
            with self.subTest(change), self.assertRaisesRegex(ValueError, message):
                parse_registry({'schema_version': 1, 'rex_cli': 'rex', 'hosts': [broken]})

    def test_host_names_are_unique(self):
        with self.assertRaisesRegex(ValueError, 'unique'):
            parse_registry({'schema_version': 1, 'rex_cli': 'rex', 'hosts': [host('a', 'macos'), host('a', 'linux')]})

    def test_capabilities_keep_only_the_true_ones(self):
        self.assertEqual(REGISTRY.host('linux').capabilities, frozenset({'gpu', 'display'}))


if __name__ == '__main__':
    unittest.main()
