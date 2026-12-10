"""Verify an installed release's Finder preview reads the application's settings file.

Previews one Merrill original twice through Quick Look, once with camera defaults and
once with settings that choose a preset without color, and requires the second preview
to lose its color. The settings file is the one the source names, so the check follows
each new settings version. The person's own settings file is restored afterwards.
"""

import argparse
from datetime import datetime
import json
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
SHARED_SETTINGS = ROOT / 'crates/foveonic/src/shared_settings.rs'
WITHOUT_COLOR = ROOT / 'crates/foveonic-quicklook/tests/fixtures/finder-preview-without-color.json'
PREVIEW_EXTENSION = 'org.foveonic.foveonic.preview'
# Pixels whose channels move by more than this from the screen without a preview show the photograph.
CHANGED = 24
# The camera preview must cover at least this share of the screen.
MINIMUM_AREA = 0.05
# The preview without color must show over at least this share of the camera preview's area.
MINIMUM_OVERLAP = 0.9
# The preview without color must keep less than this share of the camera preview's color.
COLOR_LEFT = 0.35


def settings_file(home):
    """The settings file of the default application identity, as the source names it."""
    source = SHARED_SETTINGS.read_text()
    def constant(name):
        return re.search(rf'pub const {name}: &str = "([^"]+)";', source).group(1)
    storage = constant('MACOS_STORAGE')
    return Path(home) / storage / constant('DEFAULT_APP_ID') / constant('FILE')


def read_bmp(data):
    """Width, height and rows of RGB pixels from an uncompressed 24- or 32-bit BMP."""
    if data[:2] != b'BM':
        raise ValueError('not a BMP')
    offset, = struct.unpack_from('<I', data, 10)
    width, height = struct.unpack_from('<ii', data, 18)
    bits, = struct.unpack_from('<H', data, 28)
    if bits not in (24, 32):
        raise ValueError(f'unsupported BMP depth {bits}')
    step = bits // 8
    stride = (width * step + 3) & ~3
    rows = []
    for row in range(abs(height)):
        start = offset + row * stride
        line = data[start:start + width * step]
        rows.append([(line[i + 2], line[i + 1], line[i]) for i in range(0, len(line), step)])
    if height > 0:
        rows.reverse()
    return width, abs(height), rows


def compare(empty, camera, without_color):
    """Where the camera preview shows on the otherwise `empty` screen, whether the
    preview without color shows there too and how much color each holds."""
    def changed(pixel, before):
        return sum(abs(a - b) for a, b in zip(pixel, before)) > CHANGED
    area = shown = 0
    color = [0, 0]
    for rows in zip(empty, camera, without_color):
        for before, first, second in zip(*rows):
            if not changed(first, before):
                continue
            area += 1
            shown += changed(second, before)
            color[0] += max(first) - min(first)
            color[1] += max(second) - min(second)
    pixels = sum(len(row) for row in empty)
    report = {'camera_area': area / pixels if pixels else 0.,
              'without_color_shown': shown / area if area else 0.,
              'camera_color': color[0] / area if area else 0.,
              'without_color_color': color[1] / area if area else 0.}
    if report['camera_area'] < MINIMUM_AREA:
        report['failure'] = 'the camera preview did not show'
    elif report['without_color_shown'] < MINIMUM_OVERLAP:
        report['failure'] = 'the preview without color did not show'
    elif report['without_color_color'] >= COLOR_LEFT * report['camera_color']:
        report['failure'] = 'the preview chosen without color kept its color: its settings were not read'
    return report


def registered_extensions():
    """Paths of every registered copy of the preview extension."""
    listing = subprocess.run(['pluginkit', '-m', '-v', '-A', '-i', PREVIEW_EXTENSION],
                             capture_output=True, text=True).stdout
    return re.findall(r'\t(/\S.*\.appex)$', listing, re.M)


def screen(path, source=None, wait=0.):
    """The screen, downsized, while Quick Look previews `source`, or with no preview."""
    subprocess.run(['pkill', '-x', 'qlmanage'])
    preview = source and subprocess.Popen(['qlmanage', '-p', str(source)],
                                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        time.sleep(wait)
        subprocess.run(['screencapture', '-x', str(path)], check=True)
    finally:
        if preview:
            preview.terminate()
            preview.wait()
    bmp = path.with_suffix('.bmp')
    subprocess.run(['sips', '-Z', '800', '-s', 'format', 'bmp', str(path), '--out', str(bmp)],
                   check=True, capture_output=True)
    return read_bmp(bmp.read_bytes())[2]


def launches(start):
    """Paths of the preview extensions launched since `start`, one per launch."""
    log = subprocess.run(
        ['log', 'show', '--start', start, '--style', 'compact', '--predicate',
         'process == "FoveonicPreview" AND eventMessage CONTAINS "launched"'],
        capture_output=True, text=True).stdout
    return re.findall(r'Extension `(.+?)/Contents/MacOS/FoveonicPreview`', log)


def verify(app, source, directory, wait):
    app = app.resolve()
    directory.mkdir(parents=True)
    report = {'app': str(app), 'source': str(source)}
    extensions = registered_extensions()
    report['extensions'] = extensions
    if not extensions:
        report['failure'] = 'the candidate\'s preview is not registered: launch the app once'
        return report
    if [path for path in extensions if not path.startswith(str(app) + '/')]:
        report['failure'] = 'another Foveonic preview extension is registered; register only the candidate'
        return report
    if subprocess.run(['pgrep', '-x', 'foveonic-gui'], capture_output=True).returncode == 0:
        report['failure'] = 'quit Foveonic first: it would save over the settings under test'
        return report

    settings = settings_file(Path.home())
    report['settings_file'] = str(settings)
    backup = directory / 'settings-before.json'
    existed = settings.exists()
    if existed:
        shutil.copy2(settings, backup)
    empty = screen(directory / 'empty.png')
    start = datetime.now().strftime('%Y-%m-%d %H:%M:%S')
    try:
        # Without a settings file the preview uses camera defaults, whatever the format.
        settings.unlink(missing_ok=True)
        camera = screen(directory / 'camera.png', source, wait)
        settings.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(WITHOUT_COLOR, settings)
        without_color = screen(directory / 'without-color.png', source, wait)
    finally:
        if existed:
            shutil.copy2(backup, settings)
        else:
            settings.unlink(missing_ok=True)
    report.update(compare(empty, camera, without_color))
    ran = launches(start)
    report['launched'] = ran
    candidate = str(app / 'Contents/PlugIns/FoveonicPreview.appex')
    if 'failure' not in report and (len(ran) < 2 or set(ran) != {candidate}):
        report['failure'] = 'the previews that ran were not both the candidate\'s'
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--app', type=Path, default=Path('/Applications/Foveonic.app'))
    parser.add_argument('--source', type=Path,
                        default=ROOT / '.local/example-photographs/blue-parking-sign.x3f')
    parser.add_argument('--directory', type=Path, required=True)
    parser.add_argument('--wait', type=float, default=12., help='seconds to let each preview render')
    arguments = parser.parse_args()
    if sys.platform != 'darwin':
        parser.error('Finder previews exist only on macOS')
    if arguments.directory.exists():
        parser.error(f'{arguments.directory} exists: give a new directory for this run')
    report = verify(arguments.app, arguments.source.resolve(), arguments.directory, arguments.wait)
    (arguments.directory / 'result.json').write_text(json.dumps(report, indent=2))
    print(json.dumps(report, indent=2))
    return 1 if 'failure' in report else 0


if __name__ == '__main__':
    sys.exit(main())
