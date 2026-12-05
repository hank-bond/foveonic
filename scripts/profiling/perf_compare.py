"""Compare two app builds on the same latency workflows in alternating trials, and judge each change against its noise."""

import argparse
import datetime
import json
import os
from pathlib import Path
import subprocess
import sys
import time

from acceptance import build_comparisons, contract_identity, load_catalog
from compare import NOISE_FLOOR_PERCENT, change, compare_reports, overall
from file_hash import digest
from interaction_latency import value_hash

HERE = Path(__file__).resolve().parent
# Trials per build for each workflow. The noise estimate takes the median deviation of each side's
# trials, which needs about five to settle, and an even count puts each build first equally often.
DEFAULT_TRIALS = 6
# With fewer, one or two trials set each side's median deviation, and so the noise.
MINIMUM_TRIALS = 4
# A cached before-set is reused for this long. Within a working day the host's state and the noise
# floors cover the difference between sessions; over days its updates and background work change.
CACHE_HOURS = 24
# Peak memory comes from the scenario's physical-footprint sampler, which reads macOS process usage
# and needs a limit. The limit only stops a runaway app: no workflow comes near it. Memory trials are
# separate from timing trials, which run without the sampler.
MEMORY_GUARD_MB = 16384
# The sampler reads every 100 ms and can miss a short spike. The trials' spread covers that; this
# floor ignores changes the size of allocator and driver rounding.
MEMORY_FLOOR_MIB = 32
# No comparison of identical builds' peak memory has set a percent floor of its own yet, so memory
# borrows the timing one for drift between sessions.
MEMORY_FLOOR_PERCENT = NOISE_FLOOR_PERCENT
MIB = 1024 * 1024
PEAK_FOOTPRINT = 'peak footprint'


def select(catalog, names, full):
    known = build_comparisons(catalog)
    if full and names:
        raise ValueError('choose --workflow or --full')
    chosen = list(known) if full else names or catalog['compare_default']
    unknown = [name for name in chosen if name not in known]
    if unknown or len(set(chosen)) != len(chosen):
        raise ValueError(f"unknown or repeated workflow: {', '.join(unknown) or 'a repeat'}; --list shows them")
    return [known[name] for name in chosen]


def scenario_command(job, binary, cases, directory, memory):
    """One natural Off trial of a workflow, in a background window."""
    command = [sys.executable, str(HERE / 'scenarios.py'), '--binary', str(binary), '--cases', str(cases),
               '--directory', str(directory), '--scenario', job['scenario'], '--count', str(job.get('count', 1)),
               '--quality', job.get('quality', 'quality'), '--mode', 'off', '--trials', '1',
               '--disk-cache-bytes', str(job.get('disk_cache_bytes', 0)),
               '--folder-mode', job.get('folder_mode', 'import'), '--background']
    if 'memory_cache_bytes' in job:
        command += ['--memory-cache-bytes', str(job['memory_cache_bytes'])]
    if 'step_timeout' in job:
        command += ['--step-timeout', str(job['step_timeout'])]
    if memory:
        command += ['--max-memory-mb', str(MEMORY_GUARD_MB)]
    return command


def trial_order(index):
    """Which build goes first in a round: before, after, after, before and so on, so drift during the
    run, and whatever one launch leaves for the next, falls on both builds alike."""
    return ('before', 'after') if index % 2 == 0 else ('after', 'before')


def peak_footprint(directory):
    """The app's largest sampled physical footprint in one trial, in MiB."""
    samples = directory / 'trial-00' / 'physical-memory.jsonl'
    values = [json.loads(line)['physical_footprint_bytes'] for line in samples.read_text().splitlines() if line]
    if not values:
        raise RuntimeError(f'no memory sample in {samples}')
    return max(values) / MIB


def run_trial(job, binary, cases, directory, memory):
    """Run one trial and return its report and, for a `memory` trial, its peak footprint, or fail
    naming its log. A timing trial must also have valid timing."""
    directory.parent.mkdir(parents=True, exist_ok=True)
    log = directory.with_suffix('.log')
    with log.open('x') as output:
        code = subprocess.run(scenario_command(job, binary, cases, directory, memory), stdout=output,
                              stderr=subprocess.STDOUT).returncode
    report_path = directory / 'regression.json'
    if code or not report_path.is_file():
        raise RuntimeError(f"{job['id']}: the scenario failed (status {code}); see {log}")
    report = json.loads(report_path.read_text())
    if memory:
        return report, peak_footprint(directory)
    if report.get('timing_valid') is not True:
        workloads = [item for trial in report['trials'] for item in trial.get('contention', {}).get('other_workloads', [])]
        raise RuntimeError(f"{job['id']}: the trial's timing is not valid"
                           + (f", other workloads ran: {workloads}" if workloads else '') + f'; see {directory}')
    return report, None


