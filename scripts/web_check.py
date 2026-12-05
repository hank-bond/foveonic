#!/usr/bin/env python3
"""Check the browser build: export one photo per camera family and compare it with a native export, open a memory card's folder tree, measure frame pacing while photos load, then open large photos in a row and record the peak heap."""

import argparse
import json
import os
import pathlib
import shutil
import subprocess

import web_build

ROOT = pathlib.Path(__file__).resolve().parent.parent
DRIVER = ROOT / "scripts" / "web_browser.mjs"
DEFAULT_PHOTOS = ROOT / ".local" / "example-photographs"
DEFAULT_EVIDENCE = ROOT / ".local" / "web-check"
# Playwright's Chrome for Testing, where its installer puts it on macOS.
DEFAULT_BROWSER = pathlib.Path.home().joinpath(
    "Library/Caches/ms-playwright/chromium-1248/chrome-mac-arm64",
    "Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
)


# Measured on an Apple M1 Pro with default settings and As Shot white balance
# and color mode. Browser and native shader compilers round differently, so
# Merrill and Quattro exports may differ by up to these levels.
# (photo, largest fraction of compared bytes that differ, largest difference of 255)
# The browser lists photos by name and Process exports the current one, so
# this order lets the check step from each photo to the next.
PHOTOS = (
    ("dp1.x3f", 0.0, 0),
    ("dp3-quattro.x3f", 0.0025, 9),
    ("merrill-hazy-coast.x3f", 0.0002, 14),
)
# The window the driver opens is 1500 by 1000 pixels, which fixes these toolbar positions.
DESTINATION_BUTTON = [217, 20]
# The toolbar widens once the destination is named.
PROCESS_BUTTON = [503, 20]
# Opened one after another, these must fit the 4 GiB module heap. Listed in
# the browser's order, so each heap reading belongs to the photo named here.
LARGE_PHOTOS = (
    "dp0-quattro.x3f",
    "dp2-quattro.x3f",
    "dp3-quattro-iso800.x3f",
    "dp3-quattro.x3f",
    "merrill-hazy-coast.x3f",
    "sd-quattro-h.x3f",
    "sd-quattro.x3f",
    "sunlit-metal-latch.x3f",
)
# A card as a camera writes it, built in the page's private storage, since
# nothing can answer the folder picker. Opening its root must find the photo
# in its subfolder, which the export then proves.
CARD_PHOTO = "dp1.x3f"
CARD_EXPORT = "SDIM0001.jpg"
CARD = f"""(async () => {{
  const storage = await navigator.storage.getDirectory();
  const card = await storage.getDirectoryHandle("Untitled", {{ create: true }});
  const dcim = await card.getDirectoryHandle("DCIM", {{ create: true }});
  const roll = await dcim.getDirectoryHandle("100SIGMA", {{ create: true }});
  const writer = await (await roll.getFileHandle("SDIM0001.X3F", {{ create: true }})).createWritable();
  await writer.write(await (await fetch("/photos/{CARD_PHOTO}")).blob());
  await writer.close();
  await window.foveonicOpenDirectory(card);
}})()"""
# The interface shares the page's one thread with every task, so it must keep
# drawing while photos load. Each interaction reports its frame rate and
# longest gap between frames, as latency evidence rather than a pass or fail.
# The whole example folder, owner photographs and fetched samples together.
# Smaller folders, such as the fourteen owner photographs alone, did not show
# the background stalls this phase was added for.
FRAME_PHOTOS = (
    "blue-parking-sign.x3f",
    "dp0-quattro.x3f",
    "dp1-quattro-pblog.x3f",
    "dp1.x3f",
    "dp1s.x3f",
    "dp2-dpreview.x3f",
    "dp2-quattro.x3f",
    "dp3-merrill-low.x3f",
    "dp3-merrill-medium.x3f",
    "dp3-quattro-iso800.x3f",
    "dp3-quattro.x3f",
    "glossy-leaves-and-buds.x3f",
    "low-light-speaker-and-desk.x3f",
    "low-light-spider-and-web.x3f",
    "merrill-hazy-coast.x3f",
    "paper-and-recycling-can.x3f",
    "rocks-and-tree-shadows.x3f",
    "sd-quattro-h.x3f",
    "sd-quattro.x3f",
    "sd1-merrill-low.x3f",
    "sd10.x3f",
    "sd14.x3f",
    "sd15.x3f",
    "sd9.x3f",
    "sunlit-hat-bracket-0ev.x3f",
    "sunlit-hat-bracket-minus2ev.x3f",
    "sunlit-hat-bracket-plus2ev.x3f",
    "sunlit-metal-latch.x3f",
    "sunlit-red-flower.x3f",
    "turquoise-still-life.x3f",
    "yellow-flowers-and-stroller.x3f",
)
# Read and restart the page's frame-gap counter.
FRAME_GAPS = """(() => {
  const gaps = window.foveonicFrameGaps;
  const reading = { fps: gaps.frames / ((performance.now() - gaps.began) / 1000), longest: gaps.longest, over: gaps.over };
  gaps.reset();
  return reading;
})()"""
# Pointer sweeps over the browser grid. Headless Chrome slows the frames of a
# page left without input, so measured interactions keep the pointer moving.
GRID_SWEEP = ([40, 130, 200, 740], [200, 740, 40, 130])
SWEEP_STEPS = 30
POINTER_PACE_MS = 16
WHEEL_STEPS = 25
WHEEL_DELTA = 120
SCROLL_POINT = [110, 450]
PANEL_SWEEP = [1200, 80, 1450, 780]
SCOPES_HEADER = [1223, 303]
HEAP_LIMIT_BYTES = 4 << 30
HEAP = "window.foveonicHeapBytes()"
STARTUP_MS = 12_000
OPEN_MS = 20_000
DESTINATION_MS = 1_000
EXPORT_TIMEOUT_MS = 300_000


