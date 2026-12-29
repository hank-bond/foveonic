#!/usr/bin/env python3
"""Check the browser build: confirm a browser without JSPI sees the unsupported message without loading the interface, that reloads come from the service worker's cache and pick up a new build, export one photo per camera family and compare it with a native export, open a memory card's folder tree, check where editing recipes are kept, measure frame pacing while photos load, then open large photos in a row and record the peak heap."""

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
# Playwright installs Chrome for Testing in versioned folders here, on macOS and Linux.
PLAYWRIGHT_CACHES = (pathlib.Path.home() / "Library/Caches/ms-playwright", pathlib.Path.home() / ".cache/ms-playwright")
CHROME_FOR_TESTING = (
    "chromium-*/chrome-mac*/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
    "chromium-*/chrome-linux*/chrome",
)


# Measured on an Apple M1 Pro with default settings and As Shot white balance
# and color mode. Browser and native shader compilers round differently, so
# Merrill and Quattro exports may differ by up to these levels.
# (photo, largest fraction of compared bytes that differ, largest difference of 255)
# The browser lists photos by name and Process exports the current one, so
# this order lets the check step from each photo to the next.
PHOTOS = (
    ("dp1.x3f", 0.00011, 3),
    ("dp3-quattro.x3f", 0.0025, 9),
    ("merrill-hazy-coast.x3f", 0.0003, 7),
)
# The page shows the interface's observed controls once asked, so steps find
# buttons by label and wait until the photo they opened is shown.
STARTED = [
    {"until": "window.foveonicReady"},
    {"evaluate": "window.foveonicObserve()", "label": "observe controls"},
    {"until": "window.foveonicControls()?.buttons.length"},
]
DESTINATION = "Destination…"
PROCESS = "Process"
SCOPES = "Scopes"
# Opened one after another, these must keep the heap within the build's system-memory limit. Listed in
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
CARD_PHOTO_NAME = "SDIM0001.X3F"
CARD_EXPORT = "SDIM0001.jpg"
CARD = f"""(async () => {{
  const storage = await navigator.storage.getDirectory();
  const card = await storage.getDirectoryHandle("Untitled", {{ create: true }});
  const dcim = await card.getDirectoryHandle("DCIM", {{ create: true }});
  const roll = await dcim.getDirectoryHandle("100SIGMA", {{ create: true }});
  const writer = await (await roll.getFileHandle("{CARD_PHOTO_NAME}", {{ create: true }})).createWritable();
  await writer.write(await (await fetch("/photos/{CARD_PHOTO}")).blob());
  await writer.close();
  await window.foveonicOpenDirectory(card);
}})()"""
# Recipes beside photos: a folder the page may write keeps them, and photos
# picked one by one read a picked recipe and keep edits in page storage. The
# first check edits a photo in a writable folder and reads the recipe file it
# wrote; the second opens a folder and a pick holding that recipe.
RECIPE_NAME = f"{CARD_PHOTO_NAME}.json"
PICKED_RECIPE = f"{CARD_PHOTO}.json"
# Each check edits one photo, so both ends of the observed range must agree.
WARMTH = ("window.foveonicControls()?.controls.find(c => c.label === 'Warmth' && c.visible && c.enabled"
          " && !c.mixed && c.values && c.values[0] === c.values[1])")
WARMTH_AMOUNT = f"({WARMTH})?.values[0]"
# Drags the warmth slider, which shows without scrolling the panel, from its middle to this fraction of its width.
def drag_warmth(fraction: float) -> dict:
    return {"drag": f"(c => [(c.slider[0] + c.slider[2]) / 2, (c.slider[1] + c.slider[3]) / 2, "
                    f"c.slider[0] + {fraction} * (c.slider[2] - c.slider[0]), (c.slider[1] + c.slider[3]) / 2])({WARMTH})"}
def warmth_is(value: float | str) -> dict:
    return {"until": f"Math.abs({WARMTH_AMOUNT} - {value}) < 1e-6"}
