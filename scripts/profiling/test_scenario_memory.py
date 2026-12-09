"""Check how a scenario's GPU memory log and trace events join into per-step memory measurements."""

import json
from pathlib import Path
import tempfile
import unittest

from scenario_memory import admission_costs, churn, read_log, summarize

MIB = 1 << 20


def line(graph_id, owners, *, opened=0, peak, estimate=None, unified=True, usage=None, ran=None):
    started, ended = ran or (10 * (graph_id or 0), 10 * (graph_id or 0) + 5)
    return {'graph_id': graph_id, 'targets': ['final'], 'estimate': estimate,
            'started_unix_ms': started, 'unix_ms': ended,
            'report': {'owners': owners, 'opened_bytes': opened, 'peak_bytes': peak,
                       'device': {'unified': unified, 'usage_bytes': usage}}}


def owner(category, node, peak, at_peak, output=None):
    return {'category': category, 'node': node, 'output': output, 'peak_bytes': peak, 'at_peak_bytes': at_peak}


def node(index, kind, output, temporary, megapixels, audited=False):
    return {'node': index, 'kind': kind, 'audited': audited, 'output_bytes': output,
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
                              node(1, 'tone', 8 * MIB, 0, 2., audited=True)]}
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
        self.assertTrue(report['steps'][0]['nodes']['tone']['audited'])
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
                 # Two runs at once: their device-wide owners mix, so neither compares.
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
                                 event('memory.wait_for_released', 20, dur=-1)])
        self.assertEqual((costs['waits_for_released'], costs['wait_for_released_ms']), (2, 3.))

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
