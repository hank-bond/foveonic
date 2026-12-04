"""Check how host reports and split-job results merge into one result, including hosts that never ran."""

import unittest

from coordinator.jobs import plan
from coordinator.report import merge
from coordinator.test_jobs import JOBS, REGISTRY


def job(name, outcome='passed', reason=None, seconds=2.0):
    return {'id': name, 'shard_of': None, 'outcome': outcome, 'reason': reason, 'steps': [], 'seconds': seconds}


def report(host, jobs, status='ran', reason=None):
    return {'host': host, 'status': status, 'reason': reason, 'jobs': jobs, 'left_behind': None}


PLANNED = plan(REGISTRY, ['python-suites@mac', 'rust-x3f@mac', 'rust-workspace@win'], JOBS)


class MergeTests(unittest.TestCase):
    def test_all_jobs_passing_on_all_hosts_passes(self):
        result = merge('abc', PLANNED, [report('mac', [job('python-suites'), job('rust-x3f', seconds=3.0)]),
                                        report('win', [job('rust-workspace', seconds=9.0)])], [])
        self.assertTrue(result['passed'])
        self.assertEqual(result['counts'], {'passed': 3, 'suspect': 0, 'failed': 0, 'not-run': 0})
        self.assertEqual([job['seconds'] for job in result['jobs']], [2.0, 3.0, 9.0])
        self.assertEqual(list(result['hosts']), ['mac', 'win'])

    def test_a_failed_job_fails_the_result_with_its_reason(self):
        result = merge('abc', PLANNED, [
            report('mac', [job('python-suites', 'failed', 'step x failed'), job('rust-x3f')]),
            report('win', [job('rust-workspace')])], [])
        self.assertFalse(result['passed'])
        self.assertEqual([(job['outcome'], job['reason']) for job in result['jobs']],
                         [('failed', 'step x failed'), ('passed', None), ('passed', None)])

    def test_a_busy_or_missing_host_leaves_its_jobs_not_run_with_its_reason(self):
        result = merge('abc', PLANNED, [report('mac', [], status='busy', reason='the host lock is held')], [])
        self.assertFalse(result['passed'])
        self.assertEqual([(job['outcome'], job['reason']) for job in result['jobs']],
                         [('not-run', 'the host lock is held')] * 2 + [('not-run', 'its host did not report it')])
        self.assertIsNone(result['hosts']['win'])

    def test_a_host_that_stopped_early_keeps_the_jobs_it_ran(self):
        lost = 'agent refused operation'
        result = merge('abc', PLANNED, [report('mac', [job('python-suites', 'not-run', lost)], 'error', lost),
                                        report('win', [job('rust-workspace')])], [])
        self.assertEqual([(job['outcome'], job['reason']) for job in result['jobs']],
                         [('not-run', lost), ('not-run', lost), ('passed', None)])

    def test_split_jobs_count_with_the_rest(self):
        split = {'host': None, 'job': 'core_synthetic-none', 'outcome': 'suspect', 'seconds': 4.0, 'reason': None,
                 'suspect_hosts': ['mac'], 'shards': []}
        result = merge('abc', PLANNED, [report('mac', [job('python-suites'), job('rust-x3f')]),
                                        report('win', [job('rust-workspace')])], [split])
        self.assertFalse(result['passed'])
        self.assertEqual(result['counts'], {'passed': 3, 'suspect': 1, 'failed': 0, 'not-run': 0})

    def test_hosts_that_left_something_behind_are_listed(self):
        left = {'lock': 'work/host.lock'}
        result = merge('abc', PLANNED, [{**report('mac', []), 'left_behind': left}, report('win', [])], [])
        self.assertEqual(result['left_behind'], {'mac': left})


if __name__ == '__main__':
    unittest.main()