# Makes a folder in the page's private storage holding the card photo and,
# when given, its recipe, then opens it. Such a folder is writable.
def records_folder(name: str, recipe: str | None) -> str:
    write_recipe = "" if recipe is None else f"""
  const edits = await folder.getDirectoryHandle("foveonic", {{ create: true }});
  const recipes = await edits.getDirectoryHandle("v3", {{ create: true }});
  const recipe = await (await recipes.getFileHandle("{RECIPE_NAME}", {{ create: true }})).createWritable();
  await recipe.write({json.dumps(recipe)});
  await recipe.close();"""
    return f"""(async () => {{
  const storage = await navigator.storage.getDirectory();
  await storage.removeEntry("{name}", {{ recursive: true }}).catch(() => {{}});
  const folder = await storage.getDirectoryHandle("{name}", {{ create: true }});
  const writer = await (await folder.getFileHandle("{CARD_PHOTO_NAME}", {{ create: true }})).createWritable();
  await writer.write(await (await fetch("/photos/{CARD_PHOTO}")).blob());
  await writer.close();{write_recipe}
  await window.foveonicOpenDirectory(folder);
}})()"""
# The recipe file the page wrote in a folder, once it exists.
def written_recipe(folder: str) -> str:
    return f"""(async () => {{
  const folder = await (await navigator.storage.getDirectory()).getDirectoryHandle("{folder}");
  const edits = await folder.getDirectoryHandle("foveonic").catch(() => null);
  const recipes = await edits?.getDirectoryHandle("v3").catch(() => null);
  const file = await recipes?.getFileHandle("{RECIPE_NAME}").catch(() => null);
  return file ? await (await file.getFile()).text() : null;
}})()"""


# Page storage keeps a picked photo's recipe under its name, size and modification time.
def page_recipe(prefix: str = "foveonic:") -> str:
    return (f"Object.keys(localStorage).filter(key => key.startsWith('{prefix}recipe.v3:{CARD_PHOTO}:'))"
            ".map(key => localStorage.getItem(key))[0] ?? null")


def writable_steps() -> list[dict]:
    return [
        *STARTED,
        {"evaluate": records_folder("Writable", None), "label": "writable folder"},
        shown(CARD_PHOTO_NAME),
        {"until": WARMTH},
        drag_warmth(0.75),
        {"until": written_recipe("Writable"), "label": "recipe file"},
        {"evaluate": written_recipe("Writable"), "label": "written recipe"},
        {"evaluate": WARMTH_AMOUNT, "label": "edited warmth"},
    ]


def picked_steps(recipe: str, warmth: float) -> list[dict]:
    return [
        *STARTED,
        {"evaluate": records_folder("Edited", recipe), "label": "folder with a recipe"},
        shown(CARD_PHOTO_NAME),
        warmth_is(warmth),
        {"files": True},
        shown(CARD_PHOTO),
        warmth_is(warmth),
        {"evaluate": f"if ({page_recipe()} !== null) throw new Error('page storage already held the recipe')",
         "label": "page storage empty"},
        drag_warmth(0.25),
        {"until": f"(stored => stored && stored !== {json.dumps(recipe)})({page_recipe()})"},
    ]


# The page remembers the folder it opened. Private-storage folders stay
# writable, so a reload reopens it at once and an edit still reaches its files.
REMEMBERED_FOLDER = "Remembered"
def remembered(prefix: str = "foveonic:") -> str:
    """The name of the folder a build remembers, by the prefix of its page storage."""
    return f"""new Promise((resolve) => {{
  const opening = indexedDB.open("{prefix}folders");
  opening.onsuccess = () => {{
    const request = opening.result.transaction("folders").objectStore("folders").get("last");
    request.onsuccess = () => resolve(request.result?.name);
  }};
  opening.onupgradeneeded = () => opening.result.createObjectStore("folders");
  opening.onerror = () => resolve(null);
}})"""


def reopen_steps() -> list[dict]:
    return [
        *STARTED,
        {"evaluate": records_folder(REMEMBERED_FOLDER, None), "label": "folder to remember"},
        shown(CARD_PHOTO_NAME),
        {"until": f"(async () => (await {remembered()}) === {json.dumps(REMEMBERED_FOLDER)})()"},
        {"reload": True},
        {"until": "window.foveonicReady"},
        {"evaluate": "window.foveonicObserve()", "label": "observe controls"},
        shown(CARD_PHOTO_NAME),
        {"until": WARMTH},
        drag_warmth(0.75),
        {"until": written_recipe(REMEMBERED_FOLDER), "label": "recipe file"},
    ]


