"""Render the same cases with two revisions and compare their floating samples and exported TIFFs.

Unlike `pipeline_benchmark.py`, this records no timing, so it runs while other
work uses the machine. It answers one question: are whole renders byte-identical?

    python3 scripts/profiling/render_fingerprints.py --cases RENDER_CASES.json \\
        --cases FINGERPRINT_CASES.json --directory NEW_DIR before=REVISION after=worktree

Resolve the case files from the tracked recipes with `prepare_inputs.py`. Each
renderer is built from its revision by `pipeline_benchmark.py`, or from the
working tree, and copied into the directory so it cannot change during the
run. Each case renders at Full and Fast in Quality and Speed, where the case
declares them. The report records each renderer's source revision and binary
hash and each original's hash. Rendered files are deleted after hashing.
"""
import argparse
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from file_hash import digest
from pipeline_benchmark import build
from render_matrix import render_arguments

RESOLUTIONS = ('full', 'fast')
QUALITIES = ('quality', 'speed')


def fingerprint(binary, case, resolution, quality, directory):
    work = Path(tempfile.mkdtemp(dir=directory))
    try:
        arguments = render_arguments({**case, 'resolution': resolution, 'processing_quality': quality},
                                     work / 'settings.json')
        run = subprocess.run([str(binary), case['source'], str(work / 'out'), '--warm', '0',
                              '--goldens', str(work / 'floats'), *arguments],
                             capture_output=True, text=True)
        files = sorted((work / 'floats').glob('*.f32')) + sorted((work / 'out').glob('*.tif*'))
        if run.returncode or len(files) < 2:
            return None, run.stderr[-500:]
        return [digest(path) for path in files], None
    finally:
        shutil.rmtree(work)


def compare(case_files, directory, renderers):
    """Render every case with each renderer; return the report and how many renders matched."""
    cases = [case for path in case_files for case in json.loads(Path(path).read_text())]
    # A repeated label would overwrite one report row while both counted as matched.
    labels = [case['label'] for case in cases]
    repeated = sorted({label for label in labels if labels.count(label) > 1})
    if repeated:
        raise ValueError('case files repeat a label: ' + ', '.join(repeated))
    directory.mkdir(parents=True, exist_ok=False)
    binaries, report = {}, {'renderers': {}, 'sources': {}, 'cases': {}}
    for name, (binary, revision) in renderers.items():
        binaries[name] = directory / name / binary.name
        binaries[name].parent.mkdir()
        shutil.copy2(binary, binaries[name])
        report['renderers'][name] = {'source_revision': revision, 'binary_sha256': digest(binaries[name])}
    for case in cases:
        report['sources'][case['source']] = digest(case['source'])
    matched = 0
    for case in cases:
        for resolution in [r for r in RESOLUTIONS if r in case.get('resolutions', RESOLUTIONS)]:
            for quality in [q for q in QUALITIES if q in case.get('processing_qualities', QUALITIES)]:
                key = f"{case['label']}-{resolution}-{quality}"
                row = {}
                for name, binary in binaries.items():
                    hashes, error = fingerprint(binary, case, resolution, quality, directory)
                    row[name] = hashes or {'error': error}
                same = (all(isinstance(value, list) for value in row.values())
                        and len({json.dumps(value) for value in row.values()}) == 1)
                matched += same
                report['cases'][key] = row
                print(('same    ' if same else 'DIFFERS ') + key, flush=True)
    changed = [path for path, checksum in report['sources'].items() if digest(path) != checksum]
    changed += [name for name, binary in binaries.items()
                if digest(binary) != report['renderers'][name]['binary_sha256']]
    if changed:
        raise ValueError('inputs changed during the run: ' + ', '.join(changed))
    (directory / 'fingerprints.json').write_text(json.dumps(report, indent=1) + '\n')
    return report, matched


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--cases', required=True, action='append', help='prepared case file; repeatable')
    parser.add_argument('--directory', required=True, type=Path, help='new directory for the report')
    parser.add_argument('renderers', nargs=2, help='NAME=REVISION for each renderer; REVISION may be worktree')
    args = parser.parse_args()
    renderers = {}
    for argument in args.renderers:
        name, separator, revision = argument.partition('=')
        if not separator or not name or name in renderers:
            parser.error(f'{argument}: expected a distinct NAME=REVISION')
        renderers[name] = build(revision)
    report, matched = compare(args.cases, args.directory, renderers)
    print(f"{matched} of {len(report['cases'])} identical")
    return 0 if matched == len(report['cases']) else 1


if __name__ == '__main__':
    sys.exit(main())
