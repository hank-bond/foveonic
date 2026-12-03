---
summary: "Decode photos only when the display or an export needs them: remove decoded samples from the disk cache and all decoding or preparation ahead of use."
---

# No pre-decode

Owner decision, 2026-12-03: decoding ahead of use has run its course. Decoding a Merrill takes about 120 ms against about 80 ms to read stored decoded samples. In the owner's traces, decode-cache stores ran 9 s, prefetch photos were prepared up to 13 times, thumbnail prefetch competed with visible patches, and a prefetch sensor upload under memory pressure froze the UI for 50 s. Reading originals ahead to local disk is acceptable; decoding ahead is not. The [disk cache specification](../docs/specs/decode-cache.md) records the result.

## Steps

- [x] Remove idle processing preparation in the render worker (`preparation.rs`, its config, cached recipe snapshot and `Photos::prefetch`).
- [x] Remove decoded samples from the disk cache: storing, reading, the sample codec, rejected-payload tracking and `open_cached`.
- [x] Read ahead neighbors' originals one at a time for selection records and embedded previews only, without decoding. Remove the speculative decoder FIFO admission (`decode_pool::Order`, `Turn`, `Task`, `priority::decoder`).
- [x] Exports and imports decode their originals directly.
- [x] Old `.decode` entries are deleted by the cache's next maintenance pass.
- [x] Remove the `prefetched-selection` scenario and decoded-cache trace expectations; count only original payload reads.
- [x] Structural test: browsing and selection changes decode only the shown photos (`rendering::worker::tests::browsing_and_selection_changes_decode_only_displayed_photos`), using the per-path `foveonic::source::decodes` count.
- [x] Cache every camera family; remove the per-family switches (owner decision, 2026-12-03).
- [x] Remove the readiness dots, the readiness scan and its publishing (owner decision, 2026-12-03). Entries keep the identity they were verified against; reading ahead re-verifies neighbours on each pass.
- [ ] Decode straight into the mapped GPU upload buffer where uploads can be mapped (separate commit).

## Kept

- Selection records, embedded and rendered display previews and metadata summaries, since browsing and import review read them. The disk cache now covers every camera family (owner decision, 2026-12-03).
- The read-ahead neighborhood counts, now for records and previews only.

## Evidence

- Whole renders: `render_fingerprints.py` against a93d3ff, 104 of 104 float and TIFF hashes identical.
- Workspace tests, clippy, fmt, docs-index and Python tests pass. Focused ignored tests pass, including the structural decode test and the decode-cache original-file tests.
- MacBook M1 Pro, 3 alternating launches each, disk cache 10 GB, memory 6 GiB, Wall traces:

| Run | Peak footprint (median) | Patch desired to image_accepted p50 / p95 | First render of a newly selected photo p50 / max |
|---|---|---|---|
| 6 Merrill HI cache workflow, before | 5500 MiB | 84 / 1396 ms | 389 / 614 ms |
| 6 Merrill HI cache workflow, after | 4742 MiB | 85 / 1432 ms | 437 / 653 ms |
| 8 Merrill browser journey, before | 2449 MiB | none | 470 / 808 ms |
| 8 Merrill browser journey, after | 1345 MiB | none | 527 / 892 ms |

The browser journey stops at its step 2 ("did not settle") on both builds; footprint and first renders come from the part that ran. First renders cost about 50 ms more because they decode instead of reading stored samples; that is the trade the owner chose.