# The site serves the release at /try/ and main at /canary/, on one origin.
# Each must keep its own recipes and remembered folder, and show its version.
SITE_PATHS = ("/try/", "/canary/")
WARMTH_BEFORE = "Number(sessionStorage.getItem('warmth'))"


def site_steps() -> list[dict]:
    first, second = (f"foveonic:{path[1:]}" for path in SITE_PATHS)
    return [
        {"open": SITE_PATHS[0]},
        *STARTED,
        {"until": r"/^Foveonic \d+\.\d+\.\d+/.test(document.title)", "label": "version in title"},
        {"evaluate": records_folder("Shared", None), "label": "folder to remember"},
        shown(CARD_PHOTO_NAME),
        {"until": f"(async () => (await {remembered(first)}) === 'Shared')()"},
        {"files": True},
        shown(CARD_PHOTO),
        {"until": WARMTH},
        {"evaluate": f"sessionStorage.setItem('warmth', {WARMTH_AMOUNT})", "label": "warmth before"},
        drag_warmth(0.25),
        {"until": f"{page_recipe(first)} !== null"},
        {"open": SITE_PATHS[1]},
        *STARTED,
        {"until": f"navigator.serviceWorker.ready.then(r => new URL(r.scope).pathname === {json.dumps(SITE_PATHS[1])})"},
        {"evaluate": f"""(async () => {{
  if (await {remembered(second)}) throw new Error('{SITE_PATHS[1]} remembered the folder {SITE_PATHS[0]} opened');
  if ({page_recipe(second)} !== null) throw new Error('{SITE_PATHS[1]} holds the recipe {SITE_PATHS[0]} kept');
}})()""", "label": "separate storage"},
        {"files": True},
        shown(CARD_PHOTO),
        warmth_is(WARMTH_BEFORE),
    ]


def check_site_paths(arguments) -> None:
    site = arguments.evidence / "site" / "served"
    for path in SITE_PATHS:
        shutil.copytree(arguments.build, site / path.strip("/"))
    (site / "index.html").write_text("<p>site</p>")
    drive(argparse.Namespace(**{**vars(arguments), "build": site}), arguments.evidence / "site",
          site_steps(), [arguments.photos / CARD_PHOTO])


def check_records(arguments) -> None:
    photo = arguments.photos / CARD_PHOTO
    output = drive(arguments, arguments.evidence / "records-writable", writable_steps(), [photo])
    reported = dict(line.split(": ", 1) for line in output.splitlines() if ": " in line)
    recipe = json.loads(reported["written recipe"])
    warmth = json.loads(reported["edited warmth"])
    if not warmth:
        raise SystemExit("dragging the warmth slider did not change it")
    picked = arguments.evidence / "records-picked" / PICKED_RECIPE
    picked.parent.mkdir(parents=True, exist_ok=True)
    picked.write_text(recipe)
    drive(arguments, arguments.evidence / "records-picked", picked_steps(recipe, warmth), [photo, picked])
    drive(arguments, arguments.evidence / "reopen", reopen_steps(), [photo])


# The service worker keeps the hashed build, so a reload asks the server only
# for the page. A rebuilt page, here the same build with a changed app module,
# is then picked up after one reload, and the old build's files leave the cache.
# web_build.py names the folder with DIGEST_CHARACTERS hex digits.
HASHED_FOLDER = r"^/[0-9a-f]{16}/"
CACHED_ALL_LOADED = r"""(async () => {
  const cached = new Set((await (await caches.open("foveonic")).keys()).map((request) => request.url));
  const loaded = performance.getEntriesByType("resource").map((entry) => entry.name).filter((url) => /\/[0-9a-f]{16}\//.test(new URL(url).pathname));
  return loaded.length > 0 && loaded.every((url) => cached.has(url));
})()"""
REBUILT_MARK = "window.foveonicRebuilt = true;"


def only_cached(folder: str) -> str:
    return f"""(async () => (await (await caches.open("foveonic")).keys())
  .map((request) => new URL(request.url).pathname).filter((path) => new RegExp({json.dumps(HASHED_FOLDER)}).test(path))
  .every((path, _, paths) => paths.length > 0 && path.startsWith("/{folder}/")))()"""


