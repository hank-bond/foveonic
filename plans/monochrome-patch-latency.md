---
summary: "Limiting the Merrill monochrome histogram to a zoomed patch makes the first zoom faster; in the app the background full-size image serves later moves, and only loupe moves stay slower."
---

# Monochrome patch latency

Owner report, 2026-12-03: selecting one to eight Merrill HI photos is slower to first render in monochrome than in colour. Measured the same day on `work/interactive` (b447ade), with no code changed. The owner kept it out of the 0.10.0 release. Requirements live in [monochrome rendering](../docs/specs/monochrome-rendering.md) and [view planning](../docs/specs/view-planning.md).

## Findings

- **Fit (whole photos): no difference.** At the grids Fit uses (divisor 2, 4 or 8) a mono photo costs the same as a colour one, and selection-to-image times match on both hosts.
- **Zoomed native patches: mono is about 1.6–1.8 times slower per photo.** Patches render one after another, so the gap grows with the photo count: eight photos take 3.9 s instead of 2.5 s on the M1 Pro.
- **Cause: a mono patch computes the whole-frame native histogram filter**, and every stage before it, before the patch is cut out. In `graph/reach.rs` `Stage::Histogram` is whole and global and `Stage::Column` is global. The cut in `render/recipes/merrill/monochrome.rs` comes after the histogram. The histogram is also the one pass where mono is heavier than colour at native resolution, most of all on the discrete GPU.

First native patch per photo after zooming all photos to 200% from Fit (`scenarios.py --scenario cache-workflow`), M1 Pro at 1920x1080, Wall traces, median of 3 launches, ms from the zoom step:

| Photos | Colour first / last patch | Mono first / last patch | Per-patch desired to accepted, colour / mono |
|---|---|---|---|
| 2 | 296 / 563 | 482 / 945 | 422 / 706 |
| 4 | 309 / 1165 | 484 / 2042 | 704 / 1175 |
| 8 | 313 / 2492 | 481 / 3916 | 1318 / 2172 |

A mono patch (about 470 ms) costs as much as a whole native mono frame (423 ms warm, headless). A colour patch (about 290 ms) costs less than its whole frame (457 ms).

Per photo, headless `profile_pipeline --profile gpu`, 4 photos, median:

| Grid | M1 Pro warm ms, colour / mono | M1 Pro GPU ms, colour / mono (histogram) | RTX 3050 warm ms, colour / mono | RTX 3050 GPU ms, colour / mono (histogram) |
|---|---|---|---|---|
| /1 | 457 / 423 | 263 / 308 (173) | 343 / 425 | 199 / 313 (207) |
| /2 | 127 / 123 | 61 / 65 (30) | 120 / 138 | 49 / 68 (38) |
| /4 | 81 / 78 | 26 / 24 (8) | 71 / 75 | 17 / 21 (9) |
| /8 | 68 / 69 | 20 / 18 (3) | 60 / 61 | 11 / 11 (3) |

At native, mono has 20 nodes and 72 GPU passes requesting 2.6 GiB in total, and colour has 21 nodes and 117 passes requesting 4.3 GiB. Admission is therefore not the cause: both modes render photos one after another. Mono's extra pass is `MonoHistogram`. It runs one GPU lane per interior column (about 4.7k lanes at native), and each lane walks 8 strips of rows in order. That low parallelism costs most on the RTX 3050.

A single histogram dispatch of 30–330 ms is far over the 8 ms Viewport allowance, so it runs only on an empty queue and holds other work back while it runs. Total time is unchanged, but it may cause hitches. Not measured.

Limits: neither the owner's Retina display nor the owner's photos were used. The Linux host covered display scale 2 (selection to settled, no per-photo split).

## Histogram experiment (2026-12-12)

The existing rectangle planner can narrow the histogram's output while the column correction and directional guide stay whole. Each requested column starts at the original edge of each overlapping strip and follows its original direction. Earlier rows still update the bins in order. Only requested rows need the weighted sum. Border pixels come from the directional guide.

