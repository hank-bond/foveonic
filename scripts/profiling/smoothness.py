"""Record and compare portable UI hitching, single/multi-edit consistency, and GPU pass sums."""

import argparse
import json
import os
from pathlib import Path
import platform
import subprocess
import sys

from interaction_latency import summarize_distribution, summarize_paint_hitches
from summarize import incomplete_gpu_profile, parse_record, stats


GPU_RATIO_NOTE = ('GPU passes can overlap, so their summed durations can exceed 100% '
                  'of the group wall time measured in a separate Off run.')


HITCHING_CASES = (
    ('merrill-1p-quality', ['merrill-hazy-coast.x3f'], 'quality'),
    ('merrill-1p-speed', ['merrill-hazy-coast.x3f'], 'speed'),
    ('quattro-1p-quality', ['dp2-quattro.x3f'], 'quality'),
    ('mixed-4p-quality', [
        'merrill-hazy-coast.x3f',
        'blue-parking-sign.x3f',
        'dp2-quattro.x3f',
        'sd-quattro.x3f',
    ], 'quality'),
)

GUI_EDIT_CASES = (
    ('merrill-1p-exposure', ['merrill-hazy-coast.x3f'], 'exposure', 'quality'),
    ('merrill-1p-shadows', ['merrill-hazy-coast.x3f'], 'shadows', 'quality'),
    ('merrill-1p-clarity', ['merrill-hazy-coast.x3f'], 'clarity', 'quality'),
    ('merrill-1p-noise', ['merrill-hazy-coast.x3f'], 'noise', 'quality'),
    ('quattro-1p-exposure', ['dp2-quattro.x3f'], 'exposure', 'quality'),
    ('quattro-1p-noise', ['dp2-quattro.x3f'], 'noise', 'quality'),
    ('merrill-4p-exposure', [
        'merrill-hazy-coast.x3f',
        'blue-parking-sign.x3f',
        'low-light-speaker-and-desk.x3f',
        'sunlit-red-flower.x3f',
    ], 'exposure', 'quality'),
    ('mixed-4p-exposure', [
        'merrill-hazy-coast.x3f',
        'blue-parking-sign.x3f',
        'dp2-quattro.x3f',
        'sd-quattro.x3f',
    ], 'exposure', 'quality'),
    ('mixed-8p-exposure', [
        'merrill-hazy-coast.x3f',
        'blue-parking-sign.x3f',
        'low-light-speaker-and-desk.x3f',
        'sunlit-red-flower.x3f',
        'dp2-quattro.x3f',
        'sd-quattro.x3f',
        'dp0-quattro.x3f',
        'sd14.x3f',
    ], 'exposure', 'quality'),
)

HEADLESS_EDIT_CASES = (
    ('merrill-1p-draft-exposure', ['merrill-hazy-coast.x3f'], 'exposure', 'draft', True, []),
    ('merrill-1p-draft-shadows', ['merrill-hazy-coast.x3f'], 'shadows', 'draft', True, []),
    ('merrill-1p-draft-saturation', ['merrill-hazy-coast.x3f'], 'saturation', 'draft', True, []),
    ('merrill-1p-draft-clarity', ['merrill-hazy-coast.x3f'], 'clarity', 'draft', True, []),
    ('merrill-1p-draft-sharpen', ['merrill-hazy-coast.x3f'], 'sharpen', 'draft', True, []),
    ('merrill-1p-draft-wb', ['merrill-hazy-coast.x3f'], 'wb', 'draft', True, []),
    ('merrill-1p-draft-noise', ['merrill-hazy-coast.x3f'], 'noise', 'draft', True, ['--reconstruction']),
    ('merrill-1p-draft-dehaze', ['merrill-hazy-coast.x3f'], 'dehaze', 'draft', True, ['--dehaze', '25']),
    ('quattro-1p-draft-exposure', ['dp2-quattro.x3f'], 'exposure', 'draft', True, []),
    ('quattro-1p-draft-shadows', ['dp2-quattro.x3f'], 'shadows', 'draft', True, []),
    ('quattro-1p-draft-clarity', ['dp2-quattro.x3f'], 'clarity', 'draft', True, []),
    ('quattro-1p-draft-noise', ['dp2-quattro.x3f'], 'noise', 'draft', True, []),
    ('sd14-1p-draft-exposure', ['sd14.x3f'], 'exposure', 'draft', True, []),
    ('merrill-1p-fast-exposure', ['merrill-hazy-coast.x3f'], 'exposure', 'fast', True, []),
    ('merrill-4p-draft-exposure', [
        'merrill-hazy-coast.x3f',
        'blue-parking-sign.x3f',
        'low-light-speaker-and-desk.x3f',
        'sunlit-red-flower.x3f',
    ], 'exposure', 'draft', True, []),
    ('merrill-4p-draft-noise', [
        'merrill-hazy-coast.x3f',
        'blue-parking-sign.x3f',
        'low-light-speaker-and-desk.x3f',
        'sunlit-red-flower.x3f',
    ], 'noise', 'draft', True, ['--reconstruction']),
)


