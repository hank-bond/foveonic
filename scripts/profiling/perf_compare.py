"""Compare two app builds on the same latency workflows in alternating trials, and judge each change against their spread."""

import argparse
from copy import deepcopy
import datetime
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import time

from acceptance import build_comparisons, contract_identity, load_catalog
from compare import NOISE_FLOOR_PERCENT, change, compare_reports, overall
from file_hash import digest
from interaction_latency import value_hash
from scenario_checks import same_numeric

HERE = Path(__file__).resolve().parent
# Trials per build for each workflow, an even count so each build goes first equally often. Six is the
# fewest whose rank test can reach compare.SIGNIFICANCE: five each give at best a 1 in 252 chance. With
# six, a slow trial that reaches into the other build's hides any change; eight tolerate one that
# passes up to five of them, for about a third more time.
MINIMUM_TRIALS = 6
DEFAULT_TRIALS = 8
# A cached before-set is reused for this long, and checked in every comparison that reuses it by this
# many new trials of the before build, alternating with the after build's first rounds. Should their
# per-trial medians move past the floors from the cached ones, as when the host runs warmer or slower
# than when the set was measured, the workflow is measured again with both builds alternating.
CACHE_HOURS = 24
DRIFT_TRIALS = 2
# Peak memory is the exact whole-process peak the kernel reports when the app exits, which the scenario
# records for every trial. Memory still runs in trials of its own, as it did when it was sampled. This floor ignores changes the size of allocator and driver rounding.
MEMORY_FLOOR_MIB = 32
# No comparison of identical builds' peak memory has set a percent floor of its own yet, so memory
# borrows the timing one for drift between sessions.
MEMORY_FLOOR_PERCENT = NOISE_FLOOR_PERCENT
MIB = 1024 * 1024
PEAK_MEMORY = 'peak memory'


def select(catalog, names, full):
    known = build_comparisons(catalog)
    if full and names:
        raise ValueError('choose --workflow or --full')
    chosen = list(known) if full else names or catalog['build_comparison']['default']
    unknown = [name for name in chosen if name not in known]
    if unknown or len(set(chosen)) != len(chosen):
        raise ValueError(f"unknown or repeated workflow: {', '.join(unknown) or 'a repeat'}; --list shows them")
    return [known[name] for name in chosen]


def check_trials(trials):
    if trials < MINIMUM_TRIALS or trials % 2:
        raise ValueError(f'an even number of at least {MINIMUM_TRIALS} trials is needed, so each build goes '
                         'first equally often and the rank test can decide')


def version_one_recipe(recipe, family):
    """Express a staged or observed current recipe in the older build's spelling."""
    old = deepcopy(recipe)
    # In v1 an absent reconstruction group means off or capture-dependent settings.
    # An explicit group has the same defaults as Noise and Detail in v2.
    old.update(reconstruction={}, corrections_enabled=True, repair='camera', color_dq_gain=None)
    if 'highlight_threshold' in old:
        threshold = old.pop('highlight_threshold')
        old['highlight_amount'] = old['highlight_threshold_ev'] = None
        if threshold is not None:
            if not family:
                raise ValueError('manual recovery requires the comparison case family')
            if family.lower() in ('quattro', 'tiger'):
                old['highlight_amount'] = threshold
            elif family.lower() == 'merrill':
                old['highlight_threshold_ev'] = threshold * 4 - 2
    noise = old.pop('noise', {})
    banding = noise.pop('banding', {})
    speckles = noise.pop('speckles', {})
    detail = old.pop('detail', {})
    restoration = detail.pop('restoration', {})
    sharpening = detail.pop('sharpening', {})
    mono = old.setdefault('monochrome', {})
    color = old['reconstruction']

    def move(source, key, target, name):
        if key in source:
            target[name] = source.pop(key)

    move(noise, 'enabled', color, 'noise_enabled')
    move(noise, 'method', old, 'merrill_noise_method')
    move(noise, 'chroma', color, 'chroma')
    move(noise, 'color_luminance', color, 'luminance')
    move(noise, 'monochrome_luminance', mono, 'noise')
    move(noise, 'neutralize_shadows', old, 'neutralize_shadows')
    move(banding, 'row_correction', old, 'row_correction')
    move(banding, 'color_amount', color, 'banding')
    move(banding, 'monochrome_amount', mono, 'banding')
    move(speckles, 'enabled', old, 'despeckle')
    old['merrill_banding'] = banding
    old['merrill_speckles'] = speckles
    move(restoration, 'color_smooth_crisp', color, 'detail')
    move(restoration, 'monochrome_smooth_crisp', old, 'monochrome_smoothness')
    for field, name in [('enabled', 'detail_enabled'), ('texture', 'texture')]:
        if field in restoration:
            color[name] = mono[name] = restoration.pop(field)
    move(sharpening, 'enabled', old, 'sharpening_enabled')
    move(sharpening, 'camera_amount', old, 'sharpen_amount')
    if old.get('sharpen_amount') is not None:
        if not family:
            raise ValueError('manual camera sharpening requires the comparison case family')
        if family.lower() == 'quattro':
            # The app stores f32. Round the authored amount before moving the zero point.
            amount = struct.unpack('f', struct.pack('f', old['sharpen_amount']))[0]
            old['sharpen_amount'] = struct.unpack('f', struct.pack('f', amount - 2))[0]
    universal = sharpening.pop('universal', {})
    move(sharpening, 'method', universal, 'method')
    old.setdefault('photographic', {})['sharpening'] = universal
    if noise or detail or restoration or sharpening:
        raise ValueError('unmatched Noise or Detail settings in build comparison')
    return old


