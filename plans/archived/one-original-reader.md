---
summary: "Take everything from an original through one read-through reader that reads each part once, in display order, and hands the same bytes to the disk cache."
status: archived
---

# One reader of an original

Read-ahead and the embedded display preview were removed. CAMF use still needs a survey. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

Owner direction, 2026-12-03. The pieces below ship together. Each is specified and approved before implementation. This plan does not authorize implementation. Requirements it changes live in the [disk cache](../../docs/specs/disk-cache.md), [browser previews](../../docs/specs/browser-previews.md), [X3F input](../../docs/specs/x3f-input.md) and [interactive rendering](../../docs/specs/interactive-rendering.md) specifications.

## Goal

One owner reads originals. Today the display's open, the disk cache writer, read-ahead and the metadata loader each read the file their own way, and the selected photo's thumbnail and camera JPEG are read twice. Removable cards are slow, so every extra read is visible.

## Decisions

- **Read-through reader.** One interface for everything taken from an original, asked for by part: the metadata record, the thumbnail, the camera preview and the sections for decoding. A hit returns the cached part, with the source identity checked once per request in one place. A miss reads from the source into one immutable buffer (`Arc<[u8]>`), returns it, and hands the same `Arc` to the disk cache writer, with no copy and no second read. Derived parts, such as the prepared display preview, are get-or-compute under the source identity. Nothing returns or caches mutable data. Consumers decode into their own buffers.
- **No early camera JPEG and no ordered sections.** Owner decision, 2026-12-05, after measuring the owner's card (below). A warm card delivers a whole original in about 0.3 s, so a Speed render arrives about as soon as a prepared camera JPEG would, and preparing the JPEG slows that render. The reader reads in file order. The `work/ordered-read` prototype is not merged.
- **Read-ahead goes entirely.** Owner decision, 2026-12-11, on the measurements under "Removing read-ahead". The "Look behind" and "Look ahead" settings go with it. Every cache entry is used only after re-checking its original's identity at use, and eviction is plain least-recently-used.
- **The double read goes.** The open hands the bytes it already read to the cache writer. Today `selection::prepare` rereads the thumbnail and the camera JPEG (about 8.5 MB on Merrill) from the original after each open.
- **The status bar's read and render colours ship with this.** The progress bar fills light blue while the original is read and a darker blue while it renders. Prototype: local branch `fix/status-colours` (c6cafa7), which also updates the interactive rendering specification.
- **Metadata naming.** The part is called "metadata (record, calibration)". The record is what is stored and browsed. Reading the record today pulls the whole compressed CAMF section (about 1.9 MB on Merrill and Quattro). Survey which record facts truly need CAMF and take the rest from PROP or Exif.

## Open conditions

- [x] Measure on the owner's real SD card on macOS, including the cost of waking an idle card. See "Owner's card" below.
- [x] Decide the trust and eviction rule that replaces the read-ahead neighbourhood: re-check identity at use for every entry, plain LRU (owner, 2026-12-11).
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

## Owner's card (2026-12-05)

DP3 Merrill originals on the owner's card in this MacBook's built-in reader, timed by a read-only script with the OS file cache bypassed (`F_NOCACHE`), each file read once, front to back:

| Card state | Read speed | Camera JPEG bytes in | Whole original (about 50 MB) |
|---|---|---|---|
| First reads after a long idle, about 2.5 s | about 30 MB/s | about 250 ms | about 1.6 s |
| Warm | about 200 MB/s | 30–50 ms | 230–340 ms |
| After 30 s, 2 min or 10 min idle | about 200 MB/s, no slow start | 25–55 ms | 250–350 ms |

The camera JPEG of a Merrill original is its first section, so file order already reads it first. JPEG decode and 2048 px preparation take 250–490 ms (measured below), about as long as reading the whole original from a warm card. Only the slow start would let the JPEG show first, by about 1 s, and only for the first few originals. It came once, on the first reads of the session, and never again after idles of up to 10 minutes.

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

Measured on broken-screen-macbook-pro (2026-12-11), read-ahead on (3 behind, 7 ahead) against off: render latency on SSD and on an emulated 40 MB/s source was within noise for Merrill and Quattro. Its embedded-preview stand-in never appeared before the render either way. Capture details appeared in 8–9 ms either way, because the folder pass reads them, and cached previews appeared equally. Each neighbour cost 1.3–1.5 s of CPU and 9–14 MB of reads, and passes rarely completed.

