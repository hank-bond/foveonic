---
summary: "The disk cache groups selection records and display previews of opened photos, their identity checks at use and shared least-recently-used eviction."
---

# Disk cache

Follow the [cache requirements](../../../../docs/specs/disk-cache.md). The public cache API and shared identity live in `mod.rs`. Private children handle selection records, previews, eviction and the background writer. The cache never stores decoded sensor data: photos decode from their originals when the display or an export needs them. Preserve stored metadata and cache compatibility when reorganizing these files.

The shared processing pool stays in `../decode_pool.rs` because X3F decoding also uses it. Foreground priority and cancellation belong to `../priority.rs`. Cache workers must use that common policy.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[lru.rs](./lru.rs)** Applies the shared disk budget to selection records and display previews in least-recently-used order.
- **[mod.rs](./mod.rs)** Keeps selection metadata and display previews in a bounded temporary disk LRU.
- **[previews.rs](./previews.rs)** Stores bounded display previews under the cache's source identity, recipe, and shared LRU budget.
- **[selection.rs](./selection.rs)** Keeps complete local selection metadata and thumbnails beside display previews.
- **[worker.rs](./worker.rs)** Schedules bounded cache writes and eviction behind foreground work.

<!-- INDEX:END -->