def native_exports(photos: list[pathlib.Path], output: pathlib.Path) -> None:
    subprocess.run(["cargo", "build", "--locked", "-p", "foveonic", "--bin", "foveonic"], cwd=ROOT, check=True)
    renderer = web_build.target_directory() / "debug" / "foveonic"
    output.mkdir(parents=True, exist_ok=True)
    for photo in photos:
        subprocess.run([str(renderer), "render", str(photo), str(output / f"{photo.stem}.jpg")], cwd=ROOT, check=True)


def steps(native: pathlib.Path) -> list[dict]:
    checks = []
    for index, (name, differing, largest) in enumerate(PHOTOS):
        stem = pathlib.Path(name).stem
        export = f"{stem}.jpg"
        if index:
            checks += [{"key": "ArrowRight"}, {"wait": OPEN_MS}]
        checks += [
            {"shot": stem},
            {"click": PROCESS_BUTTON},
            {"download": export, "timeout": EXPORT_TIMEOUT_MS},
            {"compare": export, "with": str(native / export), "differing": differing, "largest": largest},
        ]
    return [
        {"wait": STARTUP_MS},
        {"files": True},
        {"wait": OPEN_MS},
        {"click": DESTINATION_BUTTON},
        {"wait": DESTINATION_MS},
        *checks,
    ]


def card_steps() -> list[dict]:
    return [
        {"wait": STARTUP_MS},
        {"evaluate": CARD, "label": "card"},
        {"wait": OPEN_MS},
        {"click": DESTINATION_BUTTON},
        {"wait": DESTINATION_MS},
        {"shot": "card"},
        {"click": PROCESS_BUTTON},
        {"download": CARD_EXPORT, "timeout": EXPORT_TIMEOUT_MS},
    ]


def sweeps(count: int) -> list[dict]:
    return [{"move": GRID_SWEEP[at % 2], "count": SWEEP_STEPS, "pace": POINTER_PACE_MS} for at in range(count)]


def measured(interaction: str) -> dict:
    return {"evaluate": FRAME_GAPS, "label": f"frames {interaction}"}


def scroll(delta: int) -> dict:
    return {"wheel": [*SCROLL_POINT, delta], "count": WHEEL_STEPS, "pace": POINTER_PACE_MS}


def smoothness_steps() -> list[dict]:
    panel = {"move": PANEL_SWEEP, "count": SWEEP_STEPS, "pace": POINTER_PACE_MS}
    return [
        {"wait": STARTUP_MS},
        {"evaluate": FRAME_GAPS, "label": "reset frame gaps"},
        {"files": True},
        *sweeps(10),
        measured("opening a folder"),
        scroll(WHEEL_DELTA),
        scroll(-WHEEL_DELTA),
        measured("scrolling the browser"),
        panel,
        measured("hovering the panels"),
        {"click": SCOPES_HEADER},
        panel,
        {"click": SCOPES_HEADER},
        panel,
        measured("folding a panel"),
        {"key": "ArrowRight"},
        *sweeps(6),
        measured("opening the next photo"),
    ]


