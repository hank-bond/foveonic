"""Describe comparable application workloads and summarize observed UI timing."""

import argparse
import hashlib
import json
import math
from pathlib import Path


def _positive_number(value):
    return type(value) in (int, float) and math.isfinite(value) and value > 0


def geometry_identity(native_result):
    """Return complete positive geometry, or None when timing identity is incomplete."""
    if not isinstance(native_result, dict):
        return None
    geometry = {}
    for key in ('window_points', 'viewport_points'):
        value = native_result.get(key)
        if not isinstance(value, list) or len(value) != 2 or not all(map(_positive_number, value)):
            return None
        geometry[key] = value[:]
    scale = native_result.get('pixels_per_point')
    if not _positive_number(scale):
        return None
    geometry['pixels_per_point'] = scale
    return geometry


def _distribution(sample_count, gaps):
    ordered = sorted(gaps)
    return {'sample_count': sample_count, 'gap_count': len(gaps),
            'max_ms': ordered[-1] if ordered else None,
            'p95_ms': ordered[math.ceil(len(ordered) * 0.95) - 1] if ordered else None}


def _percentile(ordered, fraction):
    if not ordered:
        return None
    index = max(0, min(len(ordered) - 1, math.ceil(len(ordered) * fraction) - 1))
    return ordered[index]


def _median(ordered):
    if not ordered:
        return None
    mid = len(ordered) // 2
    if len(ordered) % 2:
        return ordered[mid]
    return (ordered[mid - 1] + ordered[mid]) / 2.0


def summarize_distribution(values):
    """Return median, tail, and spread metrics for a sequence of millisecond samples."""
    clean = sorted(v for v in values if type(v) in (int, float) and math.isfinite(v) and v >= 0)
    if not clean:
        return {'count': 0, 'min_ms': None, 'median_ms': None, 'p75_ms': None,
                'p95_ms': None, 'p99_ms': None, 'p99_9_ms': None, 'max_ms': None, 'iqr_ms': None,
                'stddev_ms': None, 'p95_to_median': None, 'max_to_median': None,
                'within_120hz_pct': None, 'within_60hz_pct': None}
    med = _median(clean)
    p25 = _percentile(clean, 0.25)
    p75 = _percentile(clean, 0.75)
    p95 = _percentile(clean, 0.95)
    p99 = _percentile(clean, 0.99)
    mean = sum(clean) / len(clean)
    variance = sum((v - mean) ** 2 for v in clean) / len(clean)
    within_120 = 100.0 * sum(v <= 8.333 for v in clean) / len(clean)
    within_60 = 100.0 * sum(v <= 16.667 for v in clean) / len(clean)
    return {
        'count': len(clean),
        'min_ms': clean[0],
        'median_ms': med,
        'p75_ms': p75,
        'p95_ms': p95,
        'p99_ms': p99,
        'p99_9_ms': _percentile(clean, 0.999),
        'max_ms': clean[-1],
        'iqr_ms': p75 - p25,
        'stddev_ms': math.sqrt(variance),
        'p95_to_median': (p95 / med) if med and med > 0 else None,
        'max_to_median': (clean[-1] / med) if med and med > 0 else None,
        'within_120hz_pct': within_120,
        'within_60hz_pct': within_60,
    }


