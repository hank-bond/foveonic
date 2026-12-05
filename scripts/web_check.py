#!/usr/bin/env python3
"""Check the browser build: start it, open one photo per camera family, export JPEGs and compare them with native exports."""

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
    if missing := [str(photo) for photo in photos if not photo.is_file()]:
        raise SystemExit(f"missing photos: {', '.join(missing)}")
    if not arguments.skip_build:
        web_build.build(arguments.build, arguments.bindgen)
    shutil.rmtree(arguments.evidence, ignore_errors=True)
    native = arguments.evidence / "native"
    native_exports(photos, native)
    step_file = arguments.evidence / "steps.json"
    step_file.write_text(json.dumps(steps(native), indent=1))
    subprocess.run(
        ["node", str(DRIVER), str(arguments.browser), str(arguments.build), str(arguments.evidence),
         f"--steps={step_file}", *map(str, photos)],
        cwd=ROOT,
        check=True,
    )


if __name__ == "__main__":
    main()
