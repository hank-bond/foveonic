---
summary: "The platform owner states what each build target supports and supplies threads, locks, channels, files and records for it."
---

# Platform

Follow the [web build requirements](../../../../docs/specs/web-build.md). Shared code reads `CAPABILITIES` and calls these modules instead of checking the target where they answer the question. Check the target only through the names `macos`, `windows`, `linux` and `browser`, which `targets.rs` defines once for every crate's build script, so one search finds all target-specific code. Subsystems keep their own per-target code, such as the GPU memory readers and the interface's window and Finder code.

`native.rs` re-exports or wraps the standard library, so native behavior does not depend on this module. `browser/` runs each spawned thread as a cooperative task on the page's one thread. Its page side, `event_loop.js` and `records.js`, are wasm-bindgen snippets that the build copies beside the generated glue. An import that suspends takes only `i32` and `f64` arguments, so wasm-bindgen imports it directly. The page reaches `records.js` through the interface's `records` export, which keeps one copy of its state. `.cargo/config.toml` holds the browser link flags that export the stack pointer and size the page's stack. Its `Send` and `Sync` claims hold only because the browser build has no worker threads. A task there must not suspend while it holds a lock.

`clippy.toml` lists the standard library and crossbeam items that only `platform` and the interface's `channels` module may use. The change gate applies it to the browser build through `CLIPPY_CONF_DIR`. Native-only work that opens files itself, such as the disk cache, support logs, trace capture, import copies and the smoke scenarios, allows those calls where its module or function is declared, with the reason.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[mod.rs](./mod.rs)** Owns what each build target supports, and the threads, locks, channels, files and small records whose implementation differs between native targets and a browser.
- **[native.rs](./native.rs)** Native targets use the standard library's threads, locks, channels and file system directly.
- **[targets.rs](./targets.rs)** Names each build target once, for every crate's build script, so one search finds all target-specific code.

<!-- INDEX:END -->