def stage_comparison_recipes(cases, inputs):
    """Both builds get identical disposable folders. Each reads its own sidecar."""
    for case, record in zip(cases, inputs, strict=True):
        source = Path(record['staged_source'])
        settings = version_one_recipe(case['settings'], case.get('family'))
        path = source.parent / 'foveonic' / (source.name + '.foveonic.json')
        path.write_text(json.dumps({'format':'foveonic-editing', 'version':1, 'settings':settings}))
        record['comparison_v1_sha256'] = digest(path)


def comparison_settings(record, photo):
    """Verify the edit on each launch. All resolved fields participate in the workload hash."""
    def includes(actual, expected):
        if isinstance(expected, dict):
            return isinstance(actual, dict) and all(
                key in actual and includes(actual[key], value) for key, value in expected.items())
        if isinstance(expected, list):
            return isinstance(actual, list) and len(actual) == len(expected) and all(
                includes(a, e) for a, e in zip(actual, expected))
        if type(expected) in (float, int):
            return same_numeric(actual, expected)
        return type(actual) is type(expected) and actual == expected

    observed = photo['settings']
    declared = record['settings']
    if 'reconstruction' in observed:
        declared = version_one_recipe(declared, photo['family'])
    if not includes(observed, declared):
        raise ValueError(f"{record['source']}: build did not load the declared settings")
    return observed if 'reconstruction' in observed else version_one_recipe(observed, photo['family'])


def scenario_command(job, binary, cases, directory):
    """One natural Off trial of a workflow, in a background window."""
    command = [sys.executable, str(HERE / 'scenarios.py'), '--binary', str(binary), '--cases', str(cases),
               '--directory', str(directory), '--scenario', job['scenario'], '--count', str(job.get('count', 1)),
               '--quality', job.get('quality', 'quality'), '--mode', 'off', '--trials', '1',
               '--disk-cache-bytes', str(job.get('disk_cache_bytes', 0)),
               '--folder-mode', job.get('folder_mode', 'import'), '--background', '--build-comparison']
    if 'memory_cache_bytes' in job:
        command += ['--memory-cache-bytes', str(job['memory_cache_bytes'])]
    if 'step_timeout' in job:
        command += ['--step-timeout', str(job['step_timeout'])]
    return command


def trial_order(index):
    """Which build goes first in a round: before, after, after, before and so on, so drift during the
    run, and whatever one launch leaves for the next, falls on both builds alike."""
    return ('before', 'after') if index % 2 == 0 else ('after', 'before')


def exact_peak(report):
    """The app's exact whole-process peak in a one-trial report: MiB, and what the host measures."""
    peak = report['trials'][0]['process_peak']
    return peak['bytes'] / MIB, peak['metric']


def warm_up(job, binary, cases, directory):
    """Launch a build once on a workflow and discard the run: the first launch of a new binary pays for
    code signing checks, loading and shader caches, which later trials do not."""
    directory.parent.mkdir(parents=True, exist_ok=True)
    log = directory.with_suffix('.log')
    with log.open('x') as output:
        code = subprocess.run(scenario_command(job, binary, cases, directory), stdout=output,
                              stderr=subprocess.STDOUT).returncode
    if code:
        raise RuntimeError(f"{job['id']}: the warm-up launch failed (status {code}); see {log}")


