"""Check how per-host reports merge into one result, including hosts that never ran."""

import unittest

from coordinator.jobs import plan
from coordinator.report import merge
from coordinator.test_jobs import JOBS, REGISTRY


def step(returncode=0):
    return {'name': 'step', 'returncode': returncode, 'seconds': 1.0, 'log': 'step.log', 'argv': ['true']}


def report(host, jobs, status='ran'):
    return {'host': host, 'platform': 'macos', 'gpu': 'test GPU', 'status': status, 'reason': None,
            'prepare': [], 'jobs': jobs, 'seconds': 5.0}


ASSIGNMENTS = plan(REGISTRY, ['python-suites@mac', 'rust-x3f@mac', 'rust-workspace@win'], JOBS)


class MergeTests(unittest.TestCase):
    def test_all_jobs_passing_on_all_hosts_passes(self):
        result = merge('abc', ASSIGNMENTS, [
            report('mac', [{'id': 'python-suites', 'planned_steps': 1, 'steps': [step()], 'seconds': 2.0},
                           {'id': 'rust-x3f', 'planned_steps': 1, 'steps': [step()], 'seconds': 3.0}]),
            report('win', [{'id': 'rust-workspace', 'planned_steps': 2, 'steps': [step(), step()], 'seconds': 9.0}])])
        self.assertTrue(result['passed'])
        self.assertEqual(result['counts'], {'passed': 3, 'failed': 0, 'not-run': 0})
        self.assertEqual([job['seconds'] for job in result['jobs']], [2.0, 3.0, 9.0])
        self.assertEqual(list(result['hosts']), ['mac', 'win'])

    def test_a_failed_or_unfinished_job_fails_the_result(self):
        result = merge('abc', ASSIGNMENTS, [
            report('mac', [{'id': 'python-suites', 'planned_steps': 1, 'steps': [step(1)], 'seconds': 2.0},
                           {'id': 'rust-x3f', 'planned_steps': 1, 'steps': [step()], 'seconds': 3.0}]),
            report('win', [{'id': 'rust-workspace', 'planned_steps': 2, 'steps': [step()], 'seconds': 9.0}])])
        self.assertFalse(result['passed'])
        self.assertEqual([job['outcome'] for job in result['jobs']], ['failed', 'passed', 'failed'])

    def test_a_busy_or_missing_host_leaves_its_jobs_not_run(self):
        result = merge('abc', ASSIGNMENTS, [report('mac', [], status='busy')])
        self.assertFalse(result['passed'])
        self.assertEqual(result['counts'], {'passed': 0, 'failed': 0, 'not-run': 3})
        self.assertIsNone(result['hosts']['win'])

    def test_unplanned_or_repeated_reports_are_rejected(self):
        with self.assertRaisesRegex(ValueError, 'unplanned'):
            merge('abc', ASSIGNMENTS, [report('win', [{'id': 'python-suites', 'planned_steps': 1,
                                                       'steps': [step()], 'seconds': 1.0}])])
        with self.assertRaisesRegex(ValueError, 'two reports'):
            merge('abc', ASSIGNMENTS, [report('mac', []), report('mac', [])])


if __name__ == '__main__':
    unittest.main()