def parse_editing_jsonl(path):
    """Parse profile_editing JSONL into group/photo consistency and GPU pass sums."""
    records = []
    for line in Path(path).read_text().splitlines():
        if not line.strip():
            continue
        parsed = parse_record(json.loads(line))
        if parsed is not None:
            records.append(parsed)
    setup = next((r for r in records if r.get('event') == 'editing_setup'), {})
    photos = [r for r in records if r.get('event') == 'editing_photo' and not r.get('cold')]
    groups = [r for r in records if r.get('event') == 'editing_group']

    # Discard the first measured round as a warm-cache primer when enough repeats exist.
    skip_rounds = 1 if len(groups) >= 5 else 0
    kept_groups = [g for g in groups if g.get('round', 0) >= skip_rounds]
    kept_photos = [p for p in photos if p.get('round', 0) >= skip_rounds]

    group_ms = [g['completed_ms'] for g in kept_groups if g.get('completed_ms') is not None]
    photo_ms = [p['completed_ms'] for p in kept_photos if p.get('completed_ms') is not None]
    gpu_by_round = {}
    gpu_photo_totals = []
    gpu_ratios = []
    kernel_totals = {}
    activity_totals = {
        'dispatches': [],
        'submissions': [],
        'allocations': [],
        'storage_bytes': [],
        'reused_bytes': [],
    }
    incomplete = sum(map(incomplete_gpu_profile, kept_photos))
    for row in kept_photos:
        act = row.get('activity') or {}
        for key in activity_totals:
            if key in act:
                activity_totals[key].append(act[key])
        gpu_passes = (row.get('profile') or {}).get('gpu') or []
        if row['mode'] == 'gpu' and gpu_passes and not incomplete:
            total_gpu = sum(item['milliseconds'] for item in gpu_passes)
            gpu_photo_totals.append(total_gpu)
            round_idx = row.get('round', 0)
            gpu_by_round[round_idx] = gpu_by_round.get(round_idx, 0.0) + total_gpu
            wall = row.get('completed_ms')
            if wall and wall > 0:
                gpu_ratios.append(100.0 * total_gpu / wall)
            for item in gpu_passes:
                stage = item.get('stage', 'unknown')
                kernel_totals[stage] = kernel_totals.get(stage, 0.0) + item['milliseconds']

    gpu_group_totals = [gpu_by_round[r] for r in sorted(gpu_by_round)]
    count_gpu = len(gpu_photo_totals)
    top_kernels = [
        {'stage': stage, 'mean_ms': total / count_gpu}
        for stage, total in sorted(kernel_totals.items(), key=lambda kv: kv[1], reverse=True)[:8]
    ] if count_gpu else []

    def mean_or_none(values):
        return (sum(values) / len(values)) if values else None

    return {
        'adapter': setup.get('adapter'),
        'edit': setup.get('edit'),
        'photo_count': len(setup.get('sources') or []),
        'scale_divisor': setup.get('nominal_scale_divisor'),
        'group_ms': summarize_distribution(group_ms),
        'photo_ms': summarize_distribution(photo_ms),
        'incomplete_gpu_profiles': incomplete,
        'gpu_pass_sum_ms': summarize_distribution(gpu_group_totals) if gpu_group_totals else None,
        'gpu_photo_pass_sum_ms': summarize_distribution(gpu_photo_totals) if gpu_photo_totals else None,
        'gpu_pass_sum_over_photo_wall_pct': stats(gpu_ratios) if gpu_ratios else None,
        'mean_activity': {k: mean_or_none(v) for k, v in activity_totals.items()},
        'top_kernels': top_kernels,
    }


