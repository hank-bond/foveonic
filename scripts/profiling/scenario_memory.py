"""Join a scenario's GPU memory log with its trace: per step and per node what admission estimated and what
graphs allocated, held memory, device usage, and what admission's memory decisions cost."""

from collections import Counter, defaultdict
import json
from pathlib import Path
import statistics

# The app appends one line per graph run to the file this names.
GPU_MEMORY_LOG = 'FOVEONIC_GPU_MEMORY_LOG'
# Trace counters read per step: held memory, its split, and the device's own report.
HELD_COUNTERS = ('memory.retained_bytes', 'memory.cpu_bytes', 'memory.gpu_bytes',
                 'gpu_memory.held_bytes', 'gpu_memory.device_usage_bytes', 'gpu_memory.untracked_bytes')
LIMITS = [
    'Graph and node peaks are what the engine created through its owner-tagged allocator. Driver, pipeline '
    'and GUI texture memory is outside them.',
    "A node's actual peak is its kind's largest run in the window: its scratch and its outputs until it returned "
    'them. Its estimate is the largest instance estimate.',
    'Windows are device-wide, so a run in another graph can set the peak. Node comparisons use only graphs that '
    'ran alone. Each kind is reported from the graph with its largest estimate, both sides from that graph.',
    "A graph's added bytes are its window's peak less what was held when the window opened. Work running "
    'beside it, other graphs included, adds to them.',
    'Admission adds the delivered view to the estimate. The view is created after the graph, outside its window, '
    'so it is left out of both sides here.',
    'Graph run times are wall-clock milliseconds, so runs that met within one millisecond count as alone.',
    "Churn carries a size only for checkpoints. A photo's eviction event names it without its size.",
    'A release to admit a job names the photos it evicted. Cached images it dropped are in its bytes but not named.',
    'Uncounted memory is the process peak less the GPU and counted system-memory peaks. Those peaks can come '
    'from different moments, so it is a lower bound on what nothing counts at the process peak.',
    "An allocation's time is its host scope: creating the buffer inside the out-of-memory scope, or for reused "
    'storage, submitting its clear. GPU-side zeroing of fresh storage and textures outside the engine are not in it.',
    "A waited job's estimate and added bytes are its graph's, matched by identity. Its added bytes include work "
    'running beside it.',
    'An upload is timed from its host scope, which includes copying its contents to staging.',
    'Spare released as oversized includes storage too large to keep, released without ever waiting as spare.',
]
# The nearest-rank percentile reported for wait and allocation times.
PERCENTILE = 90


def read_log(path):
    """The memory log's graph lines, or none when the app wrote no log."""
    path = Path(path)
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()] if path.exists() else []


def graph_record(line):
    """One graph run: what it added beside its estimate, and each node kind's estimate and owners."""
    report, estimate = line['report'], line.get('estimate')
    nodes = defaultdict(lambda: {'estimated_bytes': None, 'basis': None, 'megapixels': None,
                                 'node_peak_bytes': 0, 'node_at_peak_bytes': 0,
                                 'output_peak_bytes': 0, 'output_at_peak_bytes': 0})
    for node in (estimate or {}).get('nodes', []):
        row = nodes[node['kind']]
        bytes_ = node['output_bytes'] + node['temporary_bytes']
        if row['estimated_bytes'] is None or bytes_ > row['estimated_bytes']:
            row.update(estimated_bytes=bytes_, basis=node['basis'], megapixels=node['megapixels'])
    for owner in report['owners']:
        if owner['category'] in ('node', 'output'):
            row = nodes[owner['node']]
            row[owner['category'] + '_peak_bytes'] += owner['peak_bytes']
            row[owner['category'] + '_at_peak_bytes'] += owner['at_peak_bytes']
    return {'graph_id': line.get('graph_id'), 'targets': line['targets'],
            'started_ms': line['started_unix_ms'], 'ended_ms': line['unix_ms'],
            'added_bytes': report['peak_bytes'] - report['opened_bytes'],
            'estimated_bytes': estimate['peak_bytes'] if estimate else None,
            'megapixels': estimate['megapixels'] if estimate else None,
            'device_usage_bytes': report['device'].get('usage_bytes'), 'unified': report['device']['pool'] == 'Shared',
            'nodes': dict(nodes)}


def per_megapixel(bytes_, megapixels):
    return bytes_ / megapixels if bytes_ is not None and megapixels else None


def node_summary(graphs):
    """Each node kind in graphs that ran alone, from the graph with its largest estimate, or its largest peak
    where nothing estimated it, in bytes and per megapixel of the node's input."""
    kinds = defaultdict(list)
    for graph in graphs:
        if not graph['overlapped']:
            for kind, row in graph['nodes'].items():
                kinds[kind].append(row)
    summary = {}
    for kind, rows in sorted(kinds.items()):
        row = max(rows, key=lambda row: (row['estimated_bytes'] is not None, row['estimated_bytes'] or 0,
                                         row['node_peak_bytes']))
        summary[kind] = {'graphs': len(rows), **row,
                         'estimated_bytes_per_megapixel': per_megapixel(row['estimated_bytes'], row['megapixels']),
                         'node_peak_bytes_per_megapixel': per_megapixel(row['node_peak_bytes'], row['megapixels'])}
    return summary


