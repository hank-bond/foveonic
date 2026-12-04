"""Check that hosts share shards, retry a failed one once elsewhere, and wait only for shards that may come back."""

import threading
import unittest

from coordinator.jobs import Job
from coordinator.shards import ShardPool


def sharded(name, count):
    shards = tuple(Job(f'{name}.{index}', frozenset({'macos'}), frozenset(), lambda host: [], shard_of=name)
                   for index in range(count))
    return Job(name, frozenset({'macos'}), frozenset(), lambda host: [], shards=shards)


JOB = sharded('job', 2)


class ShardPoolTests(unittest.TestCase):
    def test_hosts_take_shards_in_order_until_none_is_left(self):
        pool = ShardPool([(JOB, ('a', 'b'))])
        first, second = pool.take('a', {'job'}), pool.take('b', {'job'})
        self.assertEqual([first.id, second.id], ['job.0', 'job.1'])
        pool.done(first, 'a', True)
        pool.done(second, 'b', True)
        self.assertIsNone(pool.take('a', {'job'}))

    def test_a_failed_shard_goes_to_another_host_once(self):
        pool = ShardPool([(sharded('job', 1), ('a', 'b', 'c'))])
        shard = pool.take('a', {'job'})
        pool.done(shard, 'a', False)
        # The host that failed it never gets it back.
        self.assertIsNone(pool.take('a', {'job'}))
        retry = pool.take('b', {'job'})
        self.assertEqual(retry.id, shard.id)
        pool.done(retry, 'b', False)
        self.assertIsNone(pool.take('c', {'job'}))

    def test_a_host_only_takes_shards_of_jobs_it_may_and_can_run(self):
        other = sharded('other', 1)
        pool = ShardPool([(JOB, ('a', 'b')), (other, ('b',))])
        self.assertEqual([job.id for job in pool.jobs_for('a')], ['job'])
        self.assertIsNone(pool.take('b', {'other-stage-failed'}))
        self.assertEqual(pool.take('a', {'job', 'other'}).id, 'job.0')
        self.assertEqual(pool.take('b', {'job', 'other'}).id, 'job.1')

    def test_a_free_host_waits_for_a_running_shard_that_may_come_back(self):
        pool = ShardPool([(sharded('job', 1), ('a', 'b'))])
        shard = pool.take('a', {'job'})
        taken = []
        waiter = threading.Thread(target=lambda: taken.append(pool.take('b', {'job'})))
        waiter.start()
        waiter.join(0.1)
        self.assertTrue(waiter.is_alive())
        pool.done(shard, 'a', False)
        waiter.join(5)
        self.assertEqual([job.id for job in taken], ['job.0'])

    def test_a_waiting_host_is_released_when_the_running_shard_passes(self):
        pool = ShardPool([(sharded('job', 1), ('a', 'b'))])
        shard = pool.take('a', {'job'})
        taken = []
        waiter = threading.Thread(target=lambda: taken.append(pool.take('b', {'job'})))
        waiter.start()
        pool.done(shard, 'a', True)
        waiter.join(5)
        self.assertEqual(taken, [None])


if __name__ == '__main__':
    unittest.main()