def rebuild(build: pathlib.Path, output: pathlib.Path) -> str:
    folder = next(path for path in build.iterdir() if path.is_dir())
    staging = output.with_name(f"{output.name}.staging")
    shutil.rmtree(staging, ignore_errors=True)
    shutil.copytree(folder, staging)
    app = staging / "app.js"
    app.write_text(f"{app.read_text()}\n{REBUILT_MARK}\n")
    return web_build.publish(staging, output)


def reload_steps(rebuilt: pathlib.Path, rebuilt_folder: str) -> list[dict]:
    return [
        *STARTED,
        {"until": CACHED_ALL_LOADED, "label": "build cached"},
        {"requested": "."},
        {"reload": True},
        {"until": "window.foveonicReady"},
        {"requested": HASHED_FOLDER, "most": 0},
        {"serve": str(rebuilt)},
        {"reload": True},
        {"until": "window.foveonicRebuilt && window.foveonicReady"},
        {"until": CACHED_ALL_LOADED, "label": "rebuilt build cached"},
        {"until": only_cached(rebuilt_folder)},
    ]


def check_reloads(arguments) -> None:
    rebuilt = arguments.evidence / "rebuilt"
    folder = rebuild(arguments.build, rebuilt)
    drive(arguments, arguments.evidence / "reloads", reload_steps(rebuilt.resolve(), folder), [])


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
# Pointer sweeps over the browser grid, which fills the left of the 1500 by
# 1000 window the driver opens. Headless Chrome slows the frames of a page left
# without input, so measured interactions keep the pointer moving.
GRID_SWEEP = ([40, 130, 200, 740], [200, 740, 40, 130])
SWEEP_STEPS = 30
POINTER_PACE_MS = 16
WHEEL_STEPS = 25
WHEEL_DELTA = 120
SCROLL_POINT = [110, 450]
# Sweeps the settings panel the interface reports, inset from its edges.
PANEL_SWEEP = "(([left, top, right, bottom]) => [left + 30, top + 40, right - 50, bottom - 20])(window.foveonicControls().panel)"
HEAP = "window.foveonicHeapBytes()"
MEMORY_LIMIT = "window.foveonicMemoryLimit()"
OPEN_TIMEOUT_MS = 60_000
EXPORT_TIMEOUT_MS = 300_000


def shown(name: str) -> dict:
    """Wait until the photo is selected and its view has finished loading."""
    return {"until": f"(c => c?.photo?.endsWith({json.dumps('/' + name)}) && !c.busy)(window.foveonicControls())",
            "timeout": OPEN_TIMEOUT_MS}


def find_browser() -> pathlib.Path | None:
    """The newest Chrome for Testing that Playwright installed."""
    found = [path for cache in PLAYWRIGHT_CACHES for pattern in CHROME_FOR_TESTING for path in cache.glob(pattern)]
    return max(found, key=installed_version, default=None)


def installed_version(browser: pathlib.Path) -> int:
    """The revision in Playwright's folder name, such as 1248 in chromium-1248."""
    folder = next(part for part in browser.parts if part.startswith("chromium-"))
    return int(folder.removeprefix("chromium-"))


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
            checks.append({"key": "ArrowRight"})
        checks += [
            shown(name),
            {"shot": stem},
            {"press": PROCESS},
            {"download": export, "timeout": EXPORT_TIMEOUT_MS},
            {"compare": export, "with": str(native / export), "differing": differing, "largest": largest},
        ]
    return [*STARTED, {"files": True}, {"press": DESTINATION}, *checks]


# A browser without JSPI must see the unsupported message, and the page must not
# load the interface, whose event loop needs JSPI as soon as it is imported.
WITHOUT_JSPI = "--init=delete WebAssembly.Suspending"
UNSUPPORTED_STEPS = [
    {"until": "!document.getElementById('unsupported').hidden"},
    {"until": "document.getElementById('missing').textContent.includes('JSPI')"},
    {"wait": 1000},
    {"evaluate": "if (performance.getEntriesByType('resource').some(entry => entry.name.endsWith('.wasm'))) throw new Error('the module loaded')",
     "label": "module not loaded"},
    {"shot": "unsupported"},
]