def mark_overlaps(graphs):
    """Mark graphs whose runs overlapped another's: device-wide windows then mix their bytes."""
    for graph in graphs:
        graph['overlapped'] = any(other is not graph and other['started_ms'] < graph['ended_ms']
                                  and graph['started_ms'] < other['ended_ms'] for other in graphs)


def graph_summary(graphs):
    estimated = [graph for graph in graphs if graph['estimated_bytes'] is not None]
    ratios = sorted(graph['added_bytes'] / graph['estimated_bytes'] for graph in estimated if graph['estimated_bytes'])
    return {'count': len(graphs), 'estimated': len(estimated),
            'overlapped': sum(graph['overlapped'] for graph in graphs),
            'largest_added_bytes': max((graph['added_bytes'] for graph in graphs), default=None),
            'largest_estimated_bytes': max((graph['estimated_bytes'] for graph in estimated), default=None),
            'added_to_estimated': {'minimum': ratios[0], 'median': statistics.median(ratios), 'maximum': ratios[-1]}
                                  if ratios else None}


def nearest_rank(values, percent):
    values = sorted(values)
    return values[max(0, (len(values) * percent + 99) // 100 - 1)] if values else None


def blocked_by(args):
    """What kept a deferred job waiting: the target, the GPU limit, both, or a job without an estimate, which
    runs only alone."""
    if args.get('future_bytes') is None:
        return 'no_estimate'
    target = bool(args.get('target_short_cpu_bytes') or args.get('target_short_gpu_bytes'))
    gpu = bool(args.get('gpu_limit_over_bytes'))
    return {(True, True): 'both', (True, False): 'target', (False, True): 'gpu_limit'}[(target, gpu)]


def waited_jobs(waits, graphs_by_id):
    """Jobs admitted after waiting: what admission estimated beside what their graphs then added."""
    graphs = [graphs_by_id[event['args']['graph_id']] for event in waits
              if event['args'].get('graph_id') in graphs_by_id]
    pairs = [(graph['estimated_bytes'], graph['added_bytes']) for graph in graphs
             if graph['estimated_bytes'] is not None]
    ratios = [added / estimated for estimated, added in pairs if estimated]
    return {'matched': len(pairs), 'estimated_bytes': sum(estimated for estimated, _ in pairs),
            'added_bytes': sum(added for _, added in pairs),
            'added_to_estimated_median': statistics.median(ratios) if ratios else None}


def admission_costs(events, graphs_by_id):
    """What admission's memory decisions cost: waits and why, releases, out-of-memory retries."""
    named = defaultdict(list)
    for event in events:
        named[event['name']].append(event)
    released = named['memory.released_for_admission']
    waits = named['memory.admitted_after_wait']
    deferred = named['memory.admission_deferred']
    return {
        'deferred': len(deferred),
        'running_returned': sum(event['args'].get('running') is True for event in deferred),
        'deferred_by': dict(Counter(blocked_by(event['args']) for event in deferred)),
        'admitted_after_wait': len(waits),
        'wait_ms': sum(event['args']['waited_ms'] for event in waits),
        f'wait_ms_p{PERCENTILE}': nearest_rank([event['args']['waited_ms'] for event in waits], PERCENTILE),
        'waited_jobs': waited_jobs(waits, graphs_by_id),
        'waits_for_released': len(named['memory.wait_for_released']),
        'wait_for_released_ms': sum(max(event['dur_ns'], 0) for event in named['memory.wait_for_released']) / 1e6,
        'releases': len(released),
        'released_gpu_bytes': sum(event['args']['released_gpu_bytes'] for event in released),
        'released_cpu_bytes': sum(event['args']['released_cpu_bytes'] for event in released),
        'released_photos': [photo for event in released
                            for photo in event['args'].get('evicted_photos', '').split(',') if photo],
        'out_of_gpu_memory': len(named['memory.out_of_gpu_memory']),
        'out_of_gpu_memory_retries': sum(event['args'].get('retried') is True
                                         for event in named['memory.out_of_gpu_memory']),
        'over_limit_alone': len(named['memory.over_limit_alone']),
    }


def spare_released(events):
    """Spare storage freed, by why."""
    reasons = defaultdict(lambda: {'buffers': 0, 'bytes': 0})
    for event in events:
        if event['name'] == 'memory.spare_released':
            row = reasons[event['args']['reason']]
            row['buffers'] += event['args']['buffers']
            row['bytes'] += event['args']['bytes']
    return dict(reasons)


def allocations(events):
    """Storage created fresh, with the time of each creation, beside storage served from spare, and uploads."""
    def created(rows):
        times = [max(row['dur_ns'], 0) / 1e6 for row in rows]
        return {'count': len(rows), 'bytes': sum(row['args'].get('bytes', 0) for row in rows), 'ms': sum(times),
                f'p{PERCENTILE}_ms': nearest_rank(times, PERCENTILE), 'maximum_ms': max(times, default=None)}
    storage = [event for event in events if event['name'] == 'gpu.storage']
    reused = [event for event in storage if event['args'].get('reused') is True]
    return {'fresh_storage': created([event for event in storage if event['args'].get('reused') is not True]),
            'reused_storage': {'count': len(reused), 'bytes': sum(event['args'].get('bytes', 0) for event in reused)},
            'uploads': created([event for event in events if event['name'] == 'gpu.upload'])}


def released_identity(event):
    """What a release let go and a later admission would bring back, or None for other events."""
    args = event['args']
    if event['name'] == 'cache.processing.evicted':
        return 'photo', ('photo', args.get('session'), args.get('kind'))
    if event['name'] == 'cache.processing.entry_inserted':
        return 'admitted', ('photo', args.get('session'), args.get('kind'))
    checkpoint = ('checkpoint', args.get('cache_id'), args.get('role'), args.get('generation'))
    if event['name'] == 'cache.checkpoint.evicted':
        return 'checkpoint', checkpoint
    if event['name'] == 'cache.checkpoint.admitted':
        return 'admitted', checkpoint
    return None


def churn(events):
    """Admissions of a photo or checkpoint the scenario released earlier, each at the admitting event."""
    released, again = {}, []
    for event in sorted(events, key=lambda event: event['ts_ns']):
        found = released_identity(event)
        if found is None:
            continue
        kind, identity = found
        if kind != 'admitted':
            released[identity] = event
        elif identity in released:
            prior = released.pop(identity)
            again.append({'kind': identity[0], 'identity': list(identity[1:]), 'released_ns': prior['ts_ns'],
                          'admitted_ns': event['ts_ns'], 'reason': prior['args'].get('reason'),
                          'bytes': prior['args'].get('buffer_reference_bytes')})
    return again


def held(step):
    return {name: {'peak': step['counter_peaks'].get(name), 'settled': step['counter_last'].get(name)}
            for name in HELD_COUNTERS}


def within(ts, step):
    return step['begin_ns'] <= ts <= step['settled_ns']


def split(process_peak, counter_peaks, graphs):
    """The whole-process peak beside the GPU and counted system-memory peaks."""
    gpu = max([counter_peaks.get('gpu_memory.device_usage_bytes') or 0]
              + [graph['device_usage_bytes'] or 0 for graph in graphs]) or None
    cpu = counter_peaks.get('memory.cpu_bytes')
    unified = any(graph['unified'] for graph in graphs) if graphs else None
    process = process_peak and process_peak['bytes']
    uncounted = None
    if process is not None and cpu is not None and gpu is not None and unified is not None:
        # Beside a discrete GPU, its memory is not in the process's system memory.
        uncounted = process - cpu - (gpu if unified else 0)
    return {'process_peak': process_peak, 'gpu_device_usage_peak_bytes': gpu, 'unified_memory': unified,
            'counted_system_peak_bytes': cpu, 'uncounted_lower_bound_bytes': uncounted}


def summarize(lines, analysis, process_peak):
    """Per step and for the whole run: graphs, nodes, held memory, admission costs and churn."""
    graphs = [graph_record(line) for line in lines]
    mark_overlaps(graphs)
    by_id = {graph['graph_id']: graph for graph in graphs if graph['graph_id'] is not None}
    events = analysis['resource_events']
    again = churn(events)
    steps, placed = [], set()
    for step in analysis['steps']:
        mine = [by_id[graph_id] for graph_id in step['completed_graph_ids'] if graph_id in by_id]
        placed.update(graph['graph_id'] for graph in mine)
        inside = [event for event in events if within(event['ts_ns'], step)]
        steps.append({'step': step['step'], 'action': step['action'], 'graphs': graph_summary(mine),
                      'nodes': node_summary(mine), 'held': held(step), 'admitted_jobs': step.get('admitted_jobs'),
                      'admission': admission_costs(inside, by_id), 'spare_released': spare_released(inside),
                      'allocations': allocations(inside),
                      'churn': [row for row in again if within(row['admitted_ns'], step)]})
    return {'steps': steps,
            'run': {'graphs': graph_summary(graphs), 'graphs_outside_steps': len(graphs) - len(placed),
                    'nodes': node_summary(graphs), 'admitted_jobs': analysis.get('admitted_jobs'),
                    'admission': admission_costs(events, by_id), 'spare_released': spare_released(events),
                    'allocations': allocations(events), 'churn': again,
                    'split': split(process_peak, analysis['counter_peaks'], graphs)},
            'limits': LIMITS}
