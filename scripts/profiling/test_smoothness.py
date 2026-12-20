"""Unit tests for portable hitching, edit consistency, and GPU pass sums."""

import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))

from interaction_latency import summarize_distribution, summarize_paint_hitches
from smoothness import aggregate_hitching_trials, format_comparison, format_report, parse_editing_jsonl


def _make_frame(pass_nr, end_ms, acquire_ms=2.0, submit_ms=0.3, present_ms=0.2, viewport=1):
    submit_end = end_ms - present_ms
    acquire_end = submit_end - submit_ms
    return [
        {
            'pass': pass_nr, 'stage': 'surface_acquire', 'viewport': viewport,
            'start_ms': acquire_end - acquire_ms, 'end_ms': acquire_end, 'duration_ms': acquire_ms,
        },
        {
            'pass': pass_nr, 'stage': 'queue_submit', 'viewport': viewport,
            'start_ms': submit_end - submit_ms, 'end_ms': submit_end, 'duration_ms': submit_ms,
        },
        {
            'pass': pass_nr, 'stage': 'present', 'viewport': viewport,
            'start_ms': end_ms - present_ms, 'end_ms': end_ms, 'duration_ms': present_ms,
        },
    ]


class SmoothnessAnalysisTests(unittest.TestCase):
    def test_paint_hitches_detects_gpu_acquire_stalls_relative_to_control(self):
        stages = []
        ui_samples = []
        t = 100.0
        # 60 Hz control window: steady 16.67 ms cadence.
        for p in range(1, 20):
            t += 16.67
            stages.extend(_make_frame(p, t, acquire_ms=4.0, submit_ms=0.2, present_ms=0.1))
            ui_samples.append({'pass': p, 'previous_cpu_ms': 1.2 if p > 1 else None})
        control_start, control_end = 110.0, t + 1.0

        # Compute window: mostly steady, plus two GPU-queue SurfaceAcquire hitches (95 ms, 140 ms).
        # Pass 34 has a 1.5 ms CPU time reported on pass 35's `previous_cpu_ms`.
        t += 50.0
        compute_start = t
        for idx, (gap, acquire, prev_cpu) in enumerate([
            (16.7, 4.0, 1.1), (16.7, 5.0, 1.1), (95.0, 82.0, 1.2),
            (16.7, 4.5, 1.3), (140.0, 128.0, 1.4), (16.7, 4.0, 1.5),
        ], start=30):
            t += gap
            stages.extend(_make_frame(idx, t, acquire_ms=acquire, submit_ms=0.4, present_ms=0.1))
            ui_samples.append({'pass': idx, 'previous_cpu_ms': prev_cpu})
        compute_end = t + 1.0

        smoothness = {'phase': 'Done', 'windows': [
            {'name': 'pan-idle-control', 'kind': 'control', 'start_ms': control_start, 'end_ms': control_end,
             'duration_ms': control_end - control_start, 'motion_samples': 19, 'edits_triggered': 0, 'renders_admitted': 0},
            {'name': 'pan-during-compute', 'kind': 'compute', 'start_ms': compute_start, 'end_ms': compute_end,
             'duration_ms': compute_end - compute_start, 'motion_samples': 6, 'edits_triggered': 2, 'renders_admitted': 2},
        ]}
        summary = summarize_paint_hitches(
            stages, smoothness, ui_samples, max_hitch_ms=40.0, max_surface_acquire_ms=25.0
        )
        self.assertEqual(summary['outcome'], 'complete')
        self.assertAlmostEqual(summary['control_frame_ms'], 16.67, places=1)
        ctrl = summary['windows']['pan-idle-control']
        comp = summary['windows']['pan-during-compute']
        self.assertEqual(ctrl['hitch_count'], 0)
        self.assertEqual(comp['hitch_count'], 2)
        self.assertAlmostEqual(comp['frame_gap_ms']['max_ms'], 140.0, places=1)
        self.assertAlmostEqual(comp['surface_acquire_ms']['max_ms'], 128.0, places=1)
        self.assertEqual(comp['worst_frames'][0]['surface_acquire_ms'], 128.0)
        # Pass 34's CPU time came from pass 35's `previous_cpu_ms` (1.5 ms, not pass 34's 1.4 ms).
        self.assertEqual(comp['worst_frames'][0]['ui_cpu_ms'], 1.5)
        assertions = {a['name']: a['outcome'] for a in summary['assertions']}
        self.assertEqual(assertions, {'max_hitch_ms': 'failed', 'max_surface_acquire_ms': 'failed'})

        passing = summarize_paint_hitches(
            stages, smoothness, ui_samples, max_hitch_ms=200.0, max_surface_acquire_ms=150.0
        )
        self.assertEqual({a['name']: a['outcome'] for a in passing['assertions']},
                         {'max_hitch_ms': 'passed', 'max_surface_acquire_ms': 'passed'})

        aborted = summarize_paint_hitches(
            stages, {'phase': 'PanIdleRun', 'windows': smoothness['windows'][:1]},
            ui_samples, max_hitch_ms=200.0,
        )
        self.assertEqual(aborted['outcome'], 'incomplete')
        self.assertEqual(aborted['assertions'][0]['outcome'], 'unverified')

        merged = aggregate_hitching_trials([{'paint_hitches': summary}, {'paint_hitches': summary}])
        self.assertEqual(merged['trial_count'], 2)
        self.assertEqual(merged['windows']['pan-during-compute']['hitch_count'], 4)

    def test_paint_hitches_adapts_threshold_for_120hz_display(self):
        stages = []
        t = 0.0
        for p in range(1, 20):
            t += 8.33
            stages.extend(_make_frame(p, t, acquire_ms=2.0))
        smoothness = {'windows': [
            {'name': 'pan-idle-control', 'kind': 'control', 'start_ms': 0.0, 'end_ms': t + 1.0},
        ]}
        summary = summarize_paint_hitches(stages, smoothness)
        self.assertAlmostEqual(summary['control_frame_ms'], 8.33, places=1)
        self.assertAlmostEqual(summary['windows']['pan-idle-control']['drop_threshold_ms'], 12.495, places=1)
        self.assertAlmostEqual(summary['windows']['pan-idle-control']['hitch_threshold_ms'], 20.33, places=1)

    def test_distribution_consistency_and_120hz_rate(self):
        stats = summarize_distribution([7.0, 7.5, 8.0, 8.2, 12.0])
        self.assertEqual(stats['count'], 5)
        self.assertAlmostEqual(stats['median_ms'], 8.0)
        self.assertAlmostEqual(stats['within_120hz_pct'], 80.0)
        self.assertAlmostEqual(stats['within_60hz_pct'], 100.0)
        self.assertAlmostEqual(stats['max_to_median'], 1.5)

    def test_parse_editing_jsonl_and_report_formatting(self):
        with tempfile.TemporaryDirectory() as tmp:
            jsonl = Path(tmp) / 'gpu.jsonl'
            rows = [
                {'foveonic_profile': 1, 'event': 'editing_setup', 'mode': 'gpu', 'data': {
                    'adapter': 'Apple M1 Pro', 'edit': 'exposure',
                    'sources': ['/a.x3f'], 'nominal_scale_divisor': 4}},
            ]
            for r in range(6):
                rows.append({'foveonic_profile': 1, 'event': 'editing_photo', 'mode': 'gpu', 'data': {
                    'round': r, 'cold': False, 'completed_ms': 10.0 + r * 0.2,
                    'activity': {'dispatches': 2, 'submissions': 15, 'allocations': 20,
                                 'storage_bytes': 10 << 20, 'reused_bytes': 8 << 20},
                    'profile': {'gpu': [{'stage': 'tone', 'milliseconds': 6.0},
                                        {'stage': 'sharpen', 'milliseconds': 2.0}]},
                }})
                rows.append({'foveonic_profile': 1, 'event': 'editing_group', 'mode': 'gpu', 'data': {
                    'round': r, 'completed_ms': 10.0 + r * 0.2}})
            jsonl.write_text('\n'.join(json.dumps(r) for r in rows) + '\n')
            parsed = parse_editing_jsonl(jsonl)
            self.assertEqual(parsed['group_ms']['count'], 5)  # round 0 skipped
            self.assertAlmostEqual(parsed['gpu_pass_sum_ms']['median_ms'], 8.0)
            self.assertEqual(parsed['top_kernels'][0]['stage'], 'tone')
            self.assertGreater(parsed['gpu_pass_sum_over_photo_wall_pct']['median'], 0.)
            rows[-2]['data']['profile']['gpu'][0]['milliseconds'] = None
            jsonl.write_text('\n'.join(json.dumps(r) for r in rows))
            partial = parse_editing_jsonl(jsonl)
            self.assertEqual(partial['incomplete_gpu_profiles'], 1)
            self.assertIsNone(partial['gpu_pass_sum_ms'])
            self.assertEqual(partial['top_kernels'], [])
            for row in rows:
                row['mode'] = 'wall'
            jsonl.write_text('\n'.join(json.dumps(r) for r in rows))
            wall = parse_editing_jsonl(jsonl)
            self.assertEqual(wall['incomplete_gpu_profiles'], 0)
            self.assertIsNone(wall['gpu_pass_sum_ms'])
            report = {
                'hardware': {'system': 'Darwin', 'machine': 'arm64', 'logical_cpus': 10},
                'hitching': {},
                'gui_edits': {},
                'headless_edits': {'case-a': {'off': parsed, 'gpu': parsed, 'gpu_pass_sum_over_off_wall_pct': 175.5}},
            }
            for text in (format_report(report), format_comparison(report, report)):
                self.assertIn('case-a', text)
                self.assertIn('175.5%', text)
                self.assertIn('GPU pass sum / Off wall', text)
                self.assertIn('overlap', text)


if __name__ == '__main__':
    unittest.main()
