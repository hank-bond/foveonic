---
summary: "The platform owner states what each build target supports and supplies threads, locks, channels, files and records for it."
---

# Platform

Follow the [web build requirements](../../../../docs/specs/web-build.md). Shared code reads `CAPABILITIES` and calls these modules instead of checking the target. Keep target checks here and in modules that exist for one target only, selected where they are declared.

`native.rs` re-exports or wraps the standard library, so native behavior does not depend on this module. `browser/` runs each spawned thread as a cooperative task on the page's one thread. Its `Send` and `Sync` claims hold only because the browser build has no worker threads. A task there must not suspend while it holds a lock.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[mod.rs](./mod.rs)** Owns what each build target supports, and the threads, locks, channels, files and small records whose implementation differs between native targets and a browser.
- **[native.rs](./native.rs)** Native targets use the standard library's threads, locks, channels and file system directly.

<!-- INDEX:END -->