Compared with `fdb323a6` on the M1 Pro using `profile_pipeline`, Sunlight, monochrome noise 2 and snapshot regions. Each entry is the median of six warm headless renders across three alternating launches per build, in ms. The centred patch was 300 × 380. The two corner patches were 250 × 250 and 255 × 251.

| Photo | Centre | Top left | Bottom right | Whole |
|---|---|---|---|---|
| Blue parking sign | 404 → 228 | 408 → 223 | 403 → 220 | 415 → 410 |
| Hazy coast | 474 → 263 | 472 → 255 | 477 → 258 | 478 → 479 |

On the RTX 3050 the centres fell from 363 to 173 ms and 441 to 187 ms respectively, again with six warm renders per build. Whole frames took 373 against 369 ms and 449 against 450 ms. All six patches and both whole frames matched main on this backend too.

All eight output hashes matched. Repeated whole-frame float and TIFF comparisons were byte-identical. A session test compares crops with the whole frame through four rotations, then returns to Full. It also checks that moving the patch reuses mixing, directional filtering and column correction.

The first version took about 137 ms on the first pan because it recomputed the guide. Retaining both histogram inputs reduced that move to 11 ms. Across four 200-pixel horizontal moves on Blue parking sign, completed renders took 8–15 ms against 2–5 ms on main. The photo retained 308 MiB of GPU cache against 247 MiB on main, an extra scalar plane. The first patch saves about 200 ms in this session. A long pan or a return to Full has to pay for histogram work again. These timings measure the renderer and exclude display and scheduling.

## Native application check

Three alternating launches per build on the M1 Pro used the same two photographs, both in monochrome at noise 2, the Quality cache workflow with both photos zoomed to 200%, a 2 GiB memory budget and disk cache off. All six Wall traces passed with the same workload key. The window was 1440 × 1000 points at scale 2. These results include scheduling and exclude physical screen presentation.

| Median | Main | Candidate |
|---|---:|---:|
| First photo current | 525 ms | 347 ms |
| Both photos current | 1043 ms | 634 ms |
| Patch after last drag movement | 134 ms | 150 ms |
| Exposure change, both photos current | 8.5 ms | 9.1 ms |
| Peak process footprint | 1943 MiB | 1937 MiB |

The zoom gain and the drag cost were present in every pair. The small peak difference in this workflow gives no evidence of a process memory saving. The retained cache measurement above is specific to each active photo.

## Tock, long pans and follow-ups (2026-12-12)

The tock moved the histogram's session retention to the planner: `Storage::Rectangle` now names every input a session keeps in place of a main output stored as a rectangle, and the histogram restarts from both of its inputs. The recipe keeps its usual per-extract retention. The patch walk is bounded by the strip count, and the dispatch and sampling grid of sparse repair are checked against their shader.

**Long pan, then back to Full.** A temporary harness rendered in one session: a 1440 × 1000 patch at the centre (about a 1440 × 1000-point window at 200% and scale 2), then 12 coarse moves of 130 × 40 pixels or 60 fine moves of 26 × 8 pixels, then the whole frame. Monochrome noise 2, Sunlight, native scale. Each entry is the median of two trials in each of three launches after a discarded one, in ms. Memory is the session's retained GPU cache. Every render of the discarded trial was hashed: all 152 patches and whole frames matched main on both hosts for every build below.

RTX 3050 (media-box), Blue parking sign / Hazy coast:

| Build | Zoom | Coarse move | 12 coarse moves | 60 fine moves | Back to Full | Cache while panning / after Full, MiB |
|---|---|---|---|---|---|---|
| main `fdb323a6` | 377 / 447 | 2.8 / 2.6 | 47 / 46 | 186 / 181 | 17 / 18 | 262 / 438 |
| branch `faf6eb5b` | 221 / 268 | 36 / 44 | 433 / 572 | 2122 / 2724 | 217 / 276 | 324 / 500 |
| with border storage | 216 / 248 | 37 / 43 | 442 / 540 | 2078 / 2762 | 209 / 258 | 263 / 439 |
| and aligned storage (dropped) | 236 / 287 | 46 / 56 | 547 / 650 | 918 / 1711 | 217 / 271 | 263–277 / 439–447 |