def summarize_gui_warm_edit(regression_json):
    """Extract end-to-end and render-worker edit consistency from a scenarios.py warm-edit run."""
    baseline = []
    worker_max = []
    worker_all = []
    skip_first = 1
    for trial in regression_json.get('trials', []):
        edits = [step for step in trial.get('steps', []) if step.get('action') == 'warm-edit']
        kept = edits[skip_first:] if len(edits) >= 5 else edits
        for step in kept:
            if step.get('baseline_elapsed_ms') is not None:
                baseline.append(step['baseline_elapsed_ms'])
            photo_workers = [
                photo['worker_elapsed_ms']
                for photo in step.get('photos', [])
                if photo.get('worker_elapsed_ms') is not None
            ]
            if photo_workers:
                worker_max.append(max(photo_workers))
                worker_all.extend(photo_workers)
    return {
        'passed': regression_json.get('passed'),
        'timing_valid': regression_json.get('timing_valid'),
        'baseline_elapsed_ms': summarize_distribution(baseline),
        'worker_group_max_ms': summarize_distribution(worker_max),
        'worker_photo_ms': summarize_distribution(worker_all),
    }


def _resolve_sources(source_dir, names):
    resolved = []
    for name in names:
        path = (source_dir / name).resolve()
        if not path.is_file():
            raise FileNotFoundError(f'missing source photograph: {path}')
        resolved.append(path)
    return resolved


def run_gui_scenario(gui_binary, scenario, sources, directory, quality, repeats=5,
                     edit_kind='exposure', trials=1, background=False,
                     max_hitch_ms=None, max_surface_acquire_ms=None, no_monitor=False):
    scenarios_script = Path(__file__).resolve().parent / 'scenarios.py'
    cmd = [
        sys.executable, str(scenarios_script),
        '--binary', str(gui_binary),
        '--directory', str(directory),
        '--scenario', scenario,
        '--quality', quality,
        '--mode', 'off',
        '--trials', str(trials),
        '--repeats', str(repeats),
        '--disk-cache-bytes', '0',
    ]
    if scenario == 'warm-edit' and edit_kind != 'exposure':
        cmd.extend(['--edit-kind', edit_kind])
    if background:
        cmd.append('--background')
    if no_monitor:
        cmd.append('--no-monitor')
    if max_hitch_ms is not None:
        cmd.extend(['--max-hitch-ms', str(max_hitch_ms)])
    if max_surface_acquire_ms is not None:
        cmd.extend(['--max-surface-acquire-ms', str(max_surface_acquire_ms)])
    for source in sources:
        cmd.extend(['--source', str(source)])
    completed = subprocess.run(cmd, capture_output=True, text=True)
    regression_path = directory / 'regression.json'
    if not regression_path.is_file():
        raise RuntimeError(
            f'scenarios.py failed for {scenario} ({completed.returncode}):\n{completed.stderr}\n{completed.stdout}'
        )
    return json.loads(regression_path.read_text()), completed.returncode == 0