Agreed behaviour (owner, 2026-12-11):

- Remove the neighbourhood queue and pass, the Look behind and Look ahead settings and preferences, the status line, the browser's prefetch ordering, their tests and specification text. Opening a photo still writes its own entry.
- Use an entry only after re-checking its original's identity at use, a metadata check. One rule, no neighbourhood special case. A recipe edited outside the app is still picked up.
- Evict in plain least-recently-used order for now. Eviction by value comes later.
- Saved preferences holding the removed counts still load.
- `latency-warm-disk-8` primes the cache by opening its photos.

Progress on `work/remove-read-ahead`:

- [x] Specification: [disk cache](../../docs/specs/disk-cache.md), [browser previews](../../docs/specs/browser-previews.md) and the scheduling and architecture mentions.
- [x] Behavioural tests for trust at use, outside recipe edits and LRU eviction.
- [x] Remove read-ahead, its settings, status and browser ordering.
- [x] Tock and independent review.
- [x] Checks and comparison with main (broken-screen-macbook-pro, 2026-12-11): fmt, native and browser Clippy, workspace and Python suites, the touched disk-cache and worker ignored tests, 16 native smoke jobs, the warm-disk scenario and the lifecycle journey passed. `latency-warm-disk-8`, `latency-cached-switch-8`, `latency-browse-warm-edit-8` and `latency-initial-1`, with peak memory, were all within noise of main.

Discoveries:

- Selection records copied the saved recipe, and only reading ahead refreshed that copy from the sidecar. Without it an outside edit would never reach the record, so records no longer hold the recipe: readers take it from the sidecar, its one owner, at a cost of one small file read per use. This also removes the pending-recipe updates the app's own saves needed, and a record is no longer lost when the recipe changes or is malformed while it is written.
- The verified identities the cache keeps also serve the display's replaced-original check (`source_origin`). Read-ahead refreshed them for neighbours. Now every identity check at use refreshes them, and they last while their folder is open.
- With read-ahead gone, nothing in production starts a new speculative epoch (`Gate::interrupt_speculative`), so it is now test-only. Viewport demand still interrupts speculative work. Whether the epoch itself can go is left for a later look.

## Removing the embedded display preview

Measured (2026-12-11): opening a photo wrote a cache entry whose display preview was the camera's largest embedded JPEG resized to 2048 px. Preparing it cost 380–574 ms of CPU on the cache thread and about 13 MB per entry. It never appeared before the photographic render, on SSD or an emulated slow source, the render's preview overwrote the same file, and a revisit with the entry was slower than without it.

Agreed behaviour (owner, 2026-12-11):

- Remove the larger embedded preview everywhere: its preparation, storage, its part in the entry completeness check and any use as a stand-in while a render is pending.
- Keep the small embedded thumbnail for uncached files, the selection record, previews derived from completed renders and the embedded colour handling the thumbnail uses.
- Earlier entries holding an embedded preview are treated as absent.

Progress on `work/no-embedded-preview`:

- [x] Specification: [browser previews](../../docs/specs/browser-previews.md), [disk cache](../../docs/specs/disk-cache.md) and the Quick Look framing reference.
- [x] Remove the preparation, storage and completeness check.
- [x] Tock and independent review.
- [x] Checks and comparison with main (2026-12-12): fmt, native and browser Clippy, docs index. media-box: Python suites, `gui_correctness-standard`, 31 native smoke jobs, the warm-disk scenario and the lifecycle journey, and the disk-cache and GUI preview ignored tests. windows-box: workspace tests. broken-screen-macbook-pro: `gui_correctness-standard-macos`. On windows-box `gui_correctness-standard` failed only `continuous_drag_makes_progress_then_settles_with_matching_scopes`, a known Intel UHD 630 failure. Against main on broken-screen-macbook-pro with memory: `latency-warm-disk-8` peak memory fell from 2169 to 1638 MiB (−24.5%); its time and `latency-initial-1`, `latency-initial-8` and `latency-cached-switch-8` were within noise.

Discoveries:

- Earlier entries could not simply be ignored by dropping the header's `rendered` flag: an old embedded entry's key matches an uncalibrated photo without defaults, so it would be served as a rendered preview. The preview format moved to `FOVPRE27` instead. Every rendered preview cached by an earlier version is discarded once and rendered again on its next open; the old files are never used again and leave through LRU eviction or the next reboot.
- Opening a photo now marks only its record used. A rendered preview is marked when it is actually served.
