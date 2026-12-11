"""Validate captured image identity and compare its pixels with independent fresh graphs."""

import json
from pathlib import Path
import subprocess
import uuid

from correctness_cohort import CohortStopped
from results import IMAGE_GEOMETRY_FIELDS, compare_images
from scenario_checks import checked_scenario_images
from watch_workloads import require_quiet
from process_memory import MemoryGuardExceeded, run_captured

# Minimum and per-request verifier batch timeouts.
VERIFIER_MIN_TIMEOUT_SECONDS = 600
VERIFIER_REQUEST_TIMEOUT_SECONDS = 30


class BatchStopped(ValueError):
    """The batch verifier stopped at a failed request, leaving later ones unverified."""


def _receipt(request):
    path = Path(request['terminal'])
    return json.loads(path.read_text()) if path.exists() else None


def events(stdout):
    found = {}
    for line in stdout.splitlines():
        row = json.loads(line)
        if row['event'] in ('session', 'processing', 'validation'):
            if row['event'] in found:
                raise ValueError(f"duplicate {row['event']} event")
            found[row['event']] = row['data']
    if set(found) != {'session', 'processing', 'validation'}:
        raise ValueError('render did not report its settings, image scale and validation')
    return found


def _quiet(cohort):
    return require_quiet() if cohort is None else cohort.check_quiet()


def _callbacks(cohort):
    return {} if cohort is None else {'before_start': cohort.check_alive, 'on_poll': cohort.check_alive}


def _validate_request_output(item, request, batch_id, index, total, pid):
    receipt = json.loads(Path(request['terminal']).read_text())
    expected = {'batch_id': batch_id, 'request_id': request['id'], 'index': index,
                'count': total, 'source': request['source'],
                'settings_snapshot': request['settings_snapshot'], 'golden': request['golden'],
                'events': request['events'], 'execution': 'fresh', 'source_reopened': True,
                'fresh_executor': True, 'timing_valid': False, 'passed': True, 'outcome': 'passed',
                'pid': pid}
    if any(receipt.get(key) != value for key, value in expected.items()):
        raise ValueError('fresh verification receipt does not match its declared request')
    raw = item['events_path'].read_text()
    markers = [row['data'] for row in map(json.loads, raw.splitlines())
               if row['event'] == 'verification_request_started']
    data = events(raw)
    if (markers != [{'id': request['id'], 'pid': pid}]
            or any(data[name].get('source') != request['source'] for name in data)
            or data['processing'].get('execution') != 'fresh'):
        raise ValueError('fresh verification events do not match their declared request and process')
    return data


