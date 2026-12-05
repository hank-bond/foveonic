---
summary: "The browser spike runs the shared engine in a browser worker for one photograph chosen from a folder."
---

# Browser spike

This crate is exploratory. Read the [web build spike plan](../../plans/web-build-spike.md) before changing it. It exists to measure what a browser target needs, not to define the product.

Build and serve it with `python3 scripts/web_spike.py --serve 8000`. Check it in a Chromium-family browser with `node scripts/web_spike_check.mjs`. Both need the `wasm32-unknown-unknown` Rust target and a `wasm-bindgen` CLI matching the locked `wasm-bindgen` version.

The engine, the canvas and the chosen files live in `web/worker.js`. The page sends it requests and draws controls. The worker enters the engine through `foveonic_op`, wrapped with `WebAssembly.promising`, and engine GPU waits suspend that call stack through the `foveonic_event_loop` import. Keep one request running at a time. Thumbnails call `thumbnail` directly because they use no GPU.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

_(none yet)_

<!-- INDEX:END -->
