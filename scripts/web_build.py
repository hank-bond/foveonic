#!/usr/bin/env python3
"""Build the browser interface into a static directory and optionally serve it locally."""

import argparse
import functools
import hashlib
import http.server
import json
import pathlib
import shutil
import subprocess
import tomllib

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "wasm32-unknown-unknown"
PACKAGE = "foveonic-gui"
PAGE = ROOT / "crates" / PACKAGE / "web"
DEFAULT_OUTPUT = ROOT / ".local" / "web"
# The wasm-bindgen CLI must match the library in Cargo.lock, so the build installs that version here.
TOOLS = ROOT / ".local" / "tools"
BINDGEN = TOOLS / "bin" / "wasm-bindgen"
# Pages a browser asks for by a fixed address. Everything else the page loads
# sits in a folder named by a hash of its contents, so it can be kept for good.
FIXED = ("index.html", "service_worker.js", "manifest.webmanifest")
ENTRY = 'src="./main.js"'
# service_worker.js and web_check.py recognise the folder by this length.
DIGEST_CHARACTERS = 16


def target_directory() -> pathlib.Path:
    metadata = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    return pathlib.Path(json.loads(metadata)["target_directory"])


def locked_version(package: str) -> str:
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text())
    return next(entry["version"] for entry in lock["package"] if entry["name"] == package)


def bindgen() -> pathlib.Path:
    version = locked_version("wasm-bindgen")
    installed = subprocess.run([BINDGEN, "--version"], capture_output=True, text=True).stdout if BINDGEN.is_file() else ""
    if installed.split()[-1:] != [version]:
        subprocess.run(
            ["cargo", "install", "wasm-bindgen-cli", "--version", f"={version}", "--locked", "--root", TOOLS],
            check=True,
        )
    return BINDGEN


def digest(directory: pathlib.Path) -> str:
    contents = hashlib.sha256()
    for file in sorted(path for path in directory.rglob("*") if path.is_file()):
        contents.update(str(file.relative_to(directory)).encode() + b"\0" + file.read_bytes())
    return contents.hexdigest()[:DIGEST_CHARACTERS]


def build(output: pathlib.Path) -> str:
    """Builds into `output` and returns the name of its hashed folder."""
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", PACKAGE, "--target", TARGET], cwd=ROOT, check=True)
    module = target_directory() / TARGET / "release" / f"{PACKAGE}.wasm"
    staging = output.with_name(f"{output.name}.staging")
    shutil.rmtree(staging, ignore_errors=True)
    subprocess.run([bindgen(), "--target", "web", "--out-dir", staging / "pkg", module], check=True)
    for file in PAGE.iterdir():
        # Hidden files, such as a folder's .DS_Store, would change the hash.
        if file.name not in FIXED and not file.name.startswith("."):
            shutil.copy2(file, staging / file.name)
    name = publish(staging, output)
    size = (output / name / "pkg" / f"{PACKAGE}_bg.wasm").stat().st_size
    print(f"built {output / name} ({size / 2**20:.1f} MiB wasm)")
    return name


def publish(staging: pathlib.Path, output: pathlib.Path) -> str:
    """Replaces `output` with the files in `staging`, moved into a folder named
    by their hash, and the fixed-address pages. Returns the folder's name."""
    name = digest(staging)
    shutil.rmtree(output, ignore_errors=True)
    output.mkdir(parents=True)
    staging.rename(output / name)
    for file in FIXED:
        if (PAGE / file).is_file():
            shutil.copy2(PAGE / file, output / file)
    index = output / "index.html"
    if ENTRY not in index.read_text():
        raise SystemExit(f"{PAGE / 'index.html'} does not load {ENTRY}")
    index.write_text(index.read_text().replace(ENTRY, f'src="./{name}/main.js"'))
    return name


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=pathlib.Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--serve", type=int, metavar="PORT", help="serve the build on localhost")
    arguments = parser.parse_args()
    build(arguments.output)
    if arguments.serve:
        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(arguments.output))
        print(f"http://localhost:{arguments.serve}/")
        http.server.ThreadingHTTPServer(("127.0.0.1", arguments.serve), handler).serve_forever()


if __name__ == "__main__":
    main()