def _batch(binary, prepared, directory, max_memory_mb, cohort, *, timeout=VERIFIER_MIN_TIMEOUT_SECONDS):
    batch_id = uuid.uuid4().hex
    requests = [{'id': item['id'], 'source': item['source'],
                 'settings_snapshot': str(item['snapshot_path'].resolve()),
                 'golden': str(item['expected_file'].resolve()),
                 'events': str(item['events_path'].resolve()),
                 'terminal': str(item['terminal_path'].resolve())}
                for item in prepared]
    manifest = {'schema_version': 1, 'id': batch_id, 'requests': requests}
    manifest_path = directory/'fresh-batch.json'
    with manifest_path.open('x') as stream:
        stream.write(json.dumps(manifest, indent=2)+'\n')
    failure = 'batch did not reach a terminal result'
    try:
        _quiet(cohort)
        started = []
        result = run_captured([str(binary), '--verify-batch', str(manifest_path.resolve())],
                             limit_bytes=None if max_memory_mb is None else max_memory_mb*1024*1024,
                             samples=directory/'fresh-batch.memory.jsonl', timeout=timeout,
                             on_started=started.append, **_callbacks(cohort))
        (directory/'fresh-batch.stdout.jsonl').write_text(result.stdout)
        (directory/'fresh-batch.stderr').write_text(result.stderr)
        if result.returncode:
            # The verifier stops at its first failed request; name it, not the whole batch.
            failed = next((receipt['failure'] for receipt in map(_receipt, requests)
                           if receipt and receipt.get('outcome') == 'failed'), None)
            message = f'fresh verification batch exited with status {result.returncode}'
            if failed is None:
                raise ValueError(message+'; inspect stderr')
            raise BatchStopped(f'{message}: {failed}')
        pid = started[0] if len(started) == 1 else None
        summary = [json.loads(line) for line in result.stdout.splitlines()]
        if (len(summary) != 1 or summary[0].get('event') != 'verification_batch'
                or summary[0].get('data') != {'id': batch_id, 'requests': len(requests),
                    'pid': pid, 'passed': True, 'timing_valid': False}):
            raise ValueError('fresh verification batch terminal summary is missing or mismatched')
        if pid is None:
            raise ValueError('fresh verification requests did not share one independent process')
        return [_validate_request_output(item, request, batch_id, index, len(requests), pid)
                for index, (item, request) in enumerate(zip(prepared, requests, strict=True))]
    except BaseException as error:
        failure = f'{type(error).__name__}: {error}'
        raise
    finally:
        # A killed verifier cannot write its own remaining terminals. Preserve
        # missing requests explicitly without turning partial output into a pass.
        for index, request in enumerate(requests):
            path = Path(request['terminal'])
            if not path.exists():
                path.parent.mkdir(parents=True, exist_ok=True)
                with path.open('x') as stream:
                    stream.write(json.dumps({'schema_version': 1, 'batch_id': batch_id,
                        'request_id': request['id'], 'index': index, 'count': len(requests),
                        'source': request['source'],
                        'outcome': 'aborted' if Path(request['events']).exists() else 'unrun', 'passed': False,
                        'failure': failure, 'timing_valid': False}, indent=2)+'\n')


def _compare(item, data, native_result, final_action):
    capture, photo = item['capture'], item['photo']
    if (data['session']['settings'] != capture['settings']['settings']
            or data['processing']['effective_scale_divisor'] != photo['scale_divisor']
            or data['session']['adapter'] != native_result['hardware']['adapter']):
        raise ValueError('fresh render used different settings, scale or GPU adapter')
    expected_geometry = {key: data['validation'][key] for key in IMAGE_GEOMETRY_FIELDS}
    actual_geometry = {key: capture[key] for key in IMAGE_GEOMETRY_FIELDS}
    return compare_images(item['record']['source'], final_action, item['expected_file'], expected_geometry,
                          item['actual_file'], actual_geometry)


def _prepare_items(native_result, inputs, photos, directory, *, request_prefix='photo'):
    captures = native_result.get('image_captures', [])
    declared = {item['staged_source']: item for item in inputs}
    if len(captures) != len(inputs) or len({c['source'] for c in captures}) != len(inputs):
        raise ValueError('captured photo identities are missing or repeated')
    prepared = []
    for index, capture in enumerate(captures):
        source = capture['source']
        if source not in photos or source not in declared:
            raise ValueError('an image capture references an undeclared photo')
        photo, record = photos[source], declared[source]
        if (capture['task'], capture['revision']) != (photo['task'], photo['revision']):
            raise ValueError('an image capture is not the settled final frame')
        snapshot = capture['settings']
        if snapshot['working_scale'] != photo['scale_divisor']:
            raise ValueError('captured image settings do not match the checked edited property and scale')
        actual_file = directory/'evidence'/f'image-{index:02}.f32'
        if Path(capture['file']) != actual_file:
            raise ValueError('image capture path does not match its owned evidence file')
        snapshot_path = directory/f'fresh-{index:02}-settings.json'
        snapshot_path.write_text(json.dumps(snapshot, indent=2)+'\n')
        prepared.append({'id': f'{request_prefix}-{index:02}', 'source': source, 'capture': capture,
                         'photo': photo, 'record': record, 'snapshot_path': snapshot_path,
                         'actual_file': actual_file, 'golden_dir': directory/f'fresh-{index:02}-samples',
                         'expected_file': directory/f'fresh-{index:02}-samples'/(Path(source).stem+'.f32'),
                         'events_path': directory/f'fresh-{index:02}.jsonl',
                         'terminal_path': directory/f'fresh-{index:02}-terminal.json'})
    return prepared


