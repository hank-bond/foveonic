"""Merge the host reports and the shard pool's results into one result for a revision."""

SCHEMA_VERSION = 3
OUTCOMES = ('passed', 'suspect', 'failed', 'not-run')


def merge(revision, plan, host_reports, shard_results):
    """One result covering every whole job on every host, and every split job. Anything not run
    counts against passing.
    """
    by_host = {report['host']: report for report in host_reports}
    jobs = []
    for placement in plan.placements:
        if placement.split:
            continue
        for host in placement.hosts:
            # A host that stopped early may have run some of its jobs. Those still count, and its
            # reason for stopping is the reason the others did not run.
            report = by_host[host.name]
            job = next((job for job in report['jobs'] if job['id'] == placement.job.id), None)
            jobs.append({'host': host.name, 'job': placement.job.id,
                         'outcome': 'not-run' if job is None else job['outcome'],
                         'seconds': None if job is None else job['seconds'],
                         'reason': report['reason'] if job is None else job['reason']})
    jobs += shard_results
    counts = {outcome: sum(job['outcome'] == outcome for job in jobs) for outcome in OUTCOMES}
    return {'schema_version': SCHEMA_VERSION, 'revision': revision,
            'passed': bool(jobs) and counts['passed'] == len(jobs), 'counts': counts, 'jobs': jobs,
            'hosts': {host.name: by_host[host.name] for host in plan.hosts},
            'left_behind': {name: report['left_behind'] for name, report in by_host.items() if report['left_behind']}}
