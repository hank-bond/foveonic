---
summary: "The disk cache groups selection records and display previews, shared disk eviction and bounded background read-ahead."
---

# Disk cache

Follow the [cache requirements](../../../../docs/specs/decode-cache.md). The public cache API and shared identity live in `mod.rs`. Private children handle selection records, previews, retention and background scheduling. The cache never stores decoded sensor data: photos decode from their originals when the display or an export needs them. Preserve stored metadata and cache compatibility when reorganizing these files.

The shared processing pool stays in `../decode_pool.rs` because X3F decoding also uses it. Foreground priority and cancellation belong to `../priority.rs`. Cache workers must use that common policy.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[lru.rs](./lru.rs)** Applies the shared disk budget while favoring nearby selection records and display previews.
- **[mod.rs](./mod.rs)** Keeps selection metadata and display previews in a bounded temporary disk LRU.
- **[previews.rs](./previews.rs)** Stores bounded display previews under the cache's source identity, recipe, and shared LRU budget.
- **[selection.rs](./selection.rs)** Keeps complete local selection metadata and thumbnails beside display previews.
- **[window.rs](./window.rs)** Orders a bounded selection neighborhood for reading ahead and cache retention.
- **[worker.rs](./worker.rs)** Schedules bounded cache writes, selection read-ahead, and readiness scans behind foreground work.

<!-- INDEX:END -->