The M1 Pro agreed. Main took 428 / 510 ms to zoom, 3.6–3.8 ms a move and 35 ms back to Full. With border storage, in a second run alternating with the branch, it took 332 / 382 ms against 320 / 388, 47–52 against 47–48 ms a move, and 207 / 241 ms back to Full. The cache sizes matched the RTX 3050's.

At this patch size the first zoom saves 140–200 ms. Every later move then costs 35–50 ms more than on main, and the return to Full 170–260 ms more, because main's first zoom computed the whole histogram, which serves every move and the return. Twelve coarse moves and the return cost about 0.6 s more than main on the RTX 3050. The author's 8–15 ms moves were for a 300 × 380 patch. The branch wins only when someone zooms and returns without moving, or makes one or two moves.

- [x] **Border storage (follow-up a): measured, then dropped (owner, 2026-12-12).** The histogram reads the directional guide only within its radius of the image edge. A border node stored that frame on its own grid, `2 × radius` wide, about 0.5 MiB on a Merrill, so a moved patch kept it instead of the whole guide: the retained cache was 263 MiB, against 324 without it and 262 on main. Latency did not change. A later general design, checkpoints stored as guarded areas (a list of rectangles), will replace this one-off storage shape, so the node was removed (`bcbf1fa6`) and a moved patch keeps the whole directional guide again. In the app, measured with `zoom-pan` and `loupe-pan` on the M1 Pro, that costs 61 MiB per monochrome photo: one photo retains 369 MiB after its patch and 834 MiB after the full-size image, against 308 and 773 with the border node; under the loupe, 362 against 301 MiB for one photo and 336 against 276 MiB for two. Main's whole-frame histogram keeps no guide for a patch, so this is 61 MiB above main. Outputs stay byte-identical to main on Metal: `profile_pipeline` float hashes of both photos whole and as centre, top-left and bottom-right patches matched main `3b355bf8`, and `monochrome_regional_views_match_whole_frame` checks moved patches in one session against the whole frame.
- [x] **Aligned storage (follow-up b): measured and dropped.** Storing the histogram on whole strips of rows and 256-column blocks lets a move inside the block reuse it. Fine moves fell to a 6–8 ms median, but a move that leaves the block recomputes a larger rectangle (p90 44–70 ms). Coarse moves and the zoom got slower by 10–40 ms. Storing whole strips across the full width made moves across a strip cost 115–145 ms on the rotated Blue parking sign. Neither variant approaches main's moves.
- [x] **Web build: covered by web-check.** On the base, web-check on the M1 Pro fails: the browser panics in `std`'s unsupported path parsing when it opens a Merrill. With the branch's fix it passes, so the change gate's web-check job keeps the fix covered.
- [x] **Patch memory estimate.** The patch histogram's bin scratch, `columns × 8 KiB`, could exceed the generic seed (four times its outputs) for patches under about 680 rows. In a cold-process log, a 1440 × 1000 pan's Monochrome nodes peaked at 17.7 MB, against a seed of about 24 MB. The app's first render of a photo is always a whole frame, which teaches the kind's estimate before any patch, so no contract was added.
- [x] **Final review.** The independent review found no correctness issue. It added a GPU-free planner test for the two-input restart, a comment for the strip walk's divisibility, the grid constant in sparse selection, and restored the highlight contract's reason.
- [x] **Headed measurement of the trade-off.** See [headed pans and the loupe](#headed-pans-and-the-loupe-2026-12-12). Recommendation: keep the patch histogram. In the app the background full-size image hides the slower moves and return for zoomed views, the first zoom is 150–340 ms faster, and memory matches. The loupe pays about 26 ms per move.
- [ ] **Loupe overscan (proposal).** Have `loupe_tool::geometry` take its region from `smart::patch_region`, so the loupe and zoomed views share one overscan rule. A larger overscan lets more small lens moves reuse a patch; measure `loupe-pan` before and after.
- [ ] **For the owner: the histogram trade-off.** Options: keep the branch's faster first zoom and slower moves; return to main's whole-frame histogram (keeping the Quattro changes); or store the whole histogram once the patch first moves, so later moves and the return to Full cost what they cost on main. That would need the planner to know a different rectangle of the output is already cached, which it does not today, and it is a policy for every rectangle-stored operation.

## Headed pans and the loupe (2026-12-12)

The `zoom-pan` and `loupe-pan` scenarios time the trade-off in the real app with its scheduler and background full-size image. Blue parking sign and Hazy coast in monochrome noise 2, Sunlight, Quality, a 4 GiB memory target, disk cache off, a 1440 × 1000-point window at scale 1 on the M1 Pro. Each build ran one discarded and three measured launches per case, alternating, both with the scenario added to it (base `fdb323a6`, branch `c8f199db`). Zoom goes to 200% from Fit. Twelve drags of 130 × 40 native pixels follow, each with a one-second look once its detail is covered, then one continuous 60-frame move back, then Fit. The loupe (Large, 200%) makes the same moves over the first photo. Times are medians in ms from the zoom, or from each move's last input to native detail covering the view; the 120 ms settle is included. Memory is the retained GPU cache.

| Median | Base, 1 photo | Branch, 1 photo | Base, 2 photos | Branch, 2 photos |
|---|---:|---:|---:|---:|
| Zoom: first photo's patch | 561 | 397 | 544 | 395 |
| Zoom: every photo's patch | 561 | 397 | 1102 | 763 |
| Zoom: full-size image complete | 1078 | 1024 | 1642 | 1601 |
| Paused drag, each | 8 | 8 | 8 | 8 |
| Fast move | 6 | 8 | 8 | 8 |
| Return to Fit | 12 | 11 | 7 | 11 |
| Retained after the patch / after full size, MiB | 307 / 767 | 308 / 768 | 526 / 1483 | 527 / 1484 |
| Loupe: first patch | 572 | 403 | 559 | 436 |
| Loupe: paused move, each | 153 | 179 | 152 | 179 |
| Loupe: twelve paused moves | 1893 | 2123 | 1862 | 2143 |
| Loupe: fast move | 168 | 183 | 154 | 236 |

- **The full-size follow-up serves every zoomed move on both builds.** It completed about 0.5 s after the patch on the base and 0.6 s on the branch, so the branch's whole histogram arrives no later in time from the zoom. Every drag and the fast move were covered by it, without a patch render, and returning to Fit reused the tile's whole image on both. The headless harness's slower moves and return appear in the app only when a person moves within about 0.6 s of the zoom, before the full-size image completes, since a move cancels it.
- **Retained memory is the same on both builds.** The branch's gain is the faster first zoom, not memory. The scenario first recorded 51 and 277 MiB after the branch's patches. Those readings were taken before the worker had counted the patch. The worker now delivers a tick's results after the trim that follows it, and each image carries the memory that trim left (`aa15696b`); the scenarios read memory off the last delivered image. Rerun on the branch, it records 308 / 768 MiB for one photo and 527 / 1484 MiB for two. In colour it records 598 / 1177 MiB for one photo. Under the loupe the branch keeps about 300 MiB for one mono photo and 455 MiB in colour. The base was not rerun. Its figures match the branch's.
- **The loupe is the one place the trade-off shows.** It never gets a full-size image, so every lens move renders a patch: about 26 ms more per move on the branch (patch render medians 20 → 37 ms for one photo), which cancels the 170 ms first-patch gain after about six moves.

### The loupe's render path

The loupe goes through the same planner as a zoomed view: `view_plan::plan` with `ViewMode::Loupe`, the same `patch_for` reuse test, the same 120 ms settle, the same publication order (patches first) and the same rectangle request, so the engine's reach and rectangle storage are shared. It reuses a current full-size image. Two differences remain. It plans no full-size follow-up, which [viewport workflows](../docs/specs/viewport-workflows.md) requires ("Loupe movement must not unconditionally start a whole-image render"). And its patch region adds its own 32-pixel overscan in `loupe_tool::geometry`, where a zoomed patch uses `smart::patch_region`'s 64. Unifying the overscan is a one-line change with identical output, but it changes the loupe's patch size and so its timing; it is proposed below rather than made here.

## Delivery after the trim (2026-12-12)

The owner decided that delivery ends a render: the worker trims the working set before it sends the result, so the memory a result carries counts it. This replaced timestamps on results and memory status (`9971e7c7`). Whether the trim delays the patch was measured with `zoom-pan` in monochrome on the M1 Pro, before (`865280c9`) and after (`aa15696b`), alternating, one discarded and three measured launches per case, ms from the zoom:

| Median (range) | Before | After |
|---|---:|---:|
| 1 photo: patch covers the view | 379 (375–400) | 407 (388–410) |
| 2 photos: first patch | 398 (388–403) | 388 (362–408) |
| 2 photos: last patch | 788 (787–798) | 795 (735–830) |
| Paused drag, each | 8.3 | 8.4 |

The differences are within launch-to-launch spread.

A second comparison (same builds and host, three alternating launches each, the trim now under a `memory.worker_trim` span) covered motion and continuous drags. The trim takes 0.8–1.7 ms at the median and at most 3.7 ms per tick, and a result now reaches the reply 1–2 ms after its job finishes (at most 5.6 ms). No delivery waited for a view to stop moving in `loupe-pan`, `zoom-pan` or `smoothness`. Their frame gaps, fast-move coverage and pan updates match the base within spread. Dragging a slider across four photographs is the exception. The update gaps are unchanged (p90 16.9 ms), but the median time from input to the update doubled from 8.4 ms to 16.7 ms in each launch. The trim pushes the delivery past the next frame about half the time.

The `run_ahead_work_waits_until_viewport_work_rests` test holds the tick that finishes the viewport job (`finish_hold`). This preserves its long-step coverage, and it fails when the scheduler stops arming the rest at the end of the tick. The worker now takes up new work right after it delivers. As a result, `composition_keeps_pending_exposure_and_explicit_quality_changes_are_numerical` could render revision 2's exposure alone before revision 3 replaced it (4 of 6 runs on the RTX 3050). That is the scheduler's normal handling of an edit that arrives first, and revision 3 still carried the exposure. The test now holds the first delivery, so it pins one numerical render deterministically. The multi-edit smoke no longer records `over_target_bytes`, which only memory status carries.

## Remaining decisions

- [ ] **For the owner: node names.** The Merrill monochrome recipe names its node kinds `Stage::…` (`nodes/monochrome/parameters.rs`), while [concepts](../docs/architecture/concepts.md) calls them nodes. Nothing was renamed here.

- [ ] Review the first-patch gain against the pan and retention costs. Narrowing Column would require the overlapping blocks and every input row traversed by the histogram. Keep it shared across moves until there is evidence for that extra work.
- [ ] **One histogram dispatch per strip** (small cost). Strips are already independent and the scratch is cleared per strip, so output is byte-identical. Total GPU time is unchanged, but the admission ledger can interleave other work, which addresses the possible hitches only.
- [ ] **A faster whole-frame histogram.** Parallelism within a strip is not byte-identical, because the Float32 bin sums are ordered recurrences. Exact integer or fixed-point bin sums would make the order irrelevant and allow full parallelism. That changes output slightly and needs the owner's approval on photographs. Per-strip scratch banks were slower on M1 ([monochrome performance](./archived/monochrome-performance.md)) and are unmeasured on discrete GPUs.
