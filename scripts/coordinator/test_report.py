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
        self.assertEqual(result['counts'], {'passed': 3, 'suspect': 0, 'failed': 0, 'not-run': 0})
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
        self.assertEqual(result['counts'], {'passed': 0, 'suspect': 0, 'failed': 0, 'not-run': 3})
        self.assertIsNone(result['hosts']['win'])

    def test_unplanned_or_repeated_reports_are_rejected(self):
        with self.assertRaisesRegex(ValueError, 'unplanned'):
            merge('abc', ASSIGNMENTS, [report('win', [{'id': 'python-suites', 'planned_steps': 1,
                                                       'steps': [step()], 'seconds': 1.0}])])
        with self.assertRaisesRegex(ValueError, 'two reports'):
            merge('abc', ASSIGNMENTS, [report('mac', []), report('mac', [])])


SHARDED = plan(REGISTRY, ['core_synthetic-none'], JOBS)
SHARDS = [shard.id for shard in JOBS['core_synthetic-none'].shards]


def ran(shard, returncode=0, started=0.0):
    return {'id': shard, 'shard_of': 'core_synthetic-none', 'planned_steps': 1, 'steps': [step(returncode)],
            'started': started, 'seconds': 2.0}


class ShardedMergeTests(unittest.TestCase):
    def merged(self, mac, linux):
        result = merge('abc', SHARDED, [report('mac', mac), report('linux', linux)])
        return result, result['jobs'][0]

    def test_shards_from_several_hosts_merge_into_one_job(self):
        result, job = self.merged([ran(name) for name in SHARDS[:4]], [ran(name) for name in SHARDS[4:]])
        self.assertTrue(result['passed'])
        self.assertEqual((job['host'], job['job'], job['outcome']), (None, 'core_synthetic-none', 'passed'))
        self.assertEqual(job['seconds'], 2.0 * len(SHARDS))
        self.assertEqual([attempt['host'] for shard in job['shards'] for attempt in shard['attempts']],
                         ['mac'] * 4 + ['linux'] * (len(SHARDS) - 4))
        self.assertEqual(list(result['hosts']), ['mac', 'linux'])

    def test_a_shard_that_failed_on_one_host_and_passed_on_another_makes_the_job_suspect(self):
        # The linux report arrives first; the failed attempt still comes first.
        result = merge('abc', SHARDED, [report('linux', [ran(name, started=10.0) for name in SHARDS]),
                                        report('mac', [ran(SHARDS[0], 101)])])
        job = result['jobs'][0]
        self.assertFalse(result['passed'])
        self.assertEqual((job['outcome'], job['suspect_hosts']), ('suspect', ['mac']))
        self.assertEqual([a['outcome'] for a in job['shards'][0]['attempts']], ['failed', 'passed'])
        self.assertEqual(result['counts']['suspect'], 1)

    def test_a_shard_failing_everywhere_fails_and_a_missing_one_is_not_run(self):
        _, job = self.merged([ran(SHARDS[0], 1)], [ran(SHARDS[0], 1), *(ran(name) for name in SHARDS[1:])])
        self.assertEqual(job['outcome'], 'failed')
        _, job = self.merged([ran(name) for name in SHARDS[1:]], [])
        self.assertEqual((job['outcome'], job['shards'][0]['outcome']), ('not-run', 'not-run'))

    def test_a_shard_reported_by_a_host_outside_its_job_is_rejected(self):
        with self.assertRaisesRegex(ValueError, 'unplanned'):
            merge('abc', SHARDED, [report('win', [ran(SHARDS[0])])])


if __name__ == '__main__':
    unittest.main()
