"""Check that hosts share shards, retry a failed one once elsewhere, wait only for shards that may come
back, and that the pool's record of attempts becomes one result per split job.
"""

from collections import namedtuple
import threading
import unittest

from coordinator.jobs import Job, Placement
from coordinator.shards import ShardPool

Host = namedtuple('Host', 'name')


def sharded(name, count):
    shards = tuple(Job(f'{name}.{index}', frozenset({'macos'}), frozenset(), lambda host: [], shard_of=name)
                   for index in range(count))
    return Job(name, frozenset({'macos'}), frozenset(), lambda host: [], shards=shards)


def pool(*placements):
    """A pool from (job, host names) pairs."""
    return ShardPool([Placement(job, tuple(Host(name) for name in hosts), split=True) for job, hosts in placements])


def ended(outcome, reason=None):
    return {'outcome': outcome, 'reason': reason, 'seconds': 2.0}


JOB = sharded('job', 2)


class ShardPoolTests(unittest.TestCase):
    def test_hosts_take_shards_in_order_until_none_is_left(self):
        shards = pool((JOB, ('a', 'b')))
        first, second = shards.take('a', {'job'}), shards.take('b', {'job'})
        self.assertEqual([first.id, second.id], ['job.0', 'job.1'])
        shards.done(first, 'a', ended('passed'))
        shards.done(second, 'b', ended('passed'))
        self.assertIsNone(shards.take('a', {'job'}))

    def test_a_failed_shard_goes_to_another_host_once(self):
        shards = pool((sharded('job', 1), ('a', 'b', 'c')))
        shard = shards.take('a', {'job'})
        shards.done(shard, 'a', ended('failed'))
        # The host that failed it never gets it back.
        self.assertIsNone(shards.take('a', {'job'}))
        retry = shards.take('b', {'job'})
        self.assertEqual(retry.id, shard.id)
        shards.done(retry, 'b', ended('failed'))
        self.assertIsNone(shards.take('c', {'job'}))

    def test_a_shard_a_host_could_not_finish_goes_back_without_using_an_attempt(self):
        shards = pool((sharded('job', 1), ('a', 'b', 'c')))
        shard = shards.take('a', {'job'})
        shards.done(shard, 'a', ended('not-run', 'agent refused operation'))
        retry = shards.take('b', {'job'})
        shards.done(retry, 'b', ended('failed'))
        # b's failure is the first real attempt, so c still retries it.
        self.assertEqual(shards.take('c', {'job'}).id, shard.id)

    def test_a_host_only_takes_shards_of_jobs_it_may_and_can_run(self):
        other = sharded('other', 1)
        shards = pool((JOB, ('a', 'b')), (other, ('b',)))
        self.assertEqual([job.id for job in shards.jobs_for('a')], ['job'])
        self.assertIsNone(shards.take('b', {'other-stage-failed'}))
        self.assertEqual(shards.take('a', {'job', 'other'}).id, 'job.0')
        self.assertEqual(shards.take('b', {'job', 'other'}).id, 'job.1')

    def test_a_free_host_waits_for_a_running_shard_that_may_come_back(self):
        shards = pool((sharded('job', 1), ('a', 'b')))
        shard = shards.take('a', {'job'})
        taken = []
        waiter = threading.Thread(target=lambda: taken.append(shards.take('b', {'job'})))
        waiter.start()
        waiter.join(0.1)
        self.assertTrue(waiter.is_alive())
        shards.done(shard, 'a', ended('failed'))
        waiter.join(5)
        self.assertEqual([job.id for job in taken], ['job.0'])

    def test_a_waiting_host_is_released_when_the_running_shard_passes(self):
        shards = pool((sharded('job', 1), ('a', 'b')))
        shard = shards.take('a', {'job'})
        taken = []
        waiter = threading.Thread(target=lambda: taken.append(shards.take('b', {'job'})))
        waiter.start()
        waiter.join(0.1)
        self.assertTrue(waiter.is_alive())
        shards.done(shard, 'a', ended('passed'))
        waiter.join(5)
        self.assertEqual(taken, [None])


class StopTests(unittest.TestCase):
    def test_a_stop_releases_a_waiting_host_and_hands_out_nothing_more(self):
        shards = pool((sharded('job', 1), ('a', 'b')))
        # a waits for the shard running on b, which may fail and come back.
        shards.take('b', {'job'})
        taken = []
        waiter = threading.Thread(target=lambda: taken.append(shards.take('a', {'job'})))
        waiter.start()
        waiter.join(0.1)
        self.assertTrue(waiter.is_alive())
        shards.stop()
        waiter.join(5)
        self.assertEqual(taken, [None])
        self.assertIsNone(shards.take('b', {'job'}))


class ShardResultTests(unittest.TestCase):
    def run_all(self, shards, outcomes):
        """Hosts take shards in turn, ending each with the next outcome given for that host."""
        for host, outcome in outcomes:
            shards.done(shards.take(host, {'job'}), host, ended(*outcome))
        return shards.results()[0]

    def test_shards_from_several_hosts_make_one_passing_job(self):
        job = self.run_all(pool((JOB, ('a', 'b'))), [('a', ('passed',)), ('b', ('passed',))])
        self.assertEqual((job['host'], job['job'], job['outcome'], job['seconds']), (None, 'job', 'passed', 4.0))
        self.assertEqual([attempt['host'] for shard in job['shards'] for attempt in shard['attempts']], ['a', 'b'])

    def test_a_shard_that_failed_on_one_host_and_passed_on_another_makes_the_job_suspect(self):
        job = self.run_all(pool((JOB, ('a', 'b'))),
                           [('a', ('failed',)), ('b', ('passed',)), ('b', ('passed',))])
        self.assertEqual((job['outcome'], job['suspect_hosts']), ('suspect', ['a']))
        self.assertEqual([a['outcome'] for a in job['shards'][0]['attempts']], ['failed', 'passed'])

    def test_a_shard_interrupted_by_lost_contact_is_no_attempt(self):
        job = self.run_all(pool((JOB, ('a', 'b'))),
                           [('a', ('not-run', 'agent refused operation')), ('b', ('passed',)), ('b', ('passed',))])
        self.assertEqual((job['outcome'], job['suspect_hosts']), ('passed', []))
        self.assertEqual(job['shards'][0]['interrupted'], [{'host': 'a', 'reason': 'agent refused operation'}])

    def test_a_shard_failing_everywhere_fails_and_one_never_run_is_named(self):
        job = self.run_all(pool((sharded('job', 1), ('a', 'b'))), [('a', ('failed',)), ('b', ('failed',))])
        self.assertEqual(job['outcome'], 'failed')
        job = self.run_all(pool((JOB, ('a',))), [('a', ('passed',))])
        self.assertEqual((job['outcome'], job['reason']), ('not-run', 'shards that never ran: job.1'))


if __name__ == '__main__':
    unittest.main()