def run_trial(job, binary, cases, directory, memory):
    """Run one trial and return its report and, for a `memory` trial, its exact peak and metric, or
    fail naming its log. A timing trial must also have valid timing."""
    directory.parent.mkdir(parents=True, exist_ok=True)
    log = directory.with_suffix('.log')
    with log.open('x') as output:
        code = subprocess.run(scenario_command(job, binary, cases, directory), stdout=output,
                              stderr=subprocess.STDOUT).returncode
    report_path = directory / 'regression.json'
    if code or not report_path.is_file():
        raise RuntimeError(f"{job['id']}: the scenario failed (status {code}); see {log}")
    report = json.loads(report_path.read_text())
    if memory:
        return report, exact_peak(report)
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
        # A step stopped while writing must not leave a set that later comparisons cannot read.
        partial = path.with_suffix('.partial')
        partial.write_text(json.dumps({'recorded_epoch': recorded,
                                       'recorded': datetime.datetime.fromtimestamp(recorded).astimezone().isoformat(timespec='seconds'),
                                       'report': report, 'peaks': peaks}) + '\n')
        partial.replace(path)


def measure(job, binaries, cases, directory, trials, kinds, before_rounds, log):
    """Each build's trials of each kind, alternating round by round; the before build only in the first
    `before_rounds` rounds."""
    measured = {(side, kind): [] for side in binaries for kind in kinds}
    for index in range(trials):
        for kind in kinds:
            for side in trial_order(index):
                if side == 'before' and index >= before_rounds:
                    continue
                trial = directory / kind / side / f'trial-{index:02}'
                measured[side, kind].append(run_trial(job, binaries[side], cases, trial, kind == 'memory'))
                log(f"{job['id']}: {side} {kind} trial {index + 1} of {trials} done")
    return measured


def reports(measured, side, kind='timing'):
    return [report for report, _ in measured.get((side, kind), [])]


def peaks(measured, side):
    return [mib for _, (mib, _) in measured.get((side, 'memory'), [])]


def peak_change(before, after):
    return {'metric': PEAK_MEMORY, 'unit': 'MiB', **change(before, after, MEMORY_FLOOR_PERCENT, MEMORY_FLOOR_MIB)}


def drift(entry, measured, memory):
    """How the before build's new trials differ from its cached set beyond the floors, or None when
    they agree."""
    try:
        rows = compare_reports(entry['report'], pooled(reports(measured, 'before')))['actions']
    except ValueError as error:
        return f'another workload: {error}'
    moved = [row['action'] for row in rows if abs(row['trial_median']['delta_ms']) > row['trial_median']['floor_ms']]
    if memory:
        peak = peak_change(entry['peaks'], peaks(measured, 'before'))
        moved += [PEAK_MEMORY] if abs(peak['delta']) > peak['floor'] else []
    return ', '.join(moved) or None


def compare_workflow(job, binaries, cases, directory, trials, kinds, cache_path, cache, log):
    """One workflow's comparison and the before-set to keep, or None when the cached one served."""
    for side, binary in binaries.items():
        warm_up(job, binary, cases, directory / 'warm-up' / side)
    entry = cache and cache.load(cache_path)
    memory = 'memory' in kinds
    if entry:
        log(f"{job['id']}: before build measured {entry['recorded']}, checking it with {DRIFT_TRIALS} new trials")
        measured = measure(job, binaries, cases, directory, trials, kinds, DRIFT_TRIALS, log)
        if moved := drift(entry, measured, memory):
            log(f"{job['id']}: the before build no longer matches its cached set ({moved}); measuring both again")
            entry = None
            directory = directory / 'measured-again'
    if not entry:
        measured = measure(job, binaries, cases, directory, trials, kinds, trials, log)
    before_report = entry['report'] if entry else pooled(reports(measured, 'before'))
    before_peaks = entry['peaks'] if entry else peaks(measured, 'before')
    comparison = compare_reports(before_report, pooled(reports(measured, 'after')))
    workflow = {'workflow': job['id'], 'scenario': job['scenario'], 'actions': comparison['actions'],
                'before_cached': entry['recorded'] if entry else None,
                'workload_key': comparison['workload_key']['sha256'], 'memory': None}
    verdicts = {comparison['verdict']}
    if memory:
        if any(report['workload_key'] != comparison['workload_key']
               for side in binaries for report in reports(measured, side, 'memory')):
            raise ValueError('memory and timing trials have different workload keys')
        _, (_, measures) = measured['after', 'memory'][0]
        workflow['memory'] = {**peak_change(before_peaks, peaks(measured, 'after')), 'measures': measures}
        verdicts.add(workflow['memory']['verdict'])
    workflow['verdict'] = overall(verdicts)
    return workflow, None if entry else (before_report, before_peaks)