def _collect_paint_frames(paint_stages, ui_samples=None):
    """Pair SurfaceAcquire, QueueSubmit, and Present samples per egui pass."""
    # `frame.info().cpu_usage` reports the previous pass's CPU time, so pair
    # sample i's `previous_cpu_ms` with sample i - 1's `pass`.
    cpu_by_pass = {}
    previous_pass = None
    for sample in ui_samples or ():
        pass_nr = sample.get('pass')
        prev_cpu = sample.get('previous_cpu_ms')
        if (previous_pass is not None and type(prev_cpu) in (int, float)
                and math.isfinite(prev_cpu) and prev_cpu >= 0):
            cpu_by_pass[previous_pass] = prev_cpu
        if type(pass_nr) is int:
            previous_pass = pass_nr
        else:
            previous_pass = None

    by_viewport = {}
    for row in paint_stages or ():
        stage = row.get('stage')
        pass_nr = row.get('pass')
        viewport = row.get('viewport', 0)
        start_ms = row.get('start_ms')
        end_ms = row.get('end_ms')
        duration_ms = row.get('duration_ms')
        if (stage not in ('surface_acquire', 'queue_submit', 'present')
                or type(pass_nr) is not int
                or type(start_ms) not in (int, float) or not math.isfinite(start_ms)
                or type(end_ms) not in (int, float) or not math.isfinite(end_ms)
                or type(duration_ms) not in (int, float) or not math.isfinite(duration_ms)):
            continue
        frame = by_viewport.setdefault(viewport, {}).setdefault(pass_nr, {'pass': pass_nr})
        frame[f'{stage}_ms'] = duration_ms
        if stage == 'present':
            frame['present_start_ms'] = start_ms
            frame['present_end_ms'] = end_ms
        elif stage == 'surface_acquire':
            frame['acquire_start_ms'] = start_ms

    if not by_viewport:
        return []
    primary = max(by_viewport.values(), key=len)
    frames = [frame for frame in primary.values() if 'present_end_ms' in frame]
    frames.sort(key=lambda item: (item['present_end_ms'], item['pass']))
    previous_end = None
    for frame in frames:
        if previous_end is not None and frame['present_end_ms'] >= previous_end:
            frame['frame_gap_ms'] = frame['present_end_ms'] - previous_end
        else:
            frame['frame_gap_ms'] = None
        previous_end = frame['present_end_ms']
        if frame['pass'] in cpu_by_pass:
            frame['ui_cpu_ms'] = cpu_by_pass[frame['pass']]
    return frames


def _summarize_window_frames(frames, control_frame_ms, control_p95_gap_ms, control_p95_acquire_ms):
    gaps = [f['frame_gap_ms'] for f in frames if f.get('frame_gap_ms') is not None]
    acquires = [f['surface_acquire_ms'] for f in frames if 'surface_acquire_ms' in f]
    submits = [f['queue_submit_ms'] for f in frames if 'queue_submit_ms' in f]
    presents = [f['present_ms'] for f in frames if 'present_ms' in f]
    cpus = [f['ui_cpu_ms'] for f in frames if 'ui_cpu_ms' in f]
    gap_stats = summarize_distribution(gaps)
    acquire_stats = summarize_distribution(acquires)
    submit_stats = summarize_distribution(submits)
    present_stats = summarize_distribution(presents)
    cpu_stats = summarize_distribution(cpus)

    drop_threshold = (1.5 * control_frame_ms) if control_frame_ms else None
    hitch_threshold = max(2.0 * control_frame_ms, control_frame_ms + 12.0) if control_frame_ms else None
    dropped = sum(g > drop_threshold for g in gaps) if drop_threshold is not None else 0
    hitches = sum(g > hitch_threshold for g in gaps) if hitch_threshold is not None else 0
    worst = sorted(
        (f for f in frames if f.get('frame_gap_ms') is not None),
        key=lambda f: f['frame_gap_ms'],
        reverse=True,
    )[:5]
    worst_summary = [{
        'pass': f['pass'],
        'elapsed_ms': f['present_end_ms'],
        'frame_gap_ms': f['frame_gap_ms'],
        'surface_acquire_ms': f.get('surface_acquire_ms'),
        'queue_submit_ms': f.get('queue_submit_ms'),
        'present_ms': f.get('present_ms'),
        'ui_cpu_ms': f.get('ui_cpu_ms'),
    } for f in worst]
    max_gap = gap_stats['max_ms']
    max_acquire = acquire_stats['max_ms']
    return {
        'frame_count': len(frames),
        'frame_gap_ms': gap_stats,
        'surface_acquire_ms': acquire_stats,
        'queue_submit_ms': submit_stats,
        'present_ms': present_stats,
        'ui_cpu_ms': cpu_stats,
        'drop_threshold_ms': drop_threshold,
        'hitch_threshold_ms': hitch_threshold,
        'dropped_frames': dropped,
        'hitch_count': hitches,
        'max_stall_over_control_ms': (
            max_gap - control_p95_gap_ms
            if max_gap is not None and control_p95_gap_ms is not None
            else None
        ),
        'max_acquire_over_control_ms': (
            max_acquire - control_p95_acquire_ms
            if max_acquire is not None and control_p95_acquire_ms is not None
            else None
        ),
        'worst_frames': worst_summary,
    }


