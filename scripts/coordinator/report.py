"""Merge per-host coordinator reports into one result for a revision."""

SCHEMA_VERSION = 2
OUTCOMES = ('passed', 'suspect', 'failed', 'not-run')


def job_outcome(job):
    """passed, failed or not-run, judged from the steps the host actually ran. A job is not run
    when its host never reported it or lost contact before its outcome was known.
    """
    if job is None or job['not_run']:
        return 'not-run'
    if not job['error'] and job['steps'] and len(job['steps']) == job['planned_steps'] and all(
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


def sharded_result(job, attempts, interrupted):
    """One result for a job split across hosts. `attempts` maps each shard ID to its attempts, and
    `interrupted` to the hosts that lost contact while running it, with the reason.
    Its `seconds` add up the attempts' host time, not wall time.
    """
    shards = [{'id': shard.id, 'outcome': shard_outcome(attempts.get(shard.id, [])),
               'attempts': attempts.get(shard.id, []), 'interrupted': interrupted.get(shard.id, [])}
              for shard in job.shards]
    outcomes = {shard['outcome'] for shard in shards}
    # The worst shard decides: a real failure first, then missing work, then a host-only failure.
    outcome = next(name for name in ('failed', 'not-run', 'suspect', 'passed') if name in outcomes)
    suspect = sorted({attempt['host'] for shard in shards if shard['outcome'] == 'suspect'
                      for attempt in shard['attempts'][:-1]})
    unrun = [shard['id'] for shard in shards if shard['outcome'] == 'not-run']
    return {'host': None, 'job': job.id, 'outcome': outcome,
            'seconds': round(sum(a['seconds'] or 0 for shard in shards for a in shard['attempts']), 1),
            'reason': f"shards that never ran: {', '.join(unrun)}" if unrun else None,
            'suspect_hosts': suspect, 'shards': shards}


def reason(job, report):
    """Why a job did not pass: its error, why it did not run, or why its host stopped before it."""
    if job is None:
        return report.get('reason') or 'its host did not report it'
    return job['not_run'] or job['error']


def merge(revision, plan, host_reports):
    """One result covering every assignment and sharded job. Anything not run counts against passing."""
    by_host = {}
    for report in host_reports:
        if report['host'] in by_host:
            raise ValueError(f"two reports for host {report['host']}")
        by_host[report['host']] = report
    planned = {(a.host.name, a.job.id) for a in plan.assignments}
    shards = {shard.id: hosts for job, hosts in plan.sharded for shard in job.shards}
    attempts, interrupted = {}, {}
    for report in host_reports:
        ids = [job['id'] for job in report['jobs']]
        if len(set(ids)) != len(ids):
            raise ValueError(f"{report['host']} reported a job twice")
        for job in report['jobs']:
            if job['id'] in shards and report['host'] in shards[job['id']]:
                # A shard its host lost contact during went back to the pool, so it is no attempt.
                if job['not_run']:
                    interrupted.setdefault(job['id'], []).append({'host': report['host'], 'reason': job['not_run']})
                    continue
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
                     'seconds': None if job is None else job['seconds'], 'reason': reason(job, report)})
    # Hosts report in any order; a shard's attempts are kept in the order they started.
    for shard_attempts in attempts.values():
        shard_attempts.sort(key=lambda attempt: attempt['started'])
    jobs += [sharded_result(job, attempts, interrupted) for job, _ in plan.sharded]
    counts = {outcome: sum(job['outcome'] == outcome for job in jobs) for outcome in OUTCOMES}
    return {'schema_version': SCHEMA_VERSION, 'revision': revision,
            'passed': bool(jobs) and counts['passed'] == len(jobs), 'counts': counts, 'jobs': jobs,
            'hosts': {host.name: by_host.get(host.name) for host in plan.hosts},
            'left_behind': {name: report['left_behind'] for name, report in by_host.items() if report['left_behind']}}