def compare_builds(jobs, before, after, cases, directory, trials, cache=None, memory=False, log=print):
    """Measure both builds on each workflow in turn, alternating after one discarded launch each, and
    compare them: their timing, and with `memory` their peak memory in trials of its own. A before-set
    in `cache`, a BeforeCache, stands in for most of the before build's trials once a few new ones agree
    with it. The comparison so far is written to comparison.json in `directory` after each workflow, so
    a failure keeps the finished ones."""
    check_trials(trials)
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
              'memory': ('exact whole-process peak the kernel reports at app exit, in trials of its own'
                         if memory else 'not measured'),
              'verdict': None, 'workflows': [], 'seconds': None,
              'limits': ['A verdict needs the median of per-trial medians to move past fixed floors and the trials '
                         'to be separated by an exact one-sided rank test; it covers these builds on this host only.',
                         f'A cached before-set was measured in an earlier session; {DRIFT_TRIALS} new trials of the '
                         'before build, alternating with these, checked it.']}
    for job in jobs:
        path = cache and cache.path(job, shas['before'], cases_sha256, trials, memory)
        workflow, measured_before = compare_workflow(job, binaries, cases, directory / job['id'], trials, kinds, path,
                                                     cache, log)
        result['workflows'].append(workflow)
        result.update(verdict=overall({row['verdict'] for row in result['workflows']}),
                      seconds=round(time.monotonic() - started, 1))
        (directory / 'comparison.json').write_text(json.dumps(result, indent=2, allow_nan=False) + '\n')
        if cache and measured_before:
            cache.store(path, *measured_before)
    return result


def summary(result):
    """The comparison as text: each workflow's verdict, then a line per action and for peak memory, with
    the floor a change must pass and the chance that unchanged builds' trials would sit this far apart."""
    lines = []
    for workflow in result['workflows']:
        cached = f", before cached {workflow['before_cached']}" if workflow['before_cached'] else ''
        lines.append(f"{workflow['workflow']}: {workflow['verdict']}{cached}")
        rows = [(row['action'], 'ms', {key: row['trial_median'][key + '_ms'] for key in ('before', 'after', 'delta', 'floor')},
                 row['trial_median'], row['verdict']) for row in workflow['actions']]
        if memory := workflow['memory']:
            rows.append((PEAK_MEMORY, memory['unit'], memory, memory, memory['verdict']))
        for name, unit, values, chances, verdict in rows:
            before, delta = values['before'], values['delta']
            percent = f' ({100 * delta / before:+.1f}%)' if before else ''
            chance = chances['chance_slower' if delta >= 0 else 'chance_faster']
            lines.append(f"  {name:<34} {before:9.1f} -> {values['after']:9.1f} {unit:<3} {delta:+8.1f}{percent:<10} "
                         f"floor {values['floor']:6.1f}  p {chance:.4f}  {verdict}")
    lines.append(f"overall: {result['verdict']}")
    return '\n'.join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--before', type=Path, help='the build compared against, such as main or the previous release')
    parser.add_argument('--after', type=Path, help='the build being judged')
    parser.add_argument('--cases', type=Path, help="prepared scenario cases, as prepare_inputs.py writes them")
    parser.add_argument('--directory', type=Path, help='new output directory')
    parser.add_argument('--workflow', action='append', default=[], help="a latency job of the acceptance catalog; "
                        "repeat for more (default: the catalog's build_comparison default)")
    parser.add_argument('--full', action='store_true', help='every latency workflow, as before a release')
    parser.add_argument('--memory', action='store_true', help='also compare exact peak memory, in separate trials')
    parser.add_argument('--trials', type=int, default=DEFAULT_TRIALS, help=f'trials per build (default {DEFAULT_TRIALS})')
    parser.add_argument('--cache', type=Path, help='folder of before-sets to reuse and keep')
    parser.add_argument('--fresh-before', action='store_true', help='measure the before build even when cached')
    parser.add_argument('--list', action='store_true', help='print the selected workflows and exit')
    args = parser.parse_args()
    try:
        jobs = select(load_catalog(), args.workflow, args.full)
        check_trials(args.trials)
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
    return 1 if result['verdict'] == 'regression' else 0


if __name__ == '__main__':
    sys.exit(main())
