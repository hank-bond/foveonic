"""Render the same cases with two renderers and compare their floating samples and exported TIFFs.

Unlike `pipeline_benchmark.py`, this records no timing, so it runs while other
work uses the machine. It answers one question: are whole renders byte-identical?

    python3 scripts/profiling/render_fingerprints.py --cases RENDER_CASES.json \\
        --source-dir .local/example-photographs --directory NEW_DIR \\
        before=PATH/TO/profile_pipeline after=PATH/TO/profile_pipeline

The render cases come from `prepare_inputs.py`. Each is rendered at Full and
Fast in Quality and Speed. `--source-dir` adds Merrill Medium and Low cases and
edited and monochrome variants of one original per family. Rendered files are
deleted after hashing.
"""
import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

PLAIN = ['--wb', 'Sunlight', '--mode', 'Standard']
EDITED = PLAIN + ['--tone-method', 'universal', '--base-response', 'natural', '--local-contrast', '0.2',
                  '--whites', '-1', '--dehaze', '35', '--haze-color', 'auto']
MONOCHROME = PLAIN + ['--rendering', 'monochrome']
SIZES = [('dp3-merrill-medium', 'merrill', 'medium'), ('dp3-merrill-low', 'merrill', 'low')]
VARIED = [('blue-parking-sign', 'merrill', 'high'), ('dp3-merrill-medium', 'merrill', 'medium'),
          ('dp2-quattro', 'quattro', 'high'), ('sd14', 'classic', 'high')]


def cases(path, source_dir):
    result = json.loads(Path(path).read_text())
    if source_dir:
        source = Path(source_dir)
        for name, family, size in SIZES:
            result.append({'label': name, 'family': family, 'raw_size': size,
                           'source': str(source / f'{name}.x3f'), 'options': PLAIN})
        for name, family, size in VARIED:
            for label, options in [('edited', EDITED), ('mono', MONOCHROME)]:
                result.append({'label': f'{name}-{label}', 'family': family, 'raw_size': size,
                               'source': str(source / f'{name}.x3f'), 'options': options})
    return result


def fingerprint(binary, case, resolution, quality, directory):
    work = Path(tempfile.mkdtemp(dir=directory))
    try:
        run = subprocess.run([binary, case['source'], str(work / 'out'), '--warm', '0',
                              '--goldens', str(work / 'floats'), '--resolution', resolution,
                              '--processing-quality', quality, '--profile', 'off', *case['options']],
                             capture_output=True, text=True)
        files = sorted((work / 'floats').glob('*.f32')) + sorted((work / 'out').glob('*.tif*'))
        if run.returncode or len(files) < 2:
            return None, run.stderr[-500:]
        return [hashlib.sha256(f.read_bytes()).hexdigest() for f in files], None
    finally:
        shutil.rmtree(work)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--cases', required=True)
    parser.add_argument('--source-dir')
    parser.add_argument('--directory', required=True, type=Path)
    parser.add_argument('renderers', nargs=2, help='NAME=PATH for each renderer')
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=False)
    renderers = dict(arg.split('=', 1) for arg in args.renderers)
    report, failed = {}, False
    for case in cases(args.cases, args.source_dir):
        for resolution in ['full', 'fast']:
            for quality in ['quality', 'speed']:
                key = f"{case['label']}-{resolution}-{quality}"
                row = {}
                for name, binary in renderers.items():
                    hashes, error = fingerprint(binary, case, resolution, quality, args.directory)
                    row[name] = hashes or {'error': error}
                same = all(isinstance(v, list) for v in row.values()) and len({json.dumps(v) for v in row.values()}) == 1
                failed |= not same
                report[key] = row
                print(('same    ' if same else 'DIFFERS ') + key, flush=True)
    (args.directory / 'fingerprints.json').write_text(json.dumps(report, indent=1))
    print(f"{sum(len({json.dumps(v) for v in r.values()}) == 1 for r in report.values())} of {len(report)} identical")
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