def run_headless_case(editing_binary, sources, edit_kind, resolution, reduced,
                      extra_options, directory, repeats):
    directory.mkdir(parents=True, exist_ok=False)
    off_jsonl = directory / 'off.jsonl'
    gpu_jsonl = directory / 'gpu.jsonl'

    def invoke(output_path, mode, count):
        cmd = [
            str(editing_binary), str(output_path),
            '--resolution', resolution,
            '--edit', edit_kind,
            '--repeats', str(count),
            '--mode', mode,
            '--sweep',
        ]
        if reduced:
            cmd.append('--reduced')
        cmd.extend(str(s) for s in sources)
        if extra_options:
            cmd.append('--')
            cmd.extend(extra_options)
        completed = subprocess.run(cmd, capture_output=True, text=True)
        if completed.returncode != 0:
            raise RuntimeError(
                f'profile_editing failed ({completed.returncode}):\n{completed.stderr}\n{completed.stdout}'
            )

    invoke(off_jsonl, 'off', repeats)
    invoke(gpu_jsonl, 'gpu', max(3, min(repeats, 5)))
    off_stats = parse_editing_jsonl(off_jsonl)
    gpu_stats = parse_editing_jsonl(gpu_jsonl)
    off_wall = off_stats['group_ms']['median_ms']
    gpu_pass = gpu_stats['gpu_pass_sum_ms']['median_ms'] if gpu_stats.get('gpu_pass_sum_ms') else None
    pass_ratio = (100.0 * gpu_pass / off_wall) if (off_wall and gpu_pass is not None and off_wall > 0) else None
    return {
        'off': off_stats,
        'gpu': gpu_stats,
        'gpu_pass_sum_over_off_wall_pct': pass_ratio,
    }


def aggregate_hitching_trials(trials):
    """Aggregate per-window hitching across all trials, keeping worst-case tails."""
    if not trials:
        return None
    if len(trials) == 1:
        return trials[0].get('paint_hitches')
    per_trial = [t.get('paint_hitches') for t in trials if t.get('paint_hitches')]
    if not per_trial:
        return None
    window_names = list((per_trial[0].get('windows') or {}).keys())
    merged_windows = {}
    for wname in window_names:
        items = [ph['windows'][wname] for ph in per_trial if wname in (ph.get('windows') or {})]
        if not items:
            continue

        def worst_metric(field, stat):
            vals = [item[field][stat] for item in items if item.get(field, {}).get(stat) is not None]
            return max(vals) if vals else None

        def median_metric(field, stat):
            vals = [item[field][stat] for item in items if item.get(field, {}).get(stat) is not None]
            return summarize_distribution(vals)['median_ms']

        merged_windows[wname] = {
            'kind': items[0].get('kind'),
            'frame_count': sum(item.get('frame_count', 0) for item in items),
            'frame_gap_ms': {
                'median_ms': median_metric('frame_gap_ms', 'median_ms'),
                'p95_ms': worst_metric('frame_gap_ms', 'p95_ms'),
                'p99_ms': worst_metric('frame_gap_ms', 'p99_ms'),
                'p99_9_ms': worst_metric('frame_gap_ms', 'p99_9_ms'),
                'max_ms': worst_metric('frame_gap_ms', 'max_ms'),
            },
            'surface_acquire_ms': {
                'p95_ms': worst_metric('surface_acquire_ms', 'p95_ms'),
                'max_ms': worst_metric('surface_acquire_ms', 'max_ms'),
            },
            'queue_submit_ms': {'max_ms': worst_metric('queue_submit_ms', 'max_ms')},
            'present_ms': {'max_ms': worst_metric('present_ms', 'max_ms')},
            'ui_cpu_ms': {'max_ms': worst_metric('ui_cpu_ms', 'max_ms')},
            'edits_triggered': sum(item.get('edits_triggered') or 0 for item in items),
            'renders_admitted': sum(item.get('renders_admitted') or 0 for item in items),
            'dropped_frames': sum(item.get('dropped_frames') or 0 for item in items),
            'hitch_count': sum(item.get('hitch_count') or 0 for item in items),
        }
    return {
        'trial_count': len(per_trial),
        'outcome': 'complete' if all(ph.get('outcome') == 'complete' for ph in per_trial) else 'incomplete',
        'windows': merged_windows,
        'trials': per_trial,
    }


def _fmt(value, digits=1, suffix=''):
    if value is None:
        return '—'
    return f'{value:.{digits}f}{suffix}'