def pooled(reports):
    """One report holding the trials of several single-trial reports of one workload, as the
    comparison reads them."""
    trials = [trial for report in reports for trial in report['trials']]
    keys = {json.dumps(report['workload_key'], sort_keys=True) for report in reports}
    return {**reports[0], 'trials': trials, 'trials_requested': len(trials), 'workload_consistent': len(keys) == 1,
            'passed': all(report['passed'] for report in reports),
            'timing_valid': all(report['timing_valid'] for report in reports)}


class BeforeCache:
    """Before-sets by what they measured: the build, the workflow, the cases, the trial count and the
    measuring scripts. Only the before side is kept, because it is the one compared again and again.
    The folder's owner bounds it, deleting the least recently used first, so using a set touches it."""

    def __init__(self, folder, fresh, now=time.time):
        self.folder, self.fresh, self.now = folder, fresh, now

    def path(self, job, binary_sha256, cases_sha256, trials, memory):
        key = value_hash({'binary_sha256': binary_sha256, 'workflow': job, 'cases_sha256': cases_sha256,
                          'trials': trials, 'memory': memory, 'contract': contract_identity()})
        return self.folder / f'{key}.json'

    def load(self, path):
        if self.fresh or not path.is_file():
            return None
        entry = json.loads(path.read_text())
        if self.now() - entry['recorded_epoch'] >= CACHE_HOURS * 3600:
            return None
        os.utime(path)
        return entry

    def store(self, path, report, peaks):
        self.folder.mkdir(parents=True, exist_ok=True)
        recorded = self.now()
        path.write_text(json.dumps({'recorded_epoch': recorded,
                                    'recorded': datetime.datetime.fromtimestamp(recorded).astimezone().isoformat(timespec='seconds'),
                                    'report': report, 'peaks': peaks}) + '\n')


def compare_builds(jobs, before, after, cases, directory, trials, cache=None, memory=False, log=print):
    """Measure both builds on each workflow in turn, alternating, and compare them: their timing, and
    with `memory` their peak memory in trials of its own. A before-set in `cache`, a BeforeCache, is used
    instead of measuring the before build again. The comparison so far is written to comparison.json in
    `directory` after each workflow, so a failure keeps the finished ones."""
    if trials < MINIMUM_TRIALS:
        raise ValueError(f'at least {MINIMUM_TRIALS} trials are needed to estimate the noise')
    if memory and sys.platform != 'darwin':
        raise ValueError('peak memory is sampled on macOS only')
    kinds = ('timing', 'memory') if memory else ('timing',)
    directory.mkdir(parents=True, exist_ok=True)
    started = time.monotonic()
    binaries = {'before': before, 'after': after}
    shas = {side: digest(binary) for side, binary in binaries.items()}
    cases_sha256 = digest(cases)
    result = {'schema_version': 1, 'kind': 'build-comparison', 'trials': trials,
              'before': {'binary': str(before), 'binary_sha256': shas['before']},
              'after': {'binary': str(after), 'binary_sha256': shas['after']},
              'cases': {'path': str(cases), 'sha256': cases_sha256},
              'memory': 'sampled macOS physical footprint, in trials of its own' if memory else 'not measured',
              'verdict': None, 'workflows': [], 'seconds': None,
              'limits': ['Verdicts compare the median of per-trial medians against noise estimated from the trials, '
                         'with fixed floors; they are not significance tests.',
                         'A cached before-set was measured in an earlier session, so its trials did not alternate '
                         'with these.']}
    for job in jobs:
        path = cache and cache.path(job, shas['before'], cases_sha256, trials, memory)
        entry = cache and cache.load(path)
        if entry:
            log(f"{job['id']}: before build measured {entry['recorded']}, reusing it")
        measured = {(side, kind): [] for side in binaries for kind in kinds}
        for index in range(trials):
            for kind in kinds:
                for side in trial_order(index):
                    if side == 'before' and entry:
                        continue
                    trial = directory / job['id'] / kind / side / f'trial-{index:02}'
                    measured[side, kind].append(run_trial(job, binaries[side], cases, trial, kind == 'memory'))
                    log(f"{job['id']}: {side} {kind} trial {index + 1} of {trials} done")
        if entry:
            before_report, before_peaks = entry['report'], entry['peaks']
        else:
            before_report = pooled([report for report, _ in measured['before', 'timing']])
            before_peaks = [peak for _, peak in measured.get(('before', 'memory'), [])]
        try:
            comparison = compare_reports(before_report, pooled([report for report, _ in measured['after', 'timing']]))
        except ValueError as error:
            if entry:
                raise ValueError(f"{job['id']}: the cached before-set does not match: {error}; "
                                 'measure it again with --fresh-before') from error
            raise
        workflow = {'workflow': job['id'], 'scenario': job['scenario'], 'actions': comparison['actions'],
                    'before_cached': entry['recorded'] if entry else None,
                    'workload_key': comparison['workload_key']['sha256'], 'memory': None}
        verdicts = {comparison['verdict']}
        if memory:
            after_peaks = [peak for _, peak in measured['after', 'memory']]
            workflow['memory'] = {'metric': PEAK_FOOTPRINT, 'unit': 'MiB',
                                  **change(before_peaks, after_peaks, MEMORY_FLOOR_PERCENT, MEMORY_FLOOR_MIB)}
            verdicts.add(workflow['memory']['verdict'])
        workflow['verdict'] = overall(verdicts)
        result['workflows'].append(workflow)
        result.update(verdict=overall({row['verdict'] for row in result['workflows']}),
                      seconds=round(time.monotonic() - started, 1))
        (directory / 'comparison.json').write_text(json.dumps(result, indent=2, allow_nan=False) + '\n')
        if cache and not entry:
            cache.store(path, before_report, before_peaks)
    return result


