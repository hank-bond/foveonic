"""Check job planning: selectors, platform and capability eligibility, and registry order."""

import unittest

from change_gate import PYTHON_SUITES
from coordinator.hosts import parse_registry
from coordinator.jobs import JOBS, Job, plan


def host(name, platform, **capabilities):
    return {'name': name, 'rex_address': f'ssh://user@{name}', 'rex_cli': 'rex', 'platform': platform,
            'gpu': 'test GPU', 'capabilities': {'gpu': False, 'display': False, 'interactive_desktop': False,
                                                'trusted_timing': False, **capabilities},
            'work_folder': 'work', 'environment': '', 'lock': 'work/host.lock', 'setup': []}


REGISTRY = parse_registry({'schema_version': 1, 'rex_cli': 'rex', 'hosts': [
    host('mac', 'macos', gpu=True), host('win', 'windows'), host('linux', 'linux', gpu=True, display=True)]})


def pairs(assignments):
    return [(a.host.name, a.job.id) for a in assignments]


class PlanTests(unittest.TestCase):
    def test_a_bare_job_runs_on_every_eligible_host(self):
        self.assertEqual(pairs(plan(REGISTRY, ['python-suites'])), [('mac', 'python-suites'), ('linux', 'python-suites')])

    def test_a_host_selector_narrows_the_job_to_that_host(self):
        self.assertEqual(pairs(plan(REGISTRY, ['rust-workspace@win'])), [('win', 'rust-workspace')])

    def test_assignments_follow_registry_order_not_selector_order(self):
        selected = plan(REGISTRY, ['rust-workspace@win', 'python-suites@mac', 'rust-x3f@mac'])
        self.assertEqual(pairs(selected), [('mac', 'python-suites'), ('mac', 'rust-x3f'), ('win', 'rust-workspace')])

    def test_a_host_without_the_platform_or_capability_is_refused(self):
        with self.assertRaisesRegex(ValueError, 'cannot run on win'):
            plan(REGISTRY, ['python-suites@win'])
        jobs = {**JOBS, 'display': Job('display', frozenset({'macos', 'linux'}), frozenset({'display'}), 'host',
                                       lambda platform: [])}
        self.assertEqual(pairs(plan(REGISTRY, ['display'], jobs)), [('linux', 'display')])
        with self.assertRaisesRegex(ValueError, 'cannot run on mac'):
            plan(REGISTRY, ['display@mac'], jobs)

    def test_unknown_duplicate_and_unplaceable_selections_fail(self):
        for selectors, message in ((['nope'], 'unknown job'), (['rust-x3f@nowhere'], 'unknown host'),
                                   (['rust-x3f', 'rust-x3f@mac'], 'selected twice')):
            with self.subTest(selectors), self.assertRaisesRegex(ValueError, message):
                plan(REGISTRY, selectors)
        jobs = {'gpu-only': Job('gpu-only', frozenset({'windows'}), frozenset({'gpu'}), 'host', lambda platform: [])}
        with self.assertRaisesRegex(ValueError, 'no registered host'):
            plan(REGISTRY, ['gpu-only'], jobs)

    def test_only_whole_host_placement_is_planned(self):
        jobs = {'shards': Job('shards', frozenset({'macos'}), frozenset(), 'shardable', lambda platform: [])}
        with self.assertRaisesRegex(ValueError, 'only host placement'):
            plan(REGISTRY, ['shards'], jobs)

    def test_python_steps_use_the_platform_test_interpreter(self):
        steps = JOBS['python-suites'].steps('macos')
        self.assertEqual(steps[0].argv[0], '.local/test-python/bin/python')
        self.assertEqual(len(steps), len(PYTHON_SUITES))


class RegistryTests(unittest.TestCase):
    def test_misspelled_or_missing_settings_fail(self):
        row = host('mac', 'macos')
        for change, message in (({'platfrom': 'macos'}, 'needs exactly'), ({'platform': 'beos'}, 'platform'),
                                ({'capabilities': {'gpu': True}}, 'capabilities'),
                                ({'setup': [[]]}, 'setup'), ({'work_folder': ' '}, 'work_folder')):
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
