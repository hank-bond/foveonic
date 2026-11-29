---
summary: "Speed up edits and renders by widening narrow GPU passes and removing repeated host preparation, one measured slice at a time."
---

# Width and host performance

Two read-only audits in November 2026 found that much of the remaining time goes to two causes. Some GPU passes launch far fewer threads than the GPU has lanes, so each thread runs a long serial chain. Some host preparation is rebuilt on every edit although its inputs have not changed. This plan works through the findings one slice at a time on `perf/small-steps`, profiling each before and after.

## Tolerance

Agreed with the owner on 2026-11-28:

- **Exact:** bit-identical output.
- **Quality-safe:** rounding-level differences only, such as a reassociated sum or a different fused multiply-add on another backend. Allowed in Quality.
- **Speed-only:** small visible changes that still look close to Quality. Allowed in Speed.
- In Quality, a patch must match the same region of the whole-image render exactly. Every change must be deterministic and independent of patch position and size, so any split point in a tree or blocked scan is fixed by whole-frame coordinates, never by dispatch or patch size.

Lane counts for sizing: an M1 Pro has 2,048 GPU lanes and an RTX 3090 10,496, both in groups of 32. Each needs several times its lane count in flight to hide latency.

## How each slice is checked

- Measure with `profile_pipeline` (fresh renders) and `profile_editing` (warm edits), alternating base and candidate builds, and compare complete float outputs.
- Independent review before the long checks, then the required test plan.
- Windows results count only from a harness that builds exact revisions and fails loudly. Until then, record Mac results only.

## Done

M1 Pro, five warm runs per build. All outputs byte-identical on Metal.

| Slice | Result |
| --- | --- |
| Blue-pattern means once, blockers from a running count | Native sd Quattro H Speed 902 → 827 ms, Quality 1047 → 969 ms |
| Row-banding basis in residual lane order | Native Merrill about −10 ms (482 → 471, 521 → 513, 454 → 443 ms) |
| 16-bit sensor upload widened on the GPU | Quarter Merrill render 137 → 123 ms. Quattro and Classic decode to floats and are unchanged |
| Quattro tone curve eight positions at a time | Quattro Exposure edit 39.4 → 32.7 ms, noise edit 86 → 78 ms |

Rejected: loading the Merrill bilateral weight table into workgroup memory was 4–6% slower on the M1 Pro. Cached device reads beat the per-group table load and its occupancy cost.

## In progress

- [ ] **Adaptive Tone scoring.** One thread per candidate scored 4,096 bins and 1,235 regions serially. A first version uses 64 lanes per candidate and an ordered lane-0 sum: Merrill and Classic Exposure edits −29%, Quattro −15% on the M1 Pro. On DX12 it was not byte-identical and the Quattro noise edit rose from 143 to 191 ms in an uncontrolled run. Next: a fixed-order tree sum (Quality-safe) and 128–256 lanes, then retest on Windows with a trustworthy harness.

## Queue

Ordered by expected value. Classes are the tolerance tiers above.

1. [ ] **Quattro per-photo preparation (host, per edit, exact).** Every edit reruns HLP calibration, despeckle and cluster preparation, phase gains, highlight and optical preparation, whose inputs depend only on the photo. New payloads also defeat the recipe-key pointer check, so unchanged keys are byte-compared twice per edit; the HLP gain table alone is about 6.9 MB. Memoize per photo through the engine's existing per-source preparation cache, keep payloads in shared allocations, and stop node `key()` functions copying whole tables. About 50 nodes slice their tables into new keys today. Expected: most of the ~9 ms left per Quattro edit.
2. [ ] **Quattro tone curve (host, per edit).** Route the constant exposure-0 Adaptive basis through the per-source tone cache (exact). The de Casteljau cost grows with the square of the control-point count, which doubles per stop of negative exposure: estimated ~12 ms per edit at −1 EV and ~90 ms at −2 EV. Evaluate every 4th–8th position and interpolate (Quality-safe if below 16-bit rounding).
3. [ ] **Stage-1 constant tables (host, per edit, exact).** About 30,000 `powf` calls with no inputs per edit. Make them static.
4. [ ] **Classic fixed-point calibration (GPU, exact).** One thread per row walking 2,640 pixels; nothing is a true recurrence. One thread per pixel. Measured 25 ms at both native and quarter scale.
5. [ ] **Classic flare statistics (GPU, Quality-safe).** One lane sums about 290,000 samples per channel. Integer or fixed-order tree sum. Measured 12.3 ms at both scales.
6. [ ] **Quattro directional highlights (GPU, exact).** One thread per row or column with three serial passes and uncoalesced row reads. Per-pixel kernel that finds the nearest anchors. Measured 32 ms native. Also check `UNSET_ANCHOR_COORDINATE = 3000` in `highlight_restoration.wgsl`, which is a valid coordinate on lines longer than 3,000 pixels.
7. [ ] **Classic log reconstruction (GPU).** Serial filter per row with uncoalesced reads, 73 ms native. Shared-memory tiles, a lane per channel, and one dispatch for the independent residual and guide chains (exact). Blocked scan at fixed columns (Quality-safe).
8. [ ] **Classic ordered signed despeckle (GPU, exact).** 56 dispatches bound by dispatch latency. Parallel pass with an ordered fix-up for changed neighbours.
9. [ ] **Dehaze colour estimate (GPU, exact).** 256 single-lane workgroups in Quality, 16 in Speed. Integer atomics in 256-lane workgroups.
10. [ ] **Smaller GPU items.** Merrill cluster matching to 256 lanes; Quattro dark-offset stage with 63 of 64 lanes idle; Quattro two-scale recursive mean with channels and directions in separate lanes; Merrill highlight blue table divisions in parallel; Classic recursive chroma pooled sums; Classic highlight stream bands; Quattro dynamic-range fit as wavefronts.
11. [ ] **GUI host work.** Scopes build both modes on the UI thread for every update (about 5–10 ms). Rendered-preview readback runs about 8 million `powf` calls on one thread without cancellation.
12. [ ] **Photo open.** Quattro keeps 16-bit codes through cell assembly and widens on the GPU, halving its decoded source, cache entry and upload (owner agreed). Quattro plane prefix sums run serially per plane. Embedded-preview preparation is serial.
13. [ ] **Export.** Host RGB16 repacking, DNG profile fit, and the JPEG XL encoder's own thread pool outside the priority tiers.

Already wide, where only Speed approximations would help: Merrill noise bilateral, column bilateral, Quattro RGB prefilters and reconstruction.
