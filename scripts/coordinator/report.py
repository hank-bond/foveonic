"""Merge per-host coordinator reports into one result for a revision."""

SCHEMA_VERSION = 1


def job_outcome(job):
    """passed, failed or not-run, judged from the steps the host actually ran."""
    if job is None:
        return 'not-run'
    if job['steps'] and len(job['steps']) == job['planned_steps'] and all(
            step['returncode'] == 0 for step in job['steps']):
        return 'passed'
    return 'failed'


def merge(revision, assignments, host_reports):
    """One result covering every assignment. Anything not run counts against passing."""
    by_host = {}
    for report in host_reports:
        if report['host'] in by_host:
            raise ValueError(f"two reports for host {report['host']}")
        by_host[report['host']] = report
    planned = {(a.host.name, a.job.id) for a in assignments}
    for report in host_reports:
        for job in report['jobs']:
            if (report['host'], job['id']) not in planned:
                raise ValueError(f"{report['host']} reported unplanned job {job['id']}")
    jobs = []
    for assignment in assignments:
        # A host that stopped early may have run some of its jobs. Those still count.
        report = by_host.get(assignment.host.name) or {'jobs': []}
        job = next((job for job in report['jobs'] if job['id'] == assignment.job.id), None)
        jobs.append({'host': assignment.host.name, 'job': assignment.job.id, 'outcome': job_outcome(job),
                     'seconds': None if job is None else job['seconds']})
    counts = {outcome: sum(job['outcome'] == outcome for job in jobs) for outcome in ('passed', 'failed', 'not-run')}
    return {'schema_version': SCHEMA_VERSION, 'revision': revision,
            'passed': bool(jobs) and counts['passed'] == len(jobs), 'counts': counts, 'jobs': jobs,
            'hosts': {name: by_host.get(name) for name in dict.fromkeys(a.host.name for a in assignments)}}
