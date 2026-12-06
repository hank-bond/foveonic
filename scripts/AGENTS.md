---
summary: "Supporting tools provide reproducible external measurements without becoming part of photographic processing."
---

# Supporting tools

Keep measurement orchestration outside the Rust processing and GUI layers. Do not install, launch native pointer runs or execute GPU-heavy measurements without owner coordination. Preserve raw evidence and stop only tool-owned processes.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[classic/](./classic/AGENTS.md)** Classic experiment tools capture bounded reference implementation fixtures for signed processing operations.
- **[coordinator/](./coordinator/AGENTS.md)** The test coordinator plans jobs onto registered hosts, runs them through Rex and merges one result.
- **[help-examples/](./help-examples/AGENTS.md)** Python tooling renders photographic help and standalone comparison grids through the shared renderer.
- **[profiling/](./profiling/AGENTS.md)** Profiling tools record owned native sessions, summarize shared JSON reports, and flag known overlapping workloads.

### Source files

- **[build_cache.py](./build_cache.py)** Fingerprint compatible CI dependencies and export the actual checkout identity.
- **[change_gate.py](./change_gate.py)** Run the checks required on every change on a macOS GPU host, stopping at the first failure.
- **[color_field_report.py](./color_field_report.py)** Build a private, color-managed, toggleable report from saved-edit GPU comparisons.
- **[coordinate.py](./coordinate.py)** Run selected test jobs for one revision on registered hosts through Rex and merge their results, compare a revision's app with a base commit's on one host, empty hosts' caches, or put back what an interrupted run left on a host.
- **[generate_signed_node_fixtures.py](./generate_signed_node_fixtures.py)** Generate bounded native fixtures for signed chroma and direct root/detail operations.
- **[setup_tests.py](./setup_tests.py)** Prepare shared test tools, Python dependencies and reproducible example images.
- **[verify_gui_release.py](./verify_gui_release.py)** Verify a packaged release reaches real native GUI smoke checkpoints on a desktop.
- **[web_build.py](./web_build.py)** Build the browser interface into a static directory and optionally serve it locally.
- **[web_check.py](./web_check.py)** Check the browser build: confirm a browser without JSPI sees the unsupported message without loading the interface, that reloads come from the service worker's cache and pick up a new build, export one photo per camera family and compare it with a native export, open a memory card's folder tree, check where editing recipes are kept, measure frame pacing while photos load, then open large photos in a row and record the peak heap.
- **[windows_av_diagnosis.py](./windows_av_diagnosis.py)** Run a fixed, bounded matrix against the retained Windows core-test executable.

<!-- INDEX:END -->