def format_report(report):
    lines = []
    hw = report.get('hardware') or {}
    lines.append(f"Hardware: {hw.get('system')} {hw.get('machine')} ({hw.get('logical_cpus')} CPUs)")
    lines.append('')

    hitching = report.get('hitching') or {}
    if hitching:
        lines.append('## UI Hitching (Portable PaintTiming)')
        lines.append('| Case | Window | Kind | Frames | Gap med / p95 / p99 / p99.9 / max (ms) | Acquire p95 / max (ms) | Submit max (ms) | Present max (ms) | CPU max (ms) | Edits / Admitted | Dropped | Hitches |')
        lines.append('| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |')
        for label, entry in hitching.items():
            ph = entry.get('paint_hitches') or {}
            for wname, win in (ph.get('windows') or {}).items():
                g = win['frame_gap_ms']
                a = win['surface_acquire_ms']
                s = win['queue_submit_ms']
                p = win['present_ms']
                c = win['ui_cpu_ms']
                lines.append(
                    f"| {label} | {wname} | {win.get('kind')} | {win.get('frame_count', 0)} | "
                    f"{_fmt(g['median_ms'])} / {_fmt(g['p95_ms'])} / {_fmt(g.get('p99_ms'))} / "
                    f"{_fmt(g.get('p99_9_ms'))} / {_fmt(g['max_ms'])} | "
                    f"{_fmt(a['p95_ms'])} / {_fmt(a['max_ms'])} | "
                    f"{_fmt(s['max_ms'])} | {_fmt(p['max_ms'])} | {_fmt(c['max_ms'])} | "
                    f"{win.get('edits_triggered', 0)} / {win.get('renders_admitted', 0)} | "
                    f"{win.get('dropped_frames', 0)} | {win.get('hitch_count', 0)} |"
                )
        lines.append('')

    gui_edits = report.get('gui_edits') or {}
    if gui_edits:
        lines.append('## GUI Warm Edits (End-to-End vs Slowest Photo Worker)')
        lines.append('| Case | Baseline med / p95 / max (ms) | Worker Photo Max med / p95 / max (ms) | Worker IQR (ms) | Worker <=8.3ms |')
        lines.append('| --- | ---: | ---: | ---: | ---: |')
        for label, entry in gui_edits.items():
            b = entry['baseline_elapsed_ms']
            w = entry['worker_group_max_ms']
            lines.append(
                f"| {label} | {_fmt(b['median_ms'])} / {_fmt(b['p95_ms'])} / {_fmt(b['max_ms'])} | "
                f"{_fmt(w['median_ms'])} / {_fmt(w['p95_ms'])} / {_fmt(w['max_ms'])} | "
                f"{_fmt(w['iqr_ms'])} | {_fmt(w['within_120hz_pct'], 0, '%')} |"
            )
        lines.append('')

    headless = report.get('headless_edits') or {}
    if headless:
        lines.extend(['## Headless slider timings', '', GPU_RATIO_NOTE, ''])
        lines.append('| Case | Off Group med / p95 / max (ms) | Off IQR (ms) | <=8.3ms | Group GPU pass sum (ms) | GPU pass sum / Off wall | Per-Photo Reused / Storage (MiB) |')
        lines.append('| --- | ---: | ---: | ---: | ---: | ---: | ---: |')
        for label, entry in headless.items():
            off = entry['off']
            g = off['group_ms']
            gpu_sum = (entry['gpu'].get('gpu_pass_sum_ms') or {}).get('median_ms')
            ratio = entry.get('gpu_pass_sum_over_off_wall_pct')
            act = off.get('mean_activity') or {}
            reused = (act.get('reused_bytes') or 0) / (1024 * 1024)
            storage = (act.get('storage_bytes') or 0) / (1024 * 1024)
            lines.append(
                f"| {label} | {_fmt(g['median_ms'])} / {_fmt(g['p95_ms'])} / {_fmt(g['max_ms'])} | "
                f"{_fmt(g['iqr_ms'])} | {_fmt(g['within_120hz_pct'], 0, '%')} | "
                f"{_fmt(gpu_sum)} | {_fmt(ratio, 1, '%')} | {reused:.1f} / {storage:.1f} |"
            )
        lines.append('')
    return '\n'.join(lines)


