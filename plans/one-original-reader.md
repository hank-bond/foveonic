---
summary: "Take everything from an original through one read-through reader that reads each part once, in display order, and hands the same bytes to the disk cache."
---

# One reader of an original

Owner direction, 2026-12-03. The pieces below ship together. Each is specified and approved before implementation. This plan does not authorize implementation. Requirements it changes live in the [disk cache](../docs/specs/disk-cache.md), [browser previews](../docs/specs/browser-previews.md), [X3F input](../docs/specs/x3f-input.md) and [interactive rendering](../docs/specs/interactive-rendering.md) specifications.

## Goal

One owner reads originals. Today the display's open, the disk cache writer, read-ahead and the metadata loader each read the file their own way, and the selected photo's thumbnail and camera JPEG are read twice. Removable cards are slow, so every extra read is visible.

## Decisions

- **Read-through reader.** One interface for everything taken from an original, asked for by part: the metadata record, the thumbnail, the camera preview and the sections for decoding. A hit returns the cached part, with the source identity checked once per request in one place. A miss reads from the source into one immutable buffer (`Arc<[u8]>`), returns it, and hands the same `Arc` to the disk cache writer, with no copy and no second read. Derived parts, such as the prepared display preview, are get-or-compute under the source identity. Nothing returns or caches mutable data. Consumers decode into their own buffers.
- **Ordered sections inside the reader.** The directory first, then the large camera JPEG, then the metadata and calibration sections, then the raw data. The camera JPEG can then be shown long before the render on a slow card. Conditions before adopting it are below.
- **Read-ahead becomes low-priority reads through the reader, or goes entirely.** The rule for which cache entries are trusted without a stat, and in what order entries are evicted, is decided with it, since the read-ahead neighbourhood decides both today. The "Look behind" and "Look ahead" settings go with read-ahead.
- **The double read goes.** The open hands the bytes it already read to the cache writer. Today `selection::prepare` rereads the thumbnail and the camera JPEG (about 8.5 MB on Merrill) from the original after each open.
- **The status bar's read and render colours ship with this.** The progress bar fills light blue while the original is read and a darker blue while it renders. Prototype: local branch `fix/status-colours` (c6cafa7), which also updates the interactive rendering specification.
- **Metadata naming.** The part is called "metadata (record, calibration)". The record is what is stored and browsed. Reading the record today pulls the whole compressed CAMF section (about 1.9 MB on Merrill and Quattro). Survey which record facts truly need CAMF and take the rest from PROP or Exif.

## Open conditions

- [ ] Skip or cancel the camera JPEG's decode when the raw data finishes reading first, so fast disks lose nothing.
- [ ] Make JPEG preparation cheap: upload 8-bit and convert and downsample on the GPU like the raw path, or decode at reduced scale (1/2 or 1/4 at the DCT stage).
- [ ] Measure on the owner's real SD card on macOS, including the cost of waking an idle card. No test host has a card reader, so every card result below is emulated.
- [ ] Decide whether removable media needs a keep-awake read or a tiny read triggered by intent (for example hovering or arrow-key focus) to hide card wake-up.
- [ ] Decide the trust and eviction rule that replaces the read-ahead neighbourhood, for example the shown photo only, or LRU only.
- [ ] Survey CAMF use by the metadata record.

## Section order in originals

Measured on the example originals. The directory is always the last bytes of the file.

| Family | Order in the file (sizes for a full-size file) |
|---|---|
| DP Merrill, SD1 (v3.0) | large JPEG 7–9 MB at offset ~0, CAMF 1.8–2.2 MB, PROP 2 KB, raw 40–46 MB, 221 px thumbnail 15 KB, directory |
| DP1, DP2, SD15 Classic (v2.2–2.3) | as Merrill, with a 1.2–1.4 MB JPEG |
| dp Quattro (v4.1) | JPEG 11–15 MB at 0, CAMF 3.4–3.8 MB, raw 36–43 MB. dp0 adds a 160 px JPEG thumbnail, and its large JPEG is cropped, so it is never shown |
| sd Quattro, sd Quattro H (v4.2) | CAMF 4.6–4.8 MB at 0, raw 41–46 MB, JPEG 12–15 MB last |
| SD14 | PROP, CAMF, 221 px bitmap, raw, JPEG 2.6 MB last |
| SD9, SD10 | raw first, then bitmaps, CAMF, PROP. No JPEG |