def summary(result):
    """The comparison as text: each workflow's verdict, then a line per action and for peak memory."""
    lines = []
    for workflow in result['workflows']:
        cached = f", before cached {workflow['before_cached']}" if workflow['before_cached'] else ''
        lines.append(f"{workflow['workflow']}: {workflow['verdict']}{cached}")
        rows = [(row['action'], 'ms', *(row['trial_median'][key + '_ms'] for key in ('before', 'after', 'delta', 'noise')),
                 row['verdict']) for row in workflow['actions']]
        if memory := workflow['memory']:
            rows.append((PEAK_FOOTPRINT, memory['unit'], *(memory[key] for key in ('before', 'after', 'delta', 'noise')),
                         memory['verdict']))
        for name, unit, before, after, delta, noise, verdict in rows:
            percent = f' ({100 * delta / before:+.1f}%)' if before else ''
            lines.append(f'  {name:<34} {before:9.1f} -> {after:9.1f} {unit:<3} {delta:+8.1f}{percent:<10} '
                         f'noise {noise:7.1f}  {verdict}')
    lines.append(f"overall: {result['verdict']}")
    return '\n'.join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--before', type=Path, help='the build compared against, such as main or the previous release')
    parser.add_argument('--after', type=Path, help='the build being judged')
    parser.add_argument('--cases', type=Path, help="prepared scenario cases, as prepare_inputs.py writes them")
    parser.add_argument('--directory', type=Path, help='new output directory')
    parser.add_argument('--workflow', action='append', default=[], help="a latency job of the acceptance catalog; "
                        "repeat for more (default: the catalog's compare_default)")
    parser.add_argument('--full', action='store_true', help='every latency workflow, as before a release')
    parser.add_argument('--memory', action='store_true', help='also compare peak memory, in separate trials (macOS)')
    parser.add_argument('--trials', type=int, default=DEFAULT_TRIALS, help=f'trials per build (default {DEFAULT_TRIALS})')
    parser.add_argument('--cache', type=Path, help='folder of before-sets to reuse and keep')
    parser.add_argument('--fresh-before', action='store_true', help='measure the before build even when cached')
    parser.add_argument('--list', action='store_true', help='print the selected workflows and exit')
    args = parser.parse_args()
    try:
        jobs = select(load_catalog(), args.workflow, args.full)
        if args.trials < MINIMUM_TRIALS:
            raise ValueError(f'at least {MINIMUM_TRIALS} trials are needed to estimate the noise')
        if args.list:
            print(json.dumps([{'id': job['id'], 'scenario': job['scenario'], 'count': job.get('count', 1),
                               'evidence': job['evidence']} for job in jobs], indent=2))
            return 0
        if not (args.before and args.after and args.cases and args.directory):
            raise ValueError('a comparison needs --before, --after, --cases and --directory')
        directory = args.directory.resolve()
        directory.mkdir(parents=True, exist_ok=False)
        result = compare_builds(jobs, args.before.resolve(strict=True), args.after.resolve(strict=True),
                                args.cases.resolve(strict=True), directory, args.trials,
                                BeforeCache(args.cache.resolve(), args.fresh_before) if args.cache else None,
                                args.memory)
    except (OSError, ValueError, RuntimeError) as error:
        parser.exit(1, f'{error}\n')
    (directory / 'summary.txt').write_text(summary(result) + '\n')
    print(summary(result))
    return 0


if __name__ == '__main__':
    sys.exit(main())
