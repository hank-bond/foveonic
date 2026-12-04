"""Merge per-host coordinator reports into one result for a revision."""

SCHEMA_VERSION = 2
OUTCOMES = ('passed', 'suspect', 'failed', 'not-run')


def job_outcome(job):
    """passed, failed or not-run, judged from the steps the host actually ran."""
    if job is None:
        return 'not-run'
    if job['steps'] and len(job['steps']) == job['planned_steps'] and all(
            step['returncode'] == 0 for step in job['steps']):
        return 'passed'
    return 'failed'


def shard_outcome(attempts):
    """A shard's outcome from its attempts in order. One that failed on a host and then passed on
    another is `suspect`: the failure may belong to the first host.
    """
    if not attempts:
        return 'not-run'
    if attempts[-1]['outcome'] != 'passed':
        return 'failed'
    return 'suspect' if len(attempts) > 1 else 'passed'


def sharded_result(job, attempts):
    """One result for a job split across hosts. `attempts` maps each shard ID to its attempts.
    Its `seconds` add up the attempts' host time, not wall time.
    """
    shards = [{'id': shard.id, 'outcome': shard_outcome(attempts.get(shard.id, [])),
               'attempts': attempts.get(shard.id, [])} for shard in job.shards]
    outcomes = {shard['outcome'] for shard in shards}
    # The worst shard decides: a real failure first, then missing work, then a host-only failure.
    outcome = next(name for name in ('failed', 'not-run', 'suspect', 'passed') if name in outcomes)
    suspect = sorted({attempt['host'] for shard in shards if shard['outcome'] == 'suspect'
                      for attempt in shard['attempts'][:-1]})
    return {'host': None, 'job': job.id, 'outcome': outcome,
            'seconds': round(sum(a['seconds'] or 0 for shard in shards for a in shard['attempts']), 1),
            'suspect_hosts': suspect, 'shards': shards}


def merge(revision, plan, host_reports):
    """One result covering every assignment and sharded job. Anything not run counts against passing."""
    by_host = {}
    for report in host_reports:
        if report['host'] in by_host:
            raise ValueError(f"two reports for host {report['host']}")
        by_host[report['host']] = report
    planned = {(a.host.name, a.job.id) for a in plan.assignments}
    shards = {shard.id: hosts for job, hosts in plan.sharded for shard in job.shards}
    attempts = {}
    for report in host_reports:
        for job in report['jobs']:
            if job['id'] in shards and report['host'] in shards[job['id']]:
                attempts.setdefault(job['id'], []).append(
                    {'host': report['host'], 'outcome': job_outcome(job), 'started': job['started'],
                     'seconds': job['seconds']})
            elif (report['host'], job['id']) not in planned:
                raise ValueError(f"{report['host']} reported unplanned job {job['id']}")
    jobs = []
    for assignment in plan.assignments:
        # A host that stopped early may have run some of its jobs. Those still count.
        report = by_host.get(assignment.host.name) or {'jobs': []}
        job = next((job for job in report['jobs'] if job['id'] == assignment.job.id), None)
        jobs.append({'host': assignment.host.name, 'job': assignment.job.id, 'outcome': job_outcome(job),
                     'seconds': None if job is None else job['seconds']})
    # Hosts report in any order; a shard's attempts are kept in the order they started.
    for shard_attempts in attempts.values():
        shard_attempts.sort(key=lambda attempt: attempt['started'])
    jobs += [sharded_result(job, attempts) for job, _ in plan.sharded]
    counts = {outcome: sum(job['outcome'] == outcome for job in jobs) for outcome in OUTCOMES}
    return {'schema_version': SCHEMA_VERSION, 'revision': revision,
            'passed': bool(jobs) and counts['passed'] == len(jobs), 'counts': counts, 'jobs': jobs,
            'hosts': {host.name: by_host.get(host.name) for host in plan.hosts}}
