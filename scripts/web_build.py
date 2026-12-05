#!/usr/bin/env python3
"""Build the browser interface into a static directory and optionally serve it locally."""

import argparse
import functools
import http.server
import json
import pathlib
import shutil
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "wasm32-unknown-unknown"
PACKAGE = "foveonic-gui"
PAGE = ROOT / "crates" / PACKAGE / "web"
EVENT_LOOP_IMPORT = '"foveonic_event_loop"'
# Cooperative tasks switch the module's stack pointer from the page, and the
# page's own calls need a desktop-sized stack.
LINK_FLAGS = '["-C", "link-arg=--export=__stack_pointer", "-C", "link-arg=-zstack-size=8388608"]'
DEFAULT_OUTPUT = ROOT / ".local" / "web"
DEFAULT_BINDGEN = ROOT / ".local" / "tools" / "bin" / "wasm-bindgen"


def target_directory() -> pathlib.Path:
    metadata = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    return pathlib.Path(json.loads(metadata)["target_directory"])


def build(output: pathlib.Path, bindgen: pathlib.Path) -> None:
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--release",
            "-p",
            PACKAGE,
            "--target",
            TARGET,
            "--config",
            f"target.{TARGET}.rustflags={LINK_FLAGS}",
        ],
        cwd=ROOT,
        check=True,
    )
    module = target_directory() / TARGET / "release" / f"{PACKAGE}.wasm"
    output.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [str(bindgen), "--target", "web", "--out-dir", str(output / "pkg"), str(module)],
        check=True,
    )
    # The engine imports its event-loop glue by a bare module name, which a
    # page cannot resolve, so the generated glue imports the page's file instead.
    glue = output / "pkg" / f"{PACKAGE}.js"
    source = glue.read_text()
    if f"from {EVENT_LOOP_IMPORT}" not in source:
        raise SystemExit(f"{glue} does not import {EVENT_LOOP_IMPORT}")
    glue.write_text(source.replace(f"from {EVENT_LOOP_IMPORT}", 'from "../event_loop.js"'))
    for file in PAGE.iterdir():
        shutil.copy2(file, output / file.name)
    size = (output / "pkg" / f"{PACKAGE}_bg.wasm").stat().st_size
    print(f"built {output} ({size / 2**20:.1f} MiB wasm)")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=pathlib.Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--bindgen", type=pathlib.Path, default=DEFAULT_BINDGEN, help="wasm-bindgen CLI matching Cargo.lock")
    parser.add_argument("--serve", type=int, metavar="PORT", help="serve the build on localhost")
    arguments = parser.parse_args()
    build(arguments.output, arguments.bindgen)
    if arguments.serve:
        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(arguments.output))
        print(f"http://localhost:{arguments.serve}/")
        http.server.ThreadingHTTPServer(("127.0.0.1", arguments.serve), handler).serve_forever()


if __name__ == "__main__":
    main()
