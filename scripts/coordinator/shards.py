"""Hand split jobs' shards to free hosts, retry a failed one once elsewhere, and record how each ended."""
import threading

# A shard that fails runs once more on another eligible host. If it passes there, the job is
# reported as suspect on the first host rather than passed.
ATTEMPTS = 2


def shard_outcome(attempts):
    """A shard's outcome from its attempts in order. One that failed on a host and then passed on
    another is `suspect`: the failure may belong to the first host.
    """
    if not attempts:
        return 'not-run'
    if attempts[-1]['outcome'] != 'passed':
        return 'failed'
    return 'suspect' if len(attempts) > 1 else 'passed'


class ShardPool:
    """Shared by the host threads of one run. `placements` are the plan's split jobs."""

    def __init__(self, placements):
        self._changed = threading.Condition()
        # Set when the run is stopped. Hosts read it between steps and take no more shards.
        self.stopping = threading.Event()
        self._placements = placements
        self._hosts = {p.job.id: frozenset(host.name for host in p.hosts) for p in placements}
        self._pending = [shard for p in placements for shard in p.job.shards]
        self._running = []
        # Per shard, in the order they ended: attempts with an outcome, and runs cut short by lost contact.
        self._attempts = {shard.id: [] for shard in self._pending}
        self._interrupted = {shard.id: [] for shard in self._pending}

    def jobs_for(self, host):
        """The split jobs whose shards this host may take."""
        return [p.job for p in self._placements if host in self._hosts[p.job.id]]

    def _may_take(self, shard, host, runnable):
        tried = {attempt['host'] for attempt in self._attempts[shard.id]}
        return shard.shard_of in runnable and host in self._hosts[shard.shard_of] and host not in tried

    def take(self, host, runnable):
        """The next shard for host, of a job in `runnable` (the jobs whose stages passed there), or None
        when none is left. While a shard this host has not tried runs elsewhere, it may yet fail and
        come back, so the host waits for it.
        """
        with self._changed:
            while not self.stopping.is_set():
                for shard in self._pending:
                    if self._may_take(shard, host, runnable):
                        self._pending.remove(shard)
                        self._running.append(shard)
                        return shard
                if not any(self._may_take(shard, host, runnable) for shard in self._running):
                    return None
                self._changed.wait()
            return None

    def stop(self):
        """Stop the run: hosts take no more shards, and stop at their next step."""
        with self._changed:
            self.stopping.set()
            self._changed.notify_all()

    def done(self, shard, host, result):
        """Record how a shard ended on host. A shard whose host lost contact (`not-run`) goes back
        as untried work; a failed one goes back once for another host.
        """
        with self._changed:
            self._running.remove(shard)
            if result['outcome'] == 'not-run':
                self._interrupted[shard.id].append({'host': host, 'reason': result['reason']})
                self._pending.insert(0, shard)
            else:
                attempts = self._attempts[shard.id]
                attempts.append({'host': host, 'outcome': result['outcome'], 'seconds': result['seconds']})
                if result['outcome'] != 'passed' and len(attempts) < ATTEMPTS:
                    # First in line, so a free host retries it before taking new work.
                    self._pending.insert(0, shard)
            self._changed.notify_all()

    def results(self):
        """One result per split job. The worst shard decides: a real failure first, then missing
        work, then a host-only failure. `seconds` adds up the attempts' host time, not wall time.
        """
        results = []
        for placement in self._placements:
            shards = [{'id': shard.id, 'outcome': shard_outcome(self._attempts[shard.id]),
                       'attempts': self._attempts[shard.id], 'interrupted': self._interrupted[shard.id]}
                      for shard in placement.job.shards]
            outcomes = {shard['outcome'] for shard in shards}
            unrun = [shard['id'] for shard in shards if shard['outcome'] == 'not-run']
            results.append({
                'host': None, 'job': placement.job.id,
                'outcome': next(name for name in ('failed', 'not-run', 'suspect', 'passed') if name in outcomes),
                'seconds': round(sum(a['seconds'] for shard in shards for a in shard['attempts']), 1),
                'reason': f"shards that never ran: {', '.join(unrun)}" if unrun else None,
                'suspect_hosts': sorted({attempt['host'] for shard in shards if shard['outcome'] == 'suspect'
                                         for attempt in shard['attempts'][:-1]}),
                'shards': shards})
        return results