def summarize_paint_hitches(
    paint_stages,
    smoothness=None,
    ui_samples=None,
    max_hitch_ms=None,
    max_surface_acquire_ms=None,
):
    """Summarize portable GPU/UI presentation pacing and hitching from PaintTiming."""
    for name, value in (('max_hitch_ms', max_hitch_ms), ('max_surface_acquire_ms', max_surface_acquire_ms)):
        if value is not None and not _positive_number(value):
            raise ValueError(f'{name} must be finite and positive')

    frames = _collect_paint_frames(paint_stages, ui_samples)
    raw_windows = (smoothness or {}).get('windows') or []

    def window_frames(win):
        start_ms = win.get('start_ms')
        end_ms = win.get('end_ms')
        if type(start_ms) not in (int, float) or type(end_ms) not in (int, float):
            return []
        # Include every frame whose acquire began inside the motion window so a
        # stall starting near end_ms and finishing afterward is still captured.
        selected = [
            f for f in frames
            if start_ms <= f.get('acquire_start_ms', f['present_end_ms']) <= end_ms
        ]
        # Recompute gaps strictly inside the window so setup idle gaps do not leak in.
        out = []
        previous = None
        for frame in selected:
            copy = dict(frame)
            copy['frame_gap_ms'] = (
                frame['present_end_ms'] - previous
                if previous is not None and frame['present_end_ms'] >= previous
                else None
            )
            previous = frame['present_end_ms']
            out.append(copy)
        return out

    control_gaps = []
    control_acquires = []
    for win in raw_windows:
        if win.get('kind') == 'control':
            wframes = window_frames(win)
            control_gaps.extend(f['frame_gap_ms'] for f in wframes if f.get('frame_gap_ms') is not None)
            control_acquires.extend(f['surface_acquire_ms'] for f in wframes if 'surface_acquire_ms' in f)

    if not control_gaps:
        control_gaps = [f['frame_gap_ms'] for f in frames if f.get('frame_gap_ms') is not None]
        control_acquires = [f['surface_acquire_ms'] for f in frames if 'surface_acquire_ms' in f]

    control_gap_stats = summarize_distribution(control_gaps)
    control_acquire_stats = summarize_distribution(control_acquires)
    control_frame_ms = control_gap_stats['median_ms']
    control_p95_gap_ms = control_gap_stats['p95_ms']
    control_p95_acquire_ms = control_acquire_stats['p95_ms']

    windows = {}
    for win in raw_windows:
        name = win.get('name')
        if not isinstance(name, str) or not name:
            continue
        summary = _summarize_window_frames(
            window_frames(win), control_frame_ms, control_p95_gap_ms, control_p95_acquire_ms
        )
        summary.update(
            kind=win.get('kind'),
            duration_ms=win.get('duration_ms'),
            motion_samples=win.get('motion_samples'),
            edits_triggered=win.get('edits_triggered'),
            renders_admitted=win.get('renders_admitted'),
        )
        windows[name] = summary

    overall = _summarize_window_frames(frames, control_frame_ms, control_p95_gap_ms, control_p95_acquire_ms)
    compute_windows = [w for w in windows.values() if w.get('kind') == 'compute']
    checked_windows = compute_windows if smoothness is not None else [overall]
    smoothness_done = smoothness is None or (
        smoothness.get('phase') == 'Done'
        and bool(raw_windows)
        and len(windows) == len(raw_windows)
        and bool(compute_windows)
    )
    complete = (
        bool(frames)
        and smoothness_done
        and all(w['frame_count'] >= 2 for w in windows.values())
    )

    assertions = []
    if max_hitch_ms is not None:
        observed = [w['frame_gap_ms']['max_ms'] for w in checked_windows if w['frame_gap_ms']['max_ms'] is not None]
        actual = max(observed) if observed else None
        outcome = 'unverified' if not complete or actual is None else ('passed' if actual <= max_hitch_ms else 'failed')
        assertions.append({'name': 'max_hitch_ms', 'expected': max_hitch_ms, 'actual': actual, 'outcome': outcome})
    if max_surface_acquire_ms is not None:
        observed = [w['surface_acquire_ms']['max_ms'] for w in checked_windows if w['surface_acquire_ms']['max_ms'] is not None]
        actual = max(observed) if observed else None
        outcome = 'unverified' if not complete or actual is None else ('passed' if actual <= max_surface_acquire_ms else 'failed')
        assertions.append({'name': 'max_surface_acquire_ms', 'expected': max_surface_acquire_ms, 'actual': actual, 'outcome': outcome})

    return {
        'control_frame_ms': control_frame_ms,
        'control_p95_gap_ms': control_p95_gap_ms,
        'control_p95_acquire_ms': control_p95_acquire_ms,
        'overall': overall,
        'windows': windows,
        'outcome': 'complete' if complete else 'incomplete',
        'assertions': assertions,
    }


