---
summary: "The platform owner states what each build target supports and supplies threads, locks, channels, files and records for it."
---

# Platform

Follow the [web build requirements](../../../../docs/specs/web-build.md). Shared code reads `CAPABILITIES` and calls these modules instead of checking the target. Keep target checks here and in modules that exist for one target only, selected where they are declared. Until the owner decides where the interface's window code belongs, its native-only startup watch, support-log runtime, paint timing and window icon are compiled out of the browser build item by item.

`native.rs` re-exports or wraps the standard library, so native behavior does not depend on this module. `browser/` runs each spawned thread as a cooperative task on the page's one thread. Its `Send` and `Sync` claims hold only because the browser build has no worker threads. A task there must not suspend while it holds a lock.

`clippy.toml` lists the standard library and crossbeam items that only `platform` and the interface's `channels` module may use. The change gate applies it to the browser build through `CLIPPY_CONF_DIR`. Native-only work that opens files itself, such as the disk cache, support logs, trace capture, import copies and the smoke scenarios, allows those calls where its module or function is declared, with the reason.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[mod.rs](./mod.rs)** Owns what each build target supports, and the threads, locks, channels, files and small records whose implementation differs between native targets and a browser.
- **[native.rs](./native.rs)** Native targets use the standard library's threads, locks, channels and file system directly.

<!-- INDEX:END -->