def card_steps() -> list[dict]:
    return [
        *STARTED,
        {"evaluate": CARD, "label": "card"},
        shown(CARD_PHOTO_NAME),
        {"press": DESTINATION},
        {"shot": "card"},
        {"press": PROCESS},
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
        *STARTED,
        {"evaluate": FRAME_GAPS, "label": "reset frame gaps"},
        {"files": True},
        *sweeps(10),
        measured("opening a folder"),
        scroll(WHEEL_DELTA),
        scroll(-WHEEL_DELTA),
        measured("scrolling the browser"),
        panel,
        measured("hovering the panels"),
        {"press": SCOPES},
        panel,
        {"press": SCOPES},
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
    opened = [step for name in LARGE_PHOTOS for step in (shown(name), {"evaluate": HEAP, "label": "heap"}, {"key": "ArrowRight"})]
    return [*STARTED, {"evaluate": MEMORY_LIMIT, "label": "limit"}, {"files": True}, *opened[:-1], {"shot": "last"}]


def drive(arguments, evidence: pathlib.Path, steps: list[dict], photos: list[pathlib.Path], *flags: str) -> str:
    evidence.mkdir(parents=True, exist_ok=True)
    step_file = evidence / "steps.json"
    step_file.write_text(json.dumps(steps, indent=1))
    run = subprocess.run(
        ["node", str(DRIVER), str(arguments.browser), str(arguments.build), str(evidence),
         f"--steps={step_file}", *flags, *map(str, photos)],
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
    parser.add_argument("--browser", type=pathlib.Path, default=os.environ.get("FOVEONIC_CHROME") or find_browser(),
                        help="a Chromium-family browser with WebGPU and JSPI (FOVEONIC_CHROME); "
                             "by default the newest Chrome for Testing that Playwright installed")
    parser.add_argument("--photos", type=pathlib.Path, default=DEFAULT_PHOTOS)
    parser.add_argument("--evidence", type=pathlib.Path, default=DEFAULT_EVIDENCE)
    parser.add_argument("--build", type=pathlib.Path, default=web_build.DEFAULT_OUTPUT)
    parser.add_argument("--skip-build", action="store_true", help="check the existing build")
    arguments = parser.parse_args()
    if arguments.browser is None:
        raise SystemExit("no Chrome for Testing found: install it with `npx playwright install chromium` or pass --browser")
    photos = [arguments.photos / name for name, _, _ in PHOTOS]
    large = [arguments.photos / name for name in LARGE_PHOTOS]
    framed = [arguments.photos / name for name in FRAME_PHOTOS]
    if missing := [str(photo) for photo in photos + large + framed if not photo.is_file()]:
        raise SystemExit(f"missing photos: {', '.join(missing)}")
    if not arguments.skip_build:
        web_build.build(arguments.build)
    shutil.rmtree(arguments.evidence, ignore_errors=True)
    drive(arguments, arguments.evidence / "unsupported", UNSUPPORTED_STEPS, [], WITHOUT_JSPI)
    native = arguments.evidence / "native"
    native_exports(photos, native)
    drive(arguments, arguments.evidence / "exports", steps(native), photos)
    drive(arguments, arguments.evidence / "card", card_steps(), [arguments.photos / CARD_PHOTO])
    check_records(arguments)
    check_site_paths(arguments)
    check_reloads(arguments)
    measure_frames(arguments, framed)
    output = drive(arguments, arguments.evidence / "memory", memory_steps(), large)
    readings = [line.split(": ", 1)[1] for line in output.splitlines() if line.startswith("heap: ")]
    if len(readings) != len(LARGE_PHOTOS) or not all(reading.isdigit() for reading in readings):
        raise SystemExit(f"the page reported no heap size for every photo: {readings}")
    heaps = [int(reading) for reading in readings]
    limit = next((line.split(": ", 1)[1] for line in output.splitlines() if line.startswith("limit: ")), "")
    if not limit.isdigit():
        raise SystemExit(f"the page reported no system-memory limit: {limit or 'nothing'}")
    limit = int(limit)
    if max(heaps) > limit:
        raise SystemExit(f"the heap reached {max(heaps)} bytes, above the build's system-memory limit of {limit}")
    print(f"peak heap after each photo: {', '.join(f'{heap / 2**20:.0f} MiB' for heap in heaps)}")
    (arguments.evidence / "heap.json").write_text(json.dumps({"photos": LARGE_PHOTOS, "heap_bytes": heaps}))


if __name__ == "__main__":
    main()