def measure_frames(arguments, photos: list[pathlib.Path]) -> None:
    planned = smoothness_steps()
    output = drive(arguments, arguments.evidence / "smoothness", planned, photos)
    readings = {line.split(": ", 1)[0]: json.loads(line.split(": ", 1)[1])
                for line in output.splitlines() if line.startswith("frames ")}
    if len(readings) != sum(step.get("label", "").startswith("frames ") for step in planned):
        raise SystemExit(f"the page did not report frame gaps for every interaction: {readings}")
    for label, reading in readings.items():
        print(f"{label}: {reading['fps']:.0f} frames per second, longest gap {reading['longest']:.0f} ms")
    (arguments.evidence / "frames.json").write_text(json.dumps(readings))


def memory_steps() -> list[dict]:
    opened = [{"wait": OPEN_MS}, {"evaluate": HEAP, "label": "heap"}]
    return [
        {"wait": STARTUP_MS},
        {"files": True},
        *opened,
        *[step for _ in LARGE_PHOTOS[1:] for step in ({"key": "ArrowRight"}, *opened)],
        {"shot": "last"},
    ]


def drive(arguments, evidence: pathlib.Path, steps: list[dict], photos: list[pathlib.Path]) -> str:
    evidence.mkdir(parents=True, exist_ok=True)
    step_file = evidence / "steps.json"
    step_file.write_text(json.dumps(steps, indent=1))
    run = subprocess.run(
        ["node", str(DRIVER), str(arguments.browser), str(arguments.build), str(evidence),
         f"--steps={step_file}", *map(str, photos)],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    print(run.stdout, end="")
    if run.returncode:
        raise SystemExit(f"{evidence.name} check failed\n{run.stderr}")
    return run.stdout


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser", type=pathlib.Path, default=os.environ.get("FOVEONIC_CHROME", DEFAULT_BROWSER),
                        help="a Chromium-family browser with WebGPU and JSPI (FOVEONIC_CHROME)")
    parser.add_argument("--photos", type=pathlib.Path, default=DEFAULT_PHOTOS)
    parser.add_argument("--evidence", type=pathlib.Path, default=DEFAULT_EVIDENCE)
    parser.add_argument("--build", type=pathlib.Path, default=web_build.DEFAULT_OUTPUT)
    parser.add_argument("--bindgen", type=pathlib.Path, default=web_build.DEFAULT_BINDGEN)
    parser.add_argument("--skip-build", action="store_true", help="check the existing build")
    arguments = parser.parse_args()
    photos = [arguments.photos / name for name, _, _ in PHOTOS]
    large = [arguments.photos / name for name in LARGE_PHOTOS]
    framed = [arguments.photos / name for name in FRAME_PHOTOS]
    if missing := [str(photo) for photo in photos + large + framed if not photo.is_file()]:
        raise SystemExit(f"missing photos: {', '.join(missing)}")
    if not arguments.skip_build:
        web_build.build(arguments.build, arguments.bindgen)
    shutil.rmtree(arguments.evidence, ignore_errors=True)
    native = arguments.evidence / "native"
    native_exports(photos, native)
    drive(arguments, arguments.evidence / "exports", steps(native), photos)
    drive(arguments, arguments.evidence / "card", card_steps(), [arguments.photos / CARD_PHOTO])
    measure_frames(arguments, framed)
    output = drive(arguments, arguments.evidence / "memory", memory_steps(), large)
    readings = [line.split(": ", 1)[1] for line in output.splitlines() if line.startswith("heap: ")]
    if len(readings) != len(LARGE_PHOTOS) or not all(reading.isdigit() for reading in readings):
        raise SystemExit(f"the page reported no heap size for every photo: {readings}")
    heaps = [int(reading) for reading in readings]
    if max(heaps) >= HEAP_LIMIT_BYTES:
        raise SystemExit(f"the heap reached {max(heaps)} bytes")
    print(f"peak heap after each photo: {', '.join(f'{heap / 2**20:.0f} MiB' for heap in heaps)}")
    (arguments.evidence / "heap.json").write_text(json.dumps({"photos": LARGE_PHOTOS, "heap_bytes": heaps}))


if __name__ == "__main__":
    main()