def _quantiles(values, **fractions):
    ordered = sorted(values)
    return {name: _percentile(ordered, fraction) for name, fraction in fractions.items()}


# Settings are single precision, so photos given the same change can differ in
# the last bits of their requested values.
SAME_CHANGE = 1e-4


# A gesture frame interval longer than this multiple of the drag's median
# interval counts as long; while the UI keeps up, the median is one refresh.
LONG_FRAME_RATIO = 1.5


def _same(a, b):
    return a is not None and b is not None and abs(a - b) <= SAME_CHANGE


def _gesture(frames):
    """Return the indices of the press frame and the release frame, or None."""
    controls = [frame.get('control') for frame in frames]
    press = next((index for index, control in enumerate(controls)
                  if control and control.get('pointer_down')), None)
    if press is None:
        return None
    release = next((index for index in range(press, len(frames))
                    if controls[index] and not controls[index].get('pointer_down')), None)
    return None if release is None else (press, release)


def drag_measurements(drag):
    """Return one slider drag's raw timings in milliseconds.

    Gesture frame intervals run from the press to the release, where every frame
    carries scripted input, so idle repaint pacing outside the gesture is not
    counted. Input-to-update latency runs from the latest frame on which a
    photo's setting took a value to the frame that first shows a render of it.
    The update window spans the frames on which the render worker was busy plus
    the next frame, which shows the last delivery. A photo updates when its
    shown render task changes.
    """
    frames, initial = drag['frames'], drag['initial']
    if not frames:
        raise ValueError('slider drag evidence has no frames')
    times = [frame['time_seconds'] * 1000 for frame in frames]
    gesture = _gesture(frames)
    gesture_times = [] if gesture is None else times[gesture[0]:gesture[1] + 1]
    busy = [index for index, frame in enumerate(frames) if frame['worker_busy']]
    first, last = (busy[0], min(busy[-1] + 1, len(frames) - 1)) if busy else (0, 0)
    updates = [[] for _ in initial]
    deliveries = []
    latencies = []
    shown = [rendered and rendered['task'] for rendered in frames[first]['rendered']]
    for index in range(first + 1, last + 1):
        for photo, rendered in enumerate(frames[index]['rendered']):
            if rendered is not None and rendered['task'] != shown[photo]:
                updates[photo].append(times[index])
                value = rendered['requested_value']
                deliveries.append(None if value is None else value - initial[photo])
                entered = next((i for i in range(index, -1, -1)
                                if _same(frames[i]['values'][photo], value)
                                and (i == 0 or not _same(frames[i - 1]['values'][photo], value))), None)
                if entered is not None and entered > 0:
                    latencies.append(times[index] - times[entered])
            shown[photo] = rendered and rendered['task']
    release_to_final = None
    if gesture is not None and any(updates):
        release_to_final = max(0, max(photo[-1] for photo in updates if photo) - times[gesture[1]])
    return {'updates': updates, 'deliveries': deliveries, 'window_ms': times[last] - times[first],
            'gesture_frame_intervals_ms': [b - a for a, b in zip(gesture_times, gesture_times[1:])],
            'input_to_update_ms': latencies, 'release_to_final_update_ms': release_to_final}


def _long_frames(intervals):
    if not intervals:
        return 0
    median = _median(sorted(intervals))
    return sum(interval > LONG_FRAME_RATIO * median for interval in intervals)


def _mean(values):
    return sum(values) / len(values) if values else None


def _timings(measured):
    """Summarize the timing lists of one or more drags' measurements."""
    intervals = [v for m in measured for v in m['gesture_frame_intervals_ms']]
    latencies = [v for m in measured for v in m['input_to_update_ms']]
    finals = [m['release_to_final_update_ms'] for m in measured if m['release_to_final_update_ms'] is not None]
    gaps = [b - a for m in measured for photo in m['updates'] for a, b in zip(photo, photo[1:])]
    return {'update_gap_ms': {'mean': _mean(gaps), **_quantiles(gaps, p50=0.5, p90=0.9, p99=0.99, max=1.0)},
            'gesture_frame_interval_ms': _quantiles(intervals, p50=0.5, p99=0.99, max=1.0),
            'gesture_frames': len(intervals),
            # Per drag, so a slower drag does not move the others' typical frame.
            'gesture_long_frames': sum(_long_frames(m['gesture_frame_intervals_ms']) for m in measured),
            'input_to_update_ms': {'mean': _mean(latencies), **_quantiles(latencies, p50=0.5, p90=0.9, max=1.0)},
            'release_to_final_update_ms': _quantiles(finals, p50=0.5, max=1.0)}


