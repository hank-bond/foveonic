"""Check how a scenario's GPU memory log and trace events join into per-step memory measurements."""

import json
from pathlib import Path
import tempfile
import unittest

from scenario_memory import admission_costs, allocations, churn, read_log, spare_released, summarize

MIB = 1 << 20


def line(graph_id, owners, *, opened=0, peak, estimate=None, unified=True, usage=None, ran=None):
    started, ended = ran or (10 * (graph_id or 0), 10 * (graph_id or 0) + 5)
    return {'graph_id': graph_id, 'targets': ['final'], 'estimate': estimate,
            'started_unix_ms': started, 'unix_ms': ended,
            'report': {'owners': owners, 'opened_bytes': opened, 'peak_bytes': peak,
                       'device': {'pool': 'Shared' if unified else 'Separate', 'usage_bytes': usage}}}


def owner(category, node, peak, at_peak, output=None):
    return {'category': category, 'node': node, 'output': output, 'peak_bytes': peak, 'at_peak_bytes': at_peak}


def node(index, kind, output, temporary, megapixels, basis='generic'):
    return {'node': index, 'kind': kind, 'basis': basis, 'output_bytes': output,
            'temporary_bytes': temporary, 'released_bytes': 0, 'megapixels': megapixels}


def event(name, ts, dur=0, **args):
    return {'name': name, 'ts_ns': ts, 'dur_ns': dur, 'args': args}


def step(number, begin, settled, graphs, **counters):
    return {'step': number, 'action': f'action-{number}', 'begin_ns': begin, 'settled_ns': settled,
            'completed_graph_ids': graphs, 'counter_peaks': counters, 'counter_last': counters}