def format_comparison(before, after):
    lines = []
    bh = before.get('hitching') or {}
    ah = after.get('hitching') or {}
    shared_h = [k for k in bh if k in ah]
    if shared_h:
        lines.append('## Hitching Comparison (Before -> After)')
        lines.append('| Case | Window | Max Gap (ms) | Max Acquire (ms) | Hitches |')
        lines.append('| --- | --- | ---: | ---: | ---: |')
        for label in shared_h:
            bwins = (bh[label].get('paint_hitches') or {}).get('windows') or {}
            awins = (ah[label].get('paint_hitches') or {}).get('windows') or {}
            for wname in bwins:
                if wname not in awins:
                    continue
                bw, aw = bwins[wname], awins[wname]
                lines.append(
                    f"| {label} | {wname} | "
                    f"{_fmt(bw['frame_gap_ms']['max_ms'])} -> {_fmt(aw['frame_gap_ms']['max_ms'])} | "
                    f"{_fmt(bw['surface_acquire_ms']['max_ms'])} -> {_fmt(aw['surface_acquire_ms']['max_ms'])} | "
                    f"{bw['hitch_count']} -> {aw['hitch_count']} |"
                )
        lines.append('')

    bg = before.get('gui_edits') or {}
    ag = after.get('gui_edits') or {}
    shared_g = [k for k in bg if k in ag]
    if shared_g:
        lines.append('## GUI Warm Edits Comparison (Before -> After)')
        lines.append('| Case | Baseline med (ms) | Worker med (ms) | Worker p95 (ms) |')
        lines.append('| --- | ---: | ---: | ---: |')
        for label in shared_g:
            b, a = bg[label], ag[label]
            lines.append(
                f"| {label} | {_fmt(b['baseline_elapsed_ms']['median_ms'])} -> {_fmt(a['baseline_elapsed_ms']['median_ms'])} | "
                f"{_fmt(b['worker_group_max_ms']['median_ms'])} -> {_fmt(a['worker_group_max_ms']['median_ms'])} | "
                f"{_fmt(b['worker_group_max_ms']['p95_ms'])} -> {_fmt(a['worker_group_max_ms']['p95_ms'])} |"
            )
        lines.append('')

    be = before.get('headless_edits') or {}
    ae = after.get('headless_edits') or {}
    shared_e = [k for k in be if k in ae]
    if shared_e:
        lines.extend(['## Headless Slider Comparison (Before -> After)', '', GPU_RATIO_NOTE, ''])
        lines.append('| Case | Off med (ms) | Off p95 (ms) | GPU pass sum / Off wall |')
        lines.append('| --- | ---: | ---: | ---: |')
        for label in shared_e:
            b, a = be[label], ae[label]
            bm = b['off']['group_ms']['median_ms']
            am = a['off']['group_ms']['median_ms']
            delta = f' ({(am - bm) / bm * 100:+.1f}%)' if bm and am is not None else ''
            lines.append(
                f"| {label} | {_fmt(bm)} -> {_fmt(am)}{delta} | "
                f"{_fmt(b['off']['group_ms']['p95_ms'])} -> {_fmt(a['off']['group_ms']['p95_ms'])} | "
                f"{_fmt(b.get('gpu_pass_sum_over_off_wall_pct'), 1, '%')} -> {_fmt(a.get('gpu_pass_sum_over_off_wall_pct'), 1, '%')} |"
            )
        lines.append('')
    return '\n'.join(lines)


