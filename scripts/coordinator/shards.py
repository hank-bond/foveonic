"""Hand the shards of shardable jobs to hosts as they become free, retrying a failed shard once on another host."""
import threading

# A shard that fails runs once more on another eligible host. If it passes there, the job is
# reported as suspect on the first host rather than passed.
ATTEMPTS = 2


class ShardPool:
    """Shared by the host threads of one run. `sharded` pairs each shardable job with its host names."""

    def __init__(self, sharded):
        self._changed = threading.Condition()
        self._jobs = {job.id: (job, frozenset(hosts)) for job, hosts in sharded}
        self._pending = [shard for job, _ in sharded for shard in job.shards]
        self._running = []
        self._tried = {shard.id: [] for shard in self._pending}

    def jobs_for(self, host):
        """The shardable jobs whose shards this host may take."""
        return [job for job, hosts in self._jobs.values() if host in hosts]

    def _may_take(self, shard, host, runnable):
        hosts = self._jobs[shard.shard_of][1]
        return shard.shard_of in runnable and host in hosts and host not in self._tried[shard.id]

    def take(self, host, runnable):
        """The next shard for host, of a job in `runnable` (the jobs whose stages passed there), or None
        when none is left. While a shard this host has not tried runs elsewhere, it may yet fail and
        come back, so the host waits for it.
        """
        with self._changed:
            while True:
                for shard in self._pending:
                    if self._may_take(shard, host, runnable):
                        self._pending.remove(shard)
                        self._running.append(shard)
                        return shard
                if not any(self._may_take(shard, host, runnable) for shard in self._running):
                    return None
                self._changed.wait()

    def done(self, shard, host, outcome):
        """Record how a shard ended on host: passed, failed, or not-run when the host lost contact
        before the shard's result was known. A not-run shard goes back as untried work.
        """
        with self._changed:
            self._running.remove(shard)
            if outcome != 'not-run':
                self._tried[shard.id].append(host)
            if outcome != 'passed' and len(self._tried[shard.id]) < ATTEMPTS:
                # First in line, so a free host retries it before taking new work.
                self._pending.insert(0, shard)
            self._changed.notify_all()
