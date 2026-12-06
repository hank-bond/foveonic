---
summary: "The Quick Look crate renders X3F previews and thumbnails and reports capture details for the macOS extensions and Spotlight importer through a C interface."
---

# Quick Look previews

Follow the [Quick Look preview requirements](../../docs/specs/quick-look-previews.md). Keep photographic processing in `foveonic`. This crate reads the application's [shared settings](../foveonic/src/shared_settings.rs) for the preview recipe, size and quality, asks `foveonic::preview` for upright embedded images, and hands finished pixels across the C boundary. `macos/` holds the two Swift extensions, the image wrapping they share, their entitlements, and the C Spotlight importer with its schema, which `cargo xtask bundle` compiles into the app.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[src/](./src/AGENTS.md)** The library selects the preview recipe and working scale, falls back to embedded images, and exposes owned pixels to Swift.

### Source files

- **[build.rs](./build.rs)** Declares the shared target names.

<!-- INDEX:END -->
