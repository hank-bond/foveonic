"""Check jobs built from the catalogs, job planning with selectors, eligibility and registry order, and the registry."""

import json
from pathlib import Path
import unittest

from change_gate import PYTHON_SUITES
from coordinator.hosts import parse_registry
from coordinator.jobs import (ACCEPTANCE_CATALOG, CHANGE_GATE, GROUP_STRIPES, RUST_INVENTORY, TEST_INPUTS, Job,
                              acceptance_jobs, load_jobs, plan, slider_shards, stage_order)

ROOT = Path(__file__).resolve().parents[2]
JOBS = load_jobs(lambda path: (ROOT / path).read_text())


def host(name, platform, **capabilities):
    return {'name': name, 'rex_address': f'ssh://user@{name}', 'rex_cli': 'rex', 'platform': platform,
            'gpu': 'test GPU', 'capabilities': {'gpu': False, 'display': False, 'interactive_desktop': False,
                                                'trusted_timing': False, **capabilities},
            'work_folder': 'work', 'environment': '', 'command_prefix': [], 'lock': 'work/host.lock', 'setup': [],
            'teardown': [],
            'example_photographs': 'photos', 'trace_processor': '', 'gui_prefix': []}


DESKTOP = {'gpu': True, 'display': True, 'interactive_desktop': True}
REGISTRY = parse_registry({'schema_version': 1, 'rex_cli': 'rex', 'hosts': [
    host('mac', 'macos', gpu=True), host('win', 'windows'), host('linux', 'linux', gpu=True, display=True)]})
DESKTOPS = parse_registry({'schema_version': 1, 'rex_cli': 'rex', 'hosts': [
    host('mac', 'macos', **DESKTOP), host('win', 'windows', **DESKTOP)]})


def pairs(planned):
    return [(a.host.name, a.job.id) for a in planned.assignments]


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

    def test_a_shardable_job_on_several_hosts_is_split_across_them_and_on_one_host_runs_whole(self):
        planned = plan(REGISTRY, ['core_synthetic-none', 'rust-x3f@win'], JOBS)
        self.assertEqual(pairs(planned), [('win', 'rust-x3f')])
        self.assertEqual([(job.id, hosts) for job, hosts in planned.sharded], [('core_synthetic-none', ('mac', 'linux'))])
        self.assertEqual([host.name for host in planned.hosts], ['mac', 'win', 'linux'])
        alone = plan(REGISTRY, ['core_synthetic-none@linux'], JOBS)
        self.assertEqual((pairs(alone), alone.sharded), ([('linux', 'core_synthetic-none')], ()))
        with self.assertRaisesRegex(ValueError, 'selected twice'):
            plan(REGISTRY, ['core_synthetic-none', 'core_synthetic-none@mac'], JOBS)

    def test_the_change_gate_places_each_of_its_jobs_on_every_host_that_can_run_it(self):
        planned = plan(DESKTOPS, [CHANGE_GATE], JOBS)
        assigned = pairs(planned)
        # Both hosts can run the shardable gate group, so it is split between them.
        self.assertEqual([(job.id, hosts) for job, hosts in planned.sharded], [('core_synthetic-none', ('mac', 'win'))])
        windows = {job for name, job in assigned if name == 'win'}
        self.assertEqual(windows, {'rust-workspace', 'rust-renderer', 'gui_correctness-standard',
                                   'smoke-workspace', 'smoke-multi'})
        mac = {job for name, job in assigned if name == 'mac'}
        self.assertEqual(mac, {job.id for job in JOBS.values() if job.change_gate} - {'core_synthetic-none'})
        self.assertIn('slider-matrix-change-gate', mac)
        self.assertNotIn('slider-matrix', mac)
        self.assertEqual(pairs(plan(DESKTOPS, [CHANGE_GATE + '@win'], JOBS)), [('win', job) for job in
                         [a for n, a in assigned if n == 'win'][:2] + ['core_synthetic-none'] +
                         [a for n, a in assigned if n == 'win'][2:]])

    def test_the_change_gate_on_a_host_that_can_run_none_of_it_places_nothing(self):
        bare = parse_registry({'schema_version': 1, 'rex_cli': 'rex', 'hosts': [host('win', 'windows')]})
        planned = plan(bare, [CHANGE_GATE + '@win'], {'smoke': JOBS['smoke-workspace']})
        self.assertEqual((planned.assignments, planned.sharded, planned.hosts), ((), (), ()))

    def test_a_change_gate_job_no_host_can_run_fails_the_plan(self):
        with self.assertRaisesRegex(ValueError, 'no registered host can run smoke-workspace'):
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

    def test_shards_cover_the_slider_matrix_by_fixture_and_theme_and_the_groups_by_stripe(self):
        mac = REGISTRY.host('mac')
        slider = JOBS['slider-matrix']
        self.assertEqual(slider.placement, 'shardable')
        self.assertEqual(slider.shards[0].id, 'slider-matrix.classic-high.dark')
        self.assertEqual(len(slider.shards), 2 * len(json.loads((ROOT / TEST_INPUTS).read_text())['fixtures']))
        shard = slider.shards[1]
        self.assertEqual((shard.shard_of, shard.needs, shard.stages, shard.evidence),
                         ('slider-matrix', slider.needs, slider.stages,
                          ('acceptance/slider-matrix.classic-high.light/acceptance.json',)))
        self.assertEqual(shard.steps(mac)[0].argv[2:], ('acceptance', '../run', 'slider-matrix', shard.id,
                                                        '--slider-fixture', 'classic-high', '--slider-theme', 'light'))
        group = JOBS['core_public_original-standard']
        self.assertEqual([s.id for s in group.shards][-1], f'core_public_original-standard.{GROUP_STRIPES}-of-{GROUP_STRIPES}')
        self.assertEqual(group.shards[0].steps(mac)[0].argv[2:],
                         ('group', '../run', 'core_public_original-standard', '--stripe', f'0/{GROUP_STRIPES}'))
        self.assertEqual(JOBS['slider-matrix-change-gate'].placement, 'host')
        self.assertEqual(JOBS['gui_correctness-standard'].placement, 'host')

    def test_a_slider_shard_exists_only_where_some_case_applies(self):
        fixtures = [{'name': 'c', 'family': 'classic'}, {'name': 'm', 'family': 'merrill'}]
        cases = [{'name': 'x', 'families': ['merrill'], 'themes': ['dark']}]
        self.assertEqual(slider_shards(fixtures, cases), [('m', 'dark')])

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
                                ({'gui_prefix': ['']}, 'gui_prefix'), ({'example_photographs': ''}, 'photographs'),
                                ({'teardown': ['x']}, 'teardown'), ({'command_prefix': 'run'}, 'command_prefix')):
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