def _failed_assertion(step, source, case_id, error, kind='verification'):
    return {'name': 'image_samples', 'step': step, 'source': source, 'outcome': 'failed',
            'failure': f'{case_id}: {error}', 'failure_kind': kind}


def verify_group_batch(cases, binary, group_directory, max_memory_mb=None, *, cohort=None):
    """Verify eligible non-guard cases in one verifier process."""
    prepared_cases, results, all_items = [], {}, []
    for case in cases:
        case_id = case['case_id']
        try:
            action, photos = checked_scenario_images(
                case['native_result'], case['inputs'], case['directory'],
                case.get('control_pointer', '/exposure'), case.get('native_photo_count', 1))
            items = _prepare_items(case['native_result'], case['inputs'], photos,
                                   case['directory'], request_prefix=case_id)
        except (OSError, ValueError, KeyError, TypeError, RuntimeError, json.JSONDecodeError) as error:
            results[case_id] = {'assertions': [_failed_assertion('slider-drag', None, case_id, error)],
                                'batch_manifest': None}
            continue
        start = len(all_items)
        all_items.extend(items)
        prepared_cases.append({**case, 'final_action': action, 'items': items,
                               'slice': slice(start, len(all_items))})

    if not all_items:
        return results

    manifest_path = group_directory/'fresh-batch.json'
    timeout = max(VERIFIER_MIN_TIMEOUT_SECONDS, len(all_items) * VERIFIER_REQUEST_TIMEOUT_SECONDS)
    try:
        observations = _batch(binary, all_items, group_directory, max_memory_mb, cohort, timeout=timeout)
    except CohortStopped:
        raise
    except (OSError, ValueError, KeyError, TypeError, RuntimeError, json.JSONDecodeError,
            subprocess.TimeoutExpired) as error:
        kind = ('memory_guard' if isinstance(error, MemoryGuardExceeded)
                else 'batch_stopped' if isinstance(error, BatchStopped) else 'verification')
        for case in prepared_cases:
            results[case['case_id']] = {
                'assertions': [_failed_assertion(case['final_action'], item['record']['source'],
                                                 case['case_id'], error, kind)
                               for item in case['items']],
                'batch_manifest': manifest_path}
        return results

    for case in prepared_cases:
        assertions = []
        for item, data in zip(case['items'], observations[case['slice']], strict=True):
            try:
                assertions.append(_compare(item, data, case['native_result'], case['final_action']))
            except (OSError, ValueError, KeyError, TypeError) as error:
                assertions.append(_failed_assertion(case['final_action'], item['record']['source'],
                                                    case['case_id'], error))
        results[case['case_id']] = {'assertions': assertions, 'batch_manifest': manifest_path}
    return results


def replay_images(native_result, inputs, photos, final_action, binary, directory,
                  max_memory_mb=None, *, cohort=None, batch=False):
    """Compare checked final photos with their captures and fresh independent renders."""
    prepared = _prepare_items(native_result, inputs, photos, directory)
    if batch:
        observations = _batch(binary, prepared, directory, max_memory_mb, cohort)
    else:
        assertions = []
        for index, item in enumerate(prepared):
            _quiet(cohort)
            command = [str(binary), item['source'], str(directory/f'fresh-{index:02}'), '--warm', '0',
                       '--settings-snapshot', str(item['snapshot_path']), '--goldens', str(item['golden_dir'])]
            fresh = run_captured(command,
                limit_bytes=None if max_memory_mb is None else max_memory_mb*1024*1024,
                samples=directory/f'fresh-{index:02}.memory.jsonl', **_callbacks(cohort))
            item['events_path'].write_text(fresh.stdout)
            (directory/f'fresh-{index:02}.stderr').write_text(fresh.stderr)
            if fresh.returncode:
                raise ValueError(f'fresh render {index} exited with status {fresh.returncode}; inspect stderr')
            assertions.append(_compare(item, events(fresh.stdout), native_result, final_action))
        return assertions
    return [_compare(item, data, native_result, final_action)
            for item, data in zip(prepared, observations, strict=True)]