def cmd_record(args):
    directory = args.directory.resolve()
    directory.mkdir(parents=True, exist_ok=False)
    source_dir = args.source_dir.resolve(strict=True)
    report = {
        'schema_version': 1,
        'suite': args.suite,
        'hardware': {
            'system': platform.system(),
            'release': platform.release(),
            'machine': platform.machine(),
            'logical_cpus': os.cpu_count(),
        },
        'hitching': {},
        'gui_edits': {},
        'headless_edits': {},
        'passed': True,
    }

    if args.suite in ('all', 'hitching'):
        if not args.gui_binary:
            raise ValueError('--gui-binary is required for hitching suite')
        gui_binary = args.gui_binary.resolve(strict=True)
        for label, names, quality in HITCHING_CASES:
            if args.filter and args.filter not in label:
                continue
            sources = _resolve_sources(source_dir, names)
            regression, ok = run_gui_scenario(
                gui_binary, 'smoothness', sources, directory / 'hitching' / label,
                quality, repeats=1, trials=args.trials, background=args.background,
                max_hitch_ms=args.max_hitch_ms,
                max_surface_acquire_ms=args.max_surface_acquire_ms,
                no_monitor=args.no_monitor,
            )
            report['hitching'][label] = {
                'passed': ok and regression.get('passed', False),
                'timing_valid': regression.get('timing_valid'),
                'paint_hitches': aggregate_hitching_trials(regression.get('trials') or []),
            }
            report['passed'] = report['passed'] and report['hitching'][label]['passed']

    if args.suite in ('all', 'edits', 'gui-edits'):
        if not args.gui_binary:
            raise ValueError('--gui-binary is required for gui-edits suite')
        gui_binary = args.gui_binary.resolve(strict=True)
        for label, names, edit_kind, quality in GUI_EDIT_CASES:
            if args.filter and args.filter not in label:
                continue
            sources = _resolve_sources(source_dir, names)
            regression, ok = run_gui_scenario(
                gui_binary, 'warm-edit', sources, directory / 'gui-edits' / label,
                quality, repeats=args.repeats, edit_kind=edit_kind,
                trials=args.trials, background=args.background, no_monitor=args.no_monitor,
            )
            summary = summarize_gui_warm_edit(regression)
            summary['passed'] = bool(ok and summary['passed'])
            report['gui_edits'][label] = summary
            report['passed'] = report['passed'] and summary['passed']

    if args.suite in ('all', 'edits', 'headless'):
        if not args.editing_binary:
            raise ValueError('--editing-binary is required for headless suite')
        editing_binary = args.editing_binary.resolve(strict=True)
        for label, names, edit_kind, resolution, reduced, extra in HEADLESS_EDIT_CASES:
            if args.filter and args.filter not in label:
                continue
            sources = _resolve_sources(source_dir, names)
            report['headless_edits'][label] = run_headless_case(
                editing_binary, sources, edit_kind, resolution, reduced, extra,
                directory / 'headless' / label, args.repeats,
            )

    if not (report['hitching'] or report['gui_edits'] or report['headless_edits']):
        raise ValueError(f'no cases matched suite={args.suite!r} filter={args.filter!r}')
    (directory / 'smoothness-report.json').write_text(json.dumps(report, indent=2) + '\n')
    print(format_report(report))
    if not report['passed']:
        raise SystemExit(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)

    rec = sub.add_parser('record')
    rec.add_argument('--gui-binary', type=Path)
    rec.add_argument('--editing-binary', type=Path)
    rec.add_argument('--source-dir', type=Path, required=True)
    rec.add_argument('--directory', type=Path, required=True)
    rec.add_argument('--suite', choices=['all', 'hitching', 'edits', 'gui-edits', 'headless'], default='all')
    rec.add_argument('--filter', help='substring filter on case labels')
    rec.add_argument('--trials', type=int, default=1)
    rec.add_argument('--repeats', type=int, default=12)
    rec.add_argument('--background', action='store_true')
    rec.add_argument('--no-monitor', action='store_true')
    rec.add_argument('--max-hitch-ms', type=float)
    rec.add_argument('--max-surface-acquire-ms', type=float)

    rep = sub.add_parser('report')
    rep.add_argument('directory', type=Path)

    cmp = sub.add_parser('compare')
    cmp.add_argument('before', type=Path)
    cmp.add_argument('after', type=Path)

    args = parser.parse_args()
    if args.command == 'record':
        cmd_record(args)
    elif args.command == 'report':
        data = json.loads((args.directory / 'smoothness-report.json').read_text())
        print(format_report(data))
    elif args.command == 'compare':
        before = json.loads((args.before / 'smoothness-report.json').read_text())
        after = json.loads((args.after / 'smoothness-report.json').read_text())
        print(format_comparison(before, after))


if __name__ == '__main__':
    main()
