---
summary: "Decode photos only when the display or an export needs them: remove decoded samples from the disk cache and all decoding or preparation ahead of use."
---

# No pre-decode

Owner decision, 2026-12-03: decoding ahead of use has run its course. Decoding a Merrill takes about 120 ms against about 80 ms to read stored decoded samples. In the owner's traces, decode-cache stores ran 9 s, prefetch photos were prepared up to 13 times, thumbnail prefetch competed with visible patches, and a prefetch sensor upload under memory pressure froze the UI for 50 s. Reading originals ahead to local disk is acceptable; decoding ahead is not. The [disk cache specification](../docs/specs/decode-cache.md) records the result.

## Steps

- [x] Remove idle processing preparation in the render worker (`preparation.rs`, its config, cached recipe snapshot and `Photos::prefetch`).
- [x] Remove decoded samples from the disk cache: storing, reading, the sample codec, rejected-payload tracking and `open_cached`. Readiness now means a selection record and its previews.
- [x] Read ahead neighbors' originals one at a time for selection records and embedded previews only, without decoding. Remove the speculative decoder FIFO admission (`decode_pool::Order`, `Turn`, `Task`, `priority::decoder`).
- [x] Exports and imports decode their originals directly.
- [x] Old `.decode` entries are deleted by the cache's next maintenance pass.
- [x] Remove the `prefetched-selection` scenario and decoded-cache trace expectations; count only original payload reads.
- [x] Structural test: browsing and selection changes decode only the shown photos (`rendering::worker::tests::browsing_and_selection_changes_decode_only_displayed_photos`), using the per-path `foveonic::source::decodes` count.
- [ ] Decode straight into the mapped GPU upload buffer where uploads can be mapped (separate commit).

## Kept

- Selection records, embedded and rendered display previews, metadata summaries, readiness dots and per-family cache switches, since browsing and import review read them.
- The read-ahead neighborhood counts, now for records and previews only.

## Evidence

Recorded in the owner's `.local/explore-drag-throughput/work-notes.md` under "No pre-decode".