def summarize_slider_drag(drag):
    """Summarize image delivery cadence and gesture responsiveness of one slider drag.

    Consecutive deliveries showing the same change from the starting value form
    one round. Frame times are UI updates, not screen presentation.
    """
    measured = drag_measurements(drag)
    initial, updates, deliveries = drag['initial'], measured['updates'], measured['deliveries']
    rounds = sum(1 for previous, change in zip([None, *deliveries], deliveries)
                 if previous is None or change is None or abs(change - previous) > SAME_CHANGE)
    return {'photos': len(initial), 'direction': drag['direction'],
            'window_ms': measured['window_ms'], 'rounds': rounds,
            'updates_per_photo': sum(map(len, updates)) / len(initial) if initial else None,
            **_timings([measured])}


def pool_slider_drags(drags):
    """Pool raw timings of several drags into one comparable summary."""
    return {'drags': len(drags), **_timings([drag_measurements(drag) for drag in drags])}


def summarize_ui_ticks(samples, max_ui_gap_ms=None):
    """Summarize consecutive gaps during the active measurement window.

    Ticks describe UI update cadence, not physical input or screen presentation.
    """
    if max_ui_gap_ms is not None and not _positive_number(max_ui_gap_ms):
        raise ValueError('max_ui_gap_ms must be finite and positive')
    actions = {}
    all_gaps = []
    previous = None
    invalid_count = 0
    for sample in samples:
        elapsed = sample.get('elapsed_ms')
        action = sample.get('action')
        if (type(elapsed) not in (int, float) or not math.isfinite(elapsed) or elapsed < 0
                or not isinstance(action, str) or not action
                or type(sample.get('worker_busy')) is not bool):
            invalid_count += 1
            previous = None
            continue
        entry = actions.setdefault(action, {'count': 0, 'gaps': []})
        entry['count'] += 1
        if previous is not None:
            previous_elapsed, previous_action = previous
            if elapsed < previous_elapsed:
                invalid_count += 1
            else:
                gap = elapsed - previous_elapsed
                actions[previous_action]['gaps'].append(gap)
                all_gaps.append(gap)
        previous = (elapsed, action)
    summaries = {action: _distribution(entry['count'], entry['gaps'])
                 for action, entry in actions.items()}
    overall = _distribution(sum(entry['count'] for entry in actions.values()), all_gaps)
    complete = bool(summaries) and all(row['gap_count'] for row in summaries.values()) and not invalid_count
    assertion = None
    if max_ui_gap_ms is not None:
        actual = overall['max_ms']
        outcome = ('unverified' if not complete else
                   'passed' if actual <= max_ui_gap_ms else 'failed')
        assertion = {'name': 'max_ui_gap_ms', 'expected': max_ui_gap_ms,
                     'actual': actual, 'outcome': outcome}
    return {'overall': overall, 'actions': summaries, 'invalid_count': invalid_count,
            'outcome': 'complete' if complete else 'incomplete', 'assertion': assertion}


def value_hash(value):
    return hashlib.sha256(json.dumps(value,sort_keys=True,separators=(',',':'),allow_nan=False).encode()).hexdigest()

# The per-family cache toggles are left out: their saved shape differs between application versions.
# So are the read-ahead counts, which earlier versions save and later ones do not have.
COMPARED_DISK_CACHE_FIELDS = ('enabled', 'max_bytes')