class ScenarioMemoryTests(unittest.TestCase):
    def test_nodes_compare_their_largest_estimate_with_their_owners_per_megapixel(self):
        # Two instances of one kind: the larger estimate stands for the kind.
        estimate = {'peak_bytes': 40 * MIB, 'delivery_bytes': MIB, 'megapixels': 2.,
                    'nodes': [node(0, 'blur', 4 * MIB, 12 * MIB, 2.), node(3, 'blur', 2 * MIB, 6 * MIB, 1.),
                              node(1, 'tone', 8 * MIB, 0, 2., basis='learned')]}
        owners = [owner('node', 'blur', 10 * MIB, 6 * MIB), owner('output', 'blur', 4 * MIB, 4 * MIB, 'a'),
                  owner('output', 'blur', 2 * MIB, 2 * MIB, 'b'), owner('node', 'tone', 8 * MIB, 0),
                  owner('spare', None, 30 * MIB, 20 * MIB)]
        analysis = {'steps': [step(1, 100, 200, [7])], 'resource_events': [], 'counter_peaks': {}}
        report = summarize([line(7, owners, opened=5 * MIB, peak=35 * MIB, estimate=estimate)], analysis, None)
        blur = report['steps'][0]['nodes']['blur']
        self.assertEqual((blur['estimated_bytes'], blur['node_peak_bytes'], blur['output_peak_bytes']),
                         (16 * MIB, 10 * MIB, 6 * MIB))
        self.assertEqual((blur['estimated_bytes_per_megapixel'], blur['node_peak_bytes_per_megapixel']),
                         (8 * MIB, 5 * MIB))
        self.assertEqual(report['steps'][0]['nodes']['tone']['basis'], 'learned')
        self.assertNotIn(None, report['steps'][0]['nodes'])
        graphs = report['steps'][0]['graphs']
        self.assertEqual((graphs['largest_added_bytes'], graphs['largest_estimated_bytes']), (30 * MIB, 40 * MIB))
        self.assertEqual(graphs['added_to_estimated']['median'], .75)

    def test_nodes_come_from_graphs_that_ran_alone_with_both_sides_from_one_graph(self):
        def estimate(megapixels, bytes_):
            return {'peak_bytes': bytes_, 'delivery_bytes': 0, 'megapixels': megapixels,
                    'nodes': [node(0, 'blur', bytes_, 0, megapixels)]}
        lines = [line(1, [owner('node', 'blur', 3 * MIB, 0)], peak=3 * MIB, estimate=estimate(1., 4 * MIB)),
                 line(2, [owner('node', 'blur', 5 * MIB, 0)], peak=5 * MIB, estimate=estimate(2., 8 * MIB)),
                 # Two runs at once: either window can see the other's run, so neither compares.
                 line(3, [owner('node', 'blur', 30 * MIB, 0)], peak=MIB, estimate=estimate(4., 16 * MIB), ran=(30, 40)),
                 line(4, [owner('node', 'blur', 30 * MIB, 0)], peak=MIB, ran=(35, 45))]
        analysis = {'steps': [], 'resource_events': [], 'counter_peaks': {}}
        run = summarize(lines, analysis, None)['run']
        blur = run['nodes']['blur']
        self.assertEqual((blur['graphs'], blur['estimated_bytes'], blur['node_peak_bytes'], blur['megapixels']),
                         (2, 8 * MIB, 5 * MIB, 2.))
        self.assertEqual(run['graphs']['overlapped'], 2)

    def test_graphs_and_events_belong_to_the_step_they_complete_in(self):
        lines = [line(1, [], peak=MIB), line(2, [], peak=2 * MIB), line(3, [], peak=3 * MIB),
                 line(None, [], peak=MIB, ran=(100, 101))]
        events = [event('memory.admission_deferred', 150, running=False),
                  event('memory.admitted_after_wait', 180, waited_ms=12.5),
                  event('memory.released_for_admission', 250, released_gpu_bytes=MIB, released_cpu_bytes=0,
                        evicted_photos='3:native,4:reduced'),
                  event('memory.out_of_gpu_memory', 260, retried=True)]
        analysis = {'steps': [step(1, 100, 200, [1, 2]), step(2, 210, 300, [3])], 'resource_events': events,
                    'counter_peaks': {}}
        report = summarize(lines, analysis, None)
        first, second = (step_report['admission'] for step_report in report['steps'])
        self.assertEqual([row['graphs']['count'] for row in report['steps']], [2, 1])
        self.assertEqual(report['run']['graphs_outside_steps'], 1)
        self.assertEqual((first['deferred'], first['admitted_after_wait'], first['wait_ms']), (1, 1, 12.5))
        self.assertEqual((second['releases'], second['released_gpu_bytes'], second['released_photos']),
                         (1, MIB, ['3:native', '4:reduced']))
        self.assertEqual((second['out_of_gpu_memory'], second['out_of_gpu_memory_retries']), (1, 1))
        self.assertEqual(report['run']['admission']['deferred'], 1)

    def test_wait_for_released_memory_is_timed_from_its_scope(self):
        costs = admission_costs([event('memory.wait_for_released', 10, dur=3_000_000),
                                 event('memory.wait_for_released', 20, dur=-1)], {})
        self.assertEqual((costs['waits_for_released'], costs['wait_for_released_ms']), (2, 3.))

    def test_waits_name_what_blocked_them_and_compare_their_estimate_with_what_the_graph_added(self):
        events = [event('memory.admission_deferred', 1, running=False, target_short_cpu_bytes=0,
                        target_short_gpu_bytes=MIB, gpu_limit_over_bytes=0, future_bytes=MIB),
                  event('memory.admission_deferred', 2, running=True, target_short_cpu_bytes=0,
                        target_short_gpu_bytes=0, gpu_limit_over_bytes=MIB, future_bytes=MIB),
                  event('memory.admission_deferred', 3, running=False, target_short_cpu_bytes=MIB,
                        target_short_gpu_bytes=0, gpu_limit_over_bytes=MIB, future_bytes=MIB),
                  event('memory.admission_deferred', 4, running=False, target_short_cpu_bytes=0,
                        target_short_gpu_bytes=0, gpu_limit_over_bytes=0),
                  event('memory.admitted_after_wait', 5, waited_ms=4., graph_id=7),
                  event('memory.admitted_after_wait', 6, waited_ms=10., graph_id=99),
                  event('memory.admitted_after_wait', 7, waited_ms=1.)]
        costs = admission_costs(events, {7: {'estimated_bytes': 8 * MIB, 'added_bytes': 2 * MIB}})
        self.assertEqual(costs['deferred_by'], {'target': 1, 'gpu_limit': 1, 'both': 1, 'no_estimate': 1})
        self.assertEqual((costs['wait_ms'], costs['wait_ms_p90']), (15., 10.))
        self.assertEqual(costs['waited_jobs'], {'matched': 1, 'estimated_bytes': 8 * MIB, 'added_bytes': 2 * MIB,
                                                'added_to_estimated_median': .25})

    def test_spare_released_and_storage_created_or_reused(self):
        events = [event('memory.spare_released', 1, reason='oversized', buffers=1, bytes=4 * MIB),
                  event('memory.spare_released', 2, reason='oversized', buffers=2, bytes=6 * MIB),
                  event('memory.spare_released', 3, reason='admission', buffers=1, bytes=MIB),
                  event('gpu.storage', 4, dur=2_000_000, bytes=4 * MIB, reused=False),
                  event('gpu.storage', 5, dur=1_000_000, bytes=2 * MIB, reused=True),
                  event('gpu.upload', 6, dur=500_000, bytes=MIB)]
        self.assertEqual(spare_released(events), {'oversized': {'buffers': 3, 'bytes': 10 * MIB},
                                                  'admission': {'buffers': 1, 'bytes': MIB}})
        made = allocations(events)
        self.assertEqual(made['fresh_storage'], {'count': 1, 'bytes': 4 * MIB, 'ms': 2., 'p90_ms': 2.,
                                                 'maximum_ms': 2.})
        self.assertEqual(made['reused_storage'], {'count': 1, 'bytes': 2 * MIB})
        self.assertEqual((made['uploads']['count'], made['uploads']['ms']), (1, .5))
        analysis = {'steps': [{**step(1, 0, 10, []), 'admitted_jobs': {'maximum': 2.}}], 'resource_events': events,
                    'counter_peaks': {}, 'admitted_jobs': {'maximum': 3.}}
        report = summarize([], analysis, None)
        self.assertEqual((report['steps'][0]['admitted_jobs'], report['run']['admitted_jobs']),
                         ({'maximum': 2.}, {'maximum': 3.}))
        self.assertEqual(report['steps'][0]['allocations']['fresh_storage']['count'], 1)

    def test_churn_is_a_later_admission_of_what_was_released(self):
        events = [
            event('cache.processing.evicted', 10, session=1, kind='native', reason='memory_target'),
            event('cache.processing.entry_inserted', 20, session=1, kind='reduced'),
            event('cache.processing.entry_inserted', 30, session=1, kind='native'),
            event('cache.checkpoint.evicted', 40, cache_id=5, role='finish', generation=2, reason='trim',
                  buffer_reference_bytes=64),
            event('cache.checkpoint.admitted', 50, cache_id=5, role='finish', generation=3),
            event('cache.checkpoint.admitted', 60, cache_id=5, role='finish', generation=2),
            # Admitted again without being released in between: not churn.
            event('cache.checkpoint.admitted', 70, cache_id=5, role='finish', generation=2),
        ]
        again = churn(list(reversed(events)))
        self.assertEqual([(row['kind'], row['identity'], row['admitted_ns']) for row in again],
                         [('photo', [1, 'native'], 30), ('checkpoint', [5, 'finish', 2], 60)])
        self.assertEqual((again[1]['reason'], again[1]['bytes']), ('trim', 64))

    def test_split_counts_gpu_memory_in_the_process_only_on_unified_memory(self):
        peak = {'metric': 'test peak', 'bytes': 10 * MIB}
        analysis = {'steps': [], 'resource_events': [],
                    'counter_peaks': {'memory.cpu_bytes': 2 * MIB, 'gpu_memory.device_usage_bytes': 3 * MIB}}
        # The log's device usage at a graph's end is above the traced counter's peak here.
        for unified, uncounted in ((True, 4 * MIB), (False, 8 * MIB)):
            with self.subTest(unified=unified):
                lines = [line(1, [], peak=MIB, unified=unified, usage=4 * MIB)]
                split = summarize(lines, analysis, peak)['run']['split']
                self.assertEqual((split['gpu_device_usage_peak_bytes'], split['uncounted_lower_bound_bytes']),
                                 (4 * MIB, uncounted))
        self.assertIsNone(summarize([], analysis, peak)['run']['split']['uncounted_lower_bound_bytes'])

    def test_a_missing_log_has_no_graphs(self):
        with tempfile.TemporaryDirectory() as directory:
            self.assertEqual(read_log(Path(directory) / 'gpu-memory.jsonl'), [])
            path = Path(directory) / 'log.jsonl'
            path.write_text(json.dumps({'graph_id': 1}) + '\n\n')
            self.assertEqual(read_log(path), [{'graph_id': 1}])


if __name__ == '__main__':
    unittest.main()