Quattro has no PROP: its capture details are in the JPEG's Exif MakerNotes and the file header. For Merrill and dp Quattro a plain front-to-back read already delivers the JPEG first, at 13–24% of the file. Only sd Quattro and SD14 need reordering, at the cost of one extra seek.

## Prototype and measurements (2026-12-03)

Local branch `work/ordered-read`, commit 6d54f88, built on `work/interactive` 9f8a590. The commits after it on that branch are measurement only and are not for merging. `x3f::read_original_bytes` reads and checks the header, allocates the whole file's buffer, finds the largest embedded image through the existing `preview::locate` (wrapped in a recorder, so the bytes the locator reads are kept), reads that image and hands a copy to the caller, then reads every remaining gap in file order. Decoding reads the assembled buffer. In the GUI one thread decodes the JPEG and prepares a 2048 px preview, which the viewport draws instead of the scaled thumbnail. Every example original reads back byte-identical, and the handed-over preview equals `preview::read_full`. The prototype is about 470 lines including tests.

Stepping through 11 DP2 and DP3 Merrill originals on Linux (RTX 3050, NVMe): Right arrow, wait for the first render, wait 1.5 s, repeat. 30 steps per row, fresh disk cache per run, OS file cache dropped. The card rows throttle every original read to one shared 90 MB/s device, with no seek latency. Milliseconds from the key press:

| Medium | Build | Read-ahead | JPEG shown (median / p90) | Steps with no JPEG before the render | First render (median / p90) |
|---|---|---|---|---|---|
| 90 MB/s card, emulated | today | on (3 behind, 7 ahead) | 908 / 951 | 3 of 30 | 1114 / 1246 |
| 90 MB/s card, emulated | today | off | never | 30 of 30 | 1135 / 1278 |
| 90 MB/s card, emulated | prototype | off | 542 / 576 | 0 of 30 | 1036 / 1167 |
| cold NVMe | today | on | 240 / 306 | 0 of 30 | 395 / 436 |
| cold NVMe | today | off | never | 30 of 30 | 370 / 403 |
| cold NVMe | prototype | off | 454 / 469 | 27 of 30 | 433 / 496 |

Findings:

- On a card-speed medium the camera JPEG appears about 500 ms before the first render. Today, with read-ahead off, nothing better than the 221 px thumbnail shows for about 1.1 s.
- Read-ahead barely helps at card speed (about 230 ms before the render). Its cached preview loads at the Thumbnail tier, behind the selected photo's own load.
- Most of the prototype's delay is preparing the JPEG, not reading it. The bytes arrive after about 100 ms (Merrill) or 210 ms (Quattro). JPEG decode takes 110–230 ms and linear 2048 px preparation 140–260 ms.
- On fast storage the JPEG arrives after the render in 27 of 30 steps and slows the first render by about 60 ms (+17%), because its decode competes with the raw decode for CPU. Hence the first open condition.
- On the emulated card the render was about 100 ms faster than today. The cause is not established, so treat it as no regression rather than a gain.
- Handing metadata over early is not worth it: CAMF decompression and parsing take about 6 ms against a whole-file read of 690–915 ms at 90 MB/s.
- Not measured: a real SD card with seek latency and wake-up, rapid stepping without the settle, Quattro files in the GUI, and macOS.

## Removing read-ahead

It deletes roughly 350 production lines and 300 test lines: `disk_cache/window.rs`, the prefetch pass and queue in `disk_cache/worker.rs`, the neighbourhood settings and control in `disk_cache/mod.rs`, the browser's prefetch ordering, the settings panel's behind and ahead controls and status line, their preferences, about eight read-ahead tests, and the "Reading ahead" section of the disk cache specification with its mentions in browser previews and the `disk_cache` summary. The neighbourhood also decides which entries are trusted without a stat, the eviction priority (`lru::prune(nearby)`) and which summaries are kept, so its replacement is an owner decision, not a deletion.