def matched_workload(manifest, native_result, read_settings=lambda record, photo: photo['settings']):
    """Fingerprint stable work, excluding staged paths, revisions and build identity."""
    initial=next((step for step in native_result['steps'] if step['action']=='initial-selection'),{})
    current={photo['source']:photo for photo in initial.get('photos',[])}
    inputs=[]
    for record in manifest['inputs']:
        photo=current.get(record['staged_source'])
        inputs.append({'sha256':record['sha256'],'declared_settings_sha256':value_hash(record['settings']),
                       'first_current_settings_sha256':None if photo is None else value_hash(read_settings(record, photo)),
                       'first_current_scale':None if photo is None else photo['scale_divisor'],
                       'first_current_processing_quality':None if photo is None else photo.get('processing_quality')})
    scenario=manifest['scenario']
    disk=native_result.get('disk_cache')
    expected=scenario['disk_cache_bytes']
    expected_memory=scenario['pressure_bytes'] if scenario['name'] in ('memory-pressure','selection-pressure') else scenario['memory_cache_bytes']
    cache_policy_matches=(isinstance(disk,dict) and disk.get('max_bytes')==expected
                          and disk.get('enabled') is (expected>0)
                          and native_result.get('memory_cache_bytes')==expected_memory)
    geometry = geometry_identity(native_result.get('geometry', {}))
    step_geometry = [{'action':step['action'], 'geometry':geometry_identity(step.get('geometry', {}))}
                     for step in native_result['steps']]
    geometry_complete = geometry is not None and bool(step_geometry) and all(row['geometry'] for row in step_geometry)
    descriptor={'scenario':{key:scenario[key] for key in
                           ('name','photo_count','quality','repeats','rapid_edits','pressure_bytes','disk_cache_bytes','memory_cache_bytes')},
                'inputs':inputs,'hardware':{'host':manifest['hardware'],'application':native_result.get('hardware')},
                'application_disk_cache':{key:disk.get(key) for key in COMPARED_DISK_CACHE_FIELDS} if isinstance(disk,dict) else disk,
                'application_memory_cache_bytes':native_result.get('memory_cache_bytes'),
                'cache_policy_matches':cache_policy_matches,
                'geometry':geometry, 'step_geometry':step_geometry, 'geometry_complete':geometry_complete,
                'first_current_complete':geometry_complete and cache_policy_matches and len(current)==len(inputs) and all(row['first_current_settings_sha256'] and row['first_current_processing_quality']==scenario['quality'] for row in inputs),
                'measurement':manifest['measurement']}
    if scenario['name'] == 'cache-workflow':
        descriptor['scenario']['native_photo_count'] = scenario.get('native_photo_count', 1)
        workflow = native_result.get('cache_workflow') or {}
        # Earlier runs forced Speed for the pan; recording the observed policy keeps
        # them from matching runs that pan at the declared quality.
        descriptor['cache_workflow_pan_quality'] = next(
            (row.get('processing_quality') for row in workflow.get('rows', []) if row.get('event') == 'drag-patch-current'), None)
        descriptor['cache_workflow_protocol'] = [
            {key:row[key] for key in ('action', 'delta') if key in row}
            for row in workflow.get('rows', []) if row.get('event') == 'action'
        ]
    if scenario['name']=='slider-drag':
        descriptor['scenario'].update({key:scenario[key] for key in ('control_pointer','drag_steps','drag_fraction','drag_pattern','light_theme','mixed_values','editing_section')})
    descriptor['scenario'].update(folder_mode=scenario.get('folder_mode', 'import'),
                                  exit_with_pending=scenario.get('exit_with_pending', False))
    if native_result.get('journey'):
        journey = native_result['journey']
        descriptor['journey_commands'] = [{key:event[key] for key in ('action','delta','photo','alt','shift') if key in event}
                                          for event in journey['events'] if event.get('action') in ('exposure','click')]
        descriptor['journey_final_exposures'] = journey['expected']['exposures']
    if native_result.get('background'):
        descriptor['background_command'] = native_result['background']['command']
        descriptor['background_processing'] = (native_result['background']['background_at_edit'] or {}).get('processing')
    # Off and traced captures describe the same work, but only Off may be compared.
    descriptor['measurement']={key:value for key,value in descriptor['measurement'].items() if key!='input_kind'}
    if scenario['name'] == 'transition-journey':
        descriptor['scenario'].update(seed=scenario['seed'], action_count=scenario['action_count'])
    if scenario['name'] == 'warm-edit' and scenario.get('edit_kind', 'exposure') != 'exposure':
        descriptor['scenario']['edit_kind'] = scenario['edit_kind']
    return {'sha256':value_hash(descriptor),'descriptor':descriptor}


def main():
    parser = argparse.ArgumentParser(description='Pool the slider-drag evidence under each run directory.')
    parser.add_argument('runs', nargs='+', type=Path, help='directories holding evidence/slider-drag*.json')
    for run in parser.parse_args().runs:
        drags = [json.loads(path.read_text()) for path in sorted(run.glob('**/evidence/slider-drag*.json'))]
        if not drags:
            parser.error(f'{run} holds no slider-drag evidence')
        print(json.dumps({'run': str(run), **pool_slider_drags(drags)}))


if __name__ == '__main__':
    main()
