---
summary: "Zoomed Merrill monochrome patches compute the whole-frame histogram before the patch is cut, so they cost 1.6–1.8 times a colour patch per photo until the histogram is limited to the patch."
---

# Monochrome patch latency

Owner report, 2026-12-03: selecting one to eight Merrill HI photos is slower to first render in monochrome than in colour. Measured the same day on `work/interactive` (b447ade), with no code changed. The owner kept it out of the 0.10.0 release. The fixes below need approval before implementation. Requirements live in [monochrome rendering](../docs/specs/monochrome-rendering.md) and [view planning](../docs/specs/view-planning.md).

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

## Proposed fixes

- [ ] **Limit the histogram and Column stages to the patch** (largest gain, medium cost and risk). Each column's recurrence depends only on its own column window and on its strip's rows before the patch, in walking order. A patch therefore needs its columns plus the radius, over the strips it overlaps: for a 300x380 patch, about 1–2 of 8 strips and 7% of the columns. This needs a new reach kind ("strip column") and a column and strip window in the kernel. The Column stage's block means can be limited to the overlapping blocks the same way. Output stays byte-identical because the order is unchanged. A moved patch would recompute instead of reusing the retained whole-frame result (`retain_for_session`). Expected: mono patches close to colour.
- [ ] **One histogram dispatch per strip** (small cost). Strips are already independent and the scratch is cleared per strip, so output is byte-identical. Total GPU time is unchanged, but the admission ledger can interleave other work, which addresses the possible hitches only.
- [ ] **A faster whole-frame histogram.** Parallelism within a strip is not byte-identical, because the Float32 bin sums are ordered recurrences. Exact integer or fixed-point bin sums would make the order irrelevant and allow full parallelism. That changes output slightly and needs the owner's approval on photographs. Per-strip scratch banks were slower on M1 ([monochrome performance](./archived/monochrome-performance.md)) and are unmeasured on discrete GPUs.
