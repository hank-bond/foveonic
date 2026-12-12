---
summary: "Limiting the Merrill monochrome histogram to a zoomed patch reduces first-render time at the cost of slower pans and more retained GPU memory."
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

## Remaining decisions

- [ ] Review the first-patch gain against the pan and retention costs. Narrowing Column would require the overlapping blocks and every input row traversed by the histogram. Keep it shared across moves until there is evidence for that extra work.
- [ ] **One histogram dispatch per strip** (small cost). Strips are already independent and the scratch is cleared per strip, so output is byte-identical. Total GPU time is unchanged, but the admission ledger can interleave other work, which addresses the possible hitches only.
- [ ] **A faster whole-frame histogram.** Parallelism within a strip is not byte-identical, because the Float32 bin sums are ordered recurrences. Exact integer or fixed-point bin sums would make the order irrelevant and allow full parallelism. That changes output slightly and needs the owner's approval on photographs. Per-strip scratch banks were slower on M1 ([monochrome performance](./archived/monochrome-performance.md)) and are unmeasured on discrete GPUs.
