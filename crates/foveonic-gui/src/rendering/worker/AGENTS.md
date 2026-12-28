---
summary: "The render worker consumes ready sources, coordinates grouped execution and owns presentation reuse and processing sessions."
---

# Render execution

`mod.rs` owns service order, request execution and reply publication. Presentation reuses immutable whole-image results. The worker supplies the source loader for interactive requests and the opened original for an export. The library’s [acquisition module](../../../../foveonic/src/acquisition.rs) owns verified photo identities and native and reduced session lookup. The engine working set shares use recency, eviction protection of working photos and trimming to the memory target across both resolutions. Reduced preparation can borrow a matching retained native source without promoting the native session. Verified source replacement invalidates both kinds. Explicit processing clearing releases both kinds. Jobs needing source data defer without settling, while other ready jobs can execute. Keep operations separate from the decisions that select and interrupt them.

Presentation snapshots are shared with the coordinator and inventoried by borrowing their existing resource handles. Keep snapshot reuse separate from numerical dependency validity.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[diagnostics.rs](./diagnostics.rs)** Captures immutable app images and controls delivery timing for opt-in native checks.
- **[host.rs](./host.rs)** Turns the coordinator's work plan into scheduler jobs and gives each job its application meaning.
- **[mod.rs](./mod.rs)** Keeps rendering off the UI thread and replaces outdated requests instead of queuing edits.
- **[presentation.rs](./presentation.rs)** Reframes one immutable whole-image result without reopening sources or running photographic nodes.

<!-- INDEX:END -->
