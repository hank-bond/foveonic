#!/usr/bin/env python3
"""Build the browser spike into a static directory and optionally serve it locally."""

import argparse
import functools
import http.server
import pathlib
import shutil
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "wasm32-unknown-unknown"
RELEASE = ROOT / "target" / TARGET / "release"
PAGES = ROOT / "crates"
# Package, module file stem and page directory for each buildable page.
BUILDS = {
    "page": ("foveonic-web", "foveonic_web", "foveonic-web/web"),
    "gui": ("foveonic-gui", "foveonic-gui", "foveonic-gui/web"),
}
EVENT_LOOP_IMPORT = '"foveonic_event_loop"'
# Cooperative tasks switch the module's stack pointer from the page, and the
# page's own calls need a desktop-sized stack.
LINK_FLAGS = '["-C", "link-arg=--export=__stack_pointer", "-C", "link-arg=-zstack-size=8388608"]'
DEFAULT_BINDGEN = ROOT / ".local" / "tools" / "bin" / "wasm-bindgen"


def build(which: str, output: pathlib.Path, bindgen: pathlib.Path) -> None:
    package, stem, page = BUILDS[which]
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--release",
            "-p",
            package,
            "--target",
            TARGET,
            "--config",
            f"target.{TARGET}.rustflags={LINK_FLAGS}",
        ],
        cwd=ROOT,
        check=True,
    )
    output.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [str(bindgen), "--target", "web", "--out-dir", str(output / "pkg"), str(RELEASE / f"{stem}.wasm")],
        check=True,
    )
    # Workers have no import maps, so the engine's event-loop import becomes a relative path.
    glue = output / "pkg" / f"{stem}.js"
    source = glue.read_text()
    if f"from {EVENT_LOOP_IMPORT}" not in source:
        raise SystemExit(f"{glue} does not import {EVENT_LOOP_IMPORT}")
    glue.write_text(source.replace(f"from {EVENT_LOOP_IMPORT}", 'from "../event_loop.js"'))
    # Both pages share the event-loop glue.
    shutil.copy2(PAGES / "foveonic-web" / "web" / "event_loop.js", output / "event_loop.js")
    for file in (PAGES / page).iterdir():
        shutil.copy2(file, output / file.name)
    size = (output / "pkg" / f"{stem}_bg.wasm").stat().st_size
    print(f"built {output} ({size / 2**20:.1f} MiB wasm)")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build", choices=sorted(BUILDS), default="page", help="the first spike page, or the desktop interface")
    parser.add_argument("--output", type=pathlib.Path, help="defaults to .local/web-spike or .local/web-gui")
    parser.add_argument("--bindgen", type=pathlib.Path, default=DEFAULT_BINDGEN)
    parser.add_argument("--serve", type=int, metavar="PORT", help="serve the build on localhost")
    arguments = parser.parse_args()
    output = arguments.output or ROOT / ".local" / ("web-spike" if arguments.build == "page" else "web-gui")
    build(arguments.build, output, arguments.bindgen)
    if arguments.serve:
        handler = functools.partial(
            http.server.SimpleHTTPRequestHandler, directory=str(output)
        )
        print(f"http://localhost:{arguments.serve}/")
        http.server.ThreadingHTTPServer(("127.0.0.1", arguments.serve), handler).serve_forever()


if __name__ == "__main__":
    main()
