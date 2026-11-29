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

M1 Pro, five warm runs per build, each slice against the branch before it. "Exact" means byte-identical on Metal.

| Slice | Result |
| --- | --- |
| Blue-pattern means once, blockers from a running count | Exact. Native sd Quattro H Speed 902 → 827 ms, Quality 1047 → 969 ms |
| Row-banding basis in residual lane order | Exact. Native Merrill about −10 ms (482 → 471, 521 → 513, 454 → 443 ms) |
| 16-bit sensor upload widened on the GPU | Exact. Quarter Merrill render 137 → 123 ms |
| Quattro tone curve eight positions at a time | Exact. Quattro Exposure edit 39.4 → 32.7 ms, noise edit 86 → 78 ms |
| Adaptive Tone scoring: 256 lanes per candidate, fixed-stride lane sums and a fixed-order tree | Rounding-level. Exposure edits Merrill 23.1 → 14.1 ms, Quattro 34.5 → 21.1 ms, sd14 19.8 → 9.8 ms; Quattro noise edit 78 → 66.5 ms; fresh renders 3–13% faster. Largest difference 3.4e-4 of peak in under 0.005% of samples |
| Quattro tone curve: exact every 8th quarter position, cubic Hermite between | Tables within 6 codes of 65,535 across all modes, ±2 EV and ±2 tone controls; accepted in Quality by the owner on 2026-11-28 as invisible (about 0.01% of the range). Quattro edits at −1.75 EV: noise 116 → 73 ms, Exposure 67 → 23.5 ms; fresh quarter render at −1.75 EV 266 → 223 ms. Largest render difference 3.4e-4 of peak |
| Adaptive Tone regional summaries: one 64-lane workgroup per region with a fixed-order tree | Rounding-level, at most 2.5e-4 of peak. Exposure edits Merrill 13.2 → 10.2 ms, sd14 10.0 → 8.7 ms, Quattro 17.5 → 16.9 ms |
| Static stage-1 noise tables | Exact; part of the Quattro rows above |
| Classic fixed-point correction one thread per pixel, gain segments found once | Exact. sd9 186 → 171 ms, sd10 178 → 163 ms, sd14 160 → 154 ms native, 73.5 → 67.8 ms quarter |
| Quattro directional highlights one thread per pixel | Exact on the photographs measured; DP2 native 708 → 702 ms, sd Quattro H 815 → 799 ms. Removes the `3000` unset-anchor value, which was also a valid coordinate on lines longer than 3,000 pixels |
| Dehaze Quality tail partition: 256 lanes per partition with workgroup atomics and counted carries | Exact. Auto Dehaze renders: Merrill quarter 149 → 113 ms, native 593 → 545 ms; Quattro quarter 227 → 215 ms |
| Quattro dark-offset jobs one per lane; Merrill cluster matching 64 → 256 lanes | Exact; within noise on the photographs measured |
| Quattro 16-bit sensor codes through cell assembly, widened on the GPU | Exact. Decoded source and new cache entries halve; decode 52.9 → 48.5 ms (DP2), 64.0 → 58.4 ms (sd Quattro H); quarter DP2 render 209 → 198 ms |
| GUI scope plot images built on first draw of their mode | Removes about 260,000 `ln` evaluations per scope reply from the UI thread when a mode is not shown |
| X3F plane row sums in parallel after one serial pass finds each row's starting pair, run as their own phase from the file's thread | Exact. Fresh single-photo decode: DP2 Quattro 49.5 → 43.4 ms, sd Quattro H 59.5 → 51.5 ms, Merrill 40.9 → 36.6 ms. Overlapped decodes while browsing are not yet measured: the row phase now queues behind the next photo's fragments. A first version summed rows inside the plane tasks, which can deadlock a worker against a paused lower-tier job; `decode_pool::rows` now asserts that it runs outside the pool |

Rejected:

- **Merrill bilateral weight table in workgroup memory.** 4–6% slower on the M1 Pro; cached device reads beat the per-group table load and its occupancy cost.
- **Adaptive Tone with 64 lanes and an ordered lane-0 sum.** Exact on Metal, but filled at most a fifth of an RTX 3090 and was slower and not identical on DX12 in an uncontrolled run. Replaced by the 256-lane tree above.
- **Tiling the Classic log-reconstruction row recurrences through workgroup memory.** Classic renders became 18–31% slower on the M1 Pro; the barrier between tiles cost more than the uncoalesced reads. Measured once in a batch disturbed by another session's test run, so worth one quiet recheck.
- **A fixed-order tree for the Classic flare statistics.** The ~290,000-sample Float32 sum feeds a truncated Q14 offset, and the tree changed sd9 and sd10 by up to 0.5% of peak in under 1% of samples.
- **A tree sum, and separately a parallel division with an ordered sum, for Merrill's highlight blue correction table.** The tree changed renders by about 1e-4 of peak without Dehaze but up to 1% of peak over half the hazy coast with Auto Dehaze; the second changed 1% of samples by 4e-4, with no speed gain.

## Stacked result

Release head `9e9602f` against this branch at `d766f20` on the M1 Pro, alternating builds, medians of warm runs. Every output differs from the release by at most 5.8e-4 of peak.

| Case | Release | Branch |
| --- | ---: | ---: |
| Exposure edit, DP2 Quattro, quarter | 39.1 ms | 17.8 ms |
| Exposure edit, sd14, quarter | 19.7 ms | 10.1 ms |
| Noise edit, DP2 Quattro at −1.5 EV, quarter | 114.8 ms | 69.5 ms |
| Exposure edit, Merrill, quarter | 24.3 ms | 16.7 ms |
| Noise edit, Merrill, quarter | 29.0 ms | 20.2 ms |
| Noise edit, DP2 Quattro, quarter | 86.4 ms | 64.2 ms |
| Fresh Auto Dehaze, Merrill hazy coast, quarter | 170.8 ms | 113.6 ms |
| Fresh DP2 Quattro, quarter, −1.5 EV | 264.2 ms | 205.6 ms |
| Fresh sd14, quarter | 82.8 ms | 68.4 ms |
| Fresh Merrill, quarter | 127.7 ms | 108.5 ms |
| Fresh DP2 Quattro, quarter | 232.1 ms | 199.9 ms |
| Fresh sd Quattro H, native Speed | 896.3 ms | 789.3 ms |
| Fresh DP2 Classic, native | 215.8 ms | 192.2 ms |
| Fresh sd14, native | 168.5 ms | 154.2 ms |
| Fresh Merrill, native Speed / Quality | 468 / 513 ms | 449 / 492 ms |
| Fresh DP2 Quattro, native Speed | 606.6 ms | 584.5 ms |
| Decode DP2 Quattro / sd Quattro H / Merrill | 53 / 64 / 39 ms | 43 / 52 / 35 ms |

Peak memory footprint of one fresh render from launch (macOS, includes GPU memory), release head against `460e214`: Merrill quarter 941 → 839 MiB, DP2 Quattro quarter 1030 → 970 MiB, DP2 Quattro native 1461 → 1424 MiB; Merrill native (1986 MiB) and sd14 native (776 MiB) unchanged.

On the RTX 3090 (DX12), the first comparison showed Merrill quarter renders 63% slower and edits clustered at multiples of 16 ms. Bisection found no responsible slice: the completion wait rounded every graph tick up to the Windows timer tick (see the [optimization log](../docs/optimization-log.md#poll-with-a-sleep-not-a-timed-wait-on-windows)). With that fixed on both sides (medians, release → branch, 9 rounds for Merrill):

| Case | Release | Branch |
|---|---|---|
| Merrill quarter Quality | 83.5 ms | 61.9 ms |
| Hazy coast quarter, Auto Dehaze | 124.3 ms | 110.8 ms |
| DP2 Quattro quarter, −1.5 EV | 441.5 ms | 129.7 ms |
| sd Quattro H native Speed | 332.4 ms | 284.9 ms |
| Quattro Exposure edit | 64.1 ms | 20.6 ms |
| Merrill noise edit | 18.2 ms | 9.7 ms |

The fix alone took the release's Merrill quarter render from 152 to 83 ms and its Merrill noise edit from 64 to 18 ms. Occasional slow rounds (up to 173 ms) are warm-up: printing 20 warm renders per process shows both builds start at 60–130 ms and settle within about 5 renders, the branch at 56 ms and the release at 58 ms. The A/B harness discards only 4 warm renders, which is not always enough on the RTX 3090.

## In progress

- [ ] **Adaptive Tone scoring: Windows check.** Done on the Mac (below). Confirm speed and rounding-level output on DX12 once the Windows harness builds exact revisions.

## Round two (2026-11-29)

- [x] **Windows timed waits.** GPU completion polls sleep instead of waiting on a channel. A paused pool worker's idle loop sleeps too, and Windows pickup of a new pool job fell from 16 ms to about 1 ms (test `paused_pool_workers_pick_up_new_jobs_within_milliseconds`). Spinning between completion polls instead of sleeping gained 0.2–3 ms per render on the RTX 3090 and was rejected.
- [x] **Half-float display textures.** A photograph shown on its own uses `Rgba16Float`, halving resident display memory (about 235 → 118 MB for a full Merrill view). Inspection layouts and comparison pairs keep `Rgba32Float`. The inspect and viewport acceptance smoke jobs (scopes, inspection, display, comparison, fast, smart, crop, rotate) passed on the M1 Pro, and the texture tests passed on DX12.
- [x] **Rejected trials.** Submitting each graph tick as one command buffer, or sharing one encoder per tick, was 2–11% slower on the M1 Pro. Reusing the small per-dispatch uniform buffers changed fresh renders and edits by −1 to +6%, within noise.
- [ ] **GPU buffer recycling. Deferred as a future option (owner, 2026-11-29).** About 300 node call sites allocate temporaries through `Gpu::storage`. Only image outputs go through `Scratch`, which saw no reuse. A throwaway exact-size pool, clearing each reused buffer, kept output identical (macOS, M1 Pro):

  | Case | Now | 256 MiB spare | 1 GiB spare |
  |---|---|---|---|
  | Merrill quarter | 104 ms, 839 MiB peak | 103 ms, 839 MiB | 67 ms, 1136 MiB |
  | DP2 Quattro quarter | 194 ms, 968 MiB | 154 ms, 855 MiB (lower peak, one round, unconfirmed) | 130 ms, 1481 MiB |
  | Merrill native | 487 ms, 1987 MiB | 459 ms, 1987 MiB | 451 ms, 2042 MiB |
  | sd14 quarter | 66 ms | 67 ms | 66 ms |

  Without clearing, output differed: some node relies on wgpu's zero-filled buffers. The cost is buffer creation, not wgpu's clear.

  Emptying the pool at the end of each job (1 GiB cap within the job, measured on the development Mac) gained little and raised peak memory: Quattro quarter −8% (+509 MiB), Merrill native −5%, Merrill quarter unchanged (+284 MiB). The gain comes from reusing buffers across renders, so it needs spare storage kept between renders. In the real app (scenario runner, M1 Pro, one round per setting, with a throwaway pool in `Gpu::storage` sized by an environment variable), idle footprint rose by about the full spare size, because the app keeps spare resident beside its caches:

  | Scenario | Spare 0 | 256 MiB | 512 MiB | 1 GiB |
  |---|---|---|---|---|
  | 1 photo, warm edit | 35 ms, 1265 MiB idle | 31 ms, 1486 | 31 ms, 1689 | 35 ms, 2157 |
  | 2-up Merrill, warm edit | 32 ms, 1304 MiB | 33 ms, 1452 | 30 ms, 1683 | 31 ms, 2297 |
  | 8-up Merrill, warm edit | 102 ms, 2254 MiB | 101 ms, 2283 | 106 ms, 2630 | 55 ms, 3147 |
  | 8-up Merrill, slider drag | 234 ms | 237 ms | 185 ms | 236 ms |
  | Native zoom, 2 photos | 1290 ms, 1842 MiB | 1219 ms, 2005 | 1187 ms, 2181 | 1209 ms, 2755 |
  | 8-up mixed cameras, warm edit | 115 ms | 117 ms | 119 ms | 127 ms |

  Only 8-up same-camera editing gained clearly, and only at 1 GiB. Mixed cameras gained nothing, because sizes rarely repeat. The owner deferred it: the memory cache budget is usually used up quickly unless set very high, so there is rarely room for spare. If revisited, let spare use only the free part of the existing memory budget and release it first, rather than adding a setting. Measure DX12 on a discrete GPU first. The reviewed design: one recycler owned by `Gpu` and shared by its executors, buffers returned when their last guard drops (after their commands are submitted), cleared by the first encoder that uses them, spare counted in the engine's memory accounting and released before anything else under memory pressure, and eviction by sizes the last job did not request rather than oldest-first. `Scratch` would be removed.

## Queue

Ordered by expected value. Classes are the tolerance tiers above.

1. **Per-photo preparation:** deferred to the [coherence cleanup](./coherence-cleanup.md) as an architecture item (owner, 2026-11-28).
2. [x] **Quattro tone curve (host, per edit).** The de Casteljau cost grows with the square of the control-point count, which doubles per stop of negative exposure: estimated ~12 ms per edit at −1 EV and ~90 ms at −2 EV. Evaluate every 4th–8th position and interpolate (Quality-safe if below 16-bit rounding). Caching the exposure-0 Adaptive basis belongs to the deferred per-photo preparation.
3. [x] **Stage-1 constant tables (host, per edit, exact).** About 30,000 `powf` calls with no inputs per edit. Make them static.
4. [x] **Classic fixed-point calibration (GPU, exact).** One thread per row walking 2,640 pixels; nothing is a true recurrence. One thread per pixel. Measured 25 ms at both native and quarter scale.
5. [x] **Classic flare statistics (GPU, Quality-safe).** Rejected; see Done. One lane sums about 290,000 samples per channel. Integer or fixed-order tree sum. Measured 12.3 ms at both scales.
6. [x] **Quattro directional highlights (GPU, exact).** One thread per row or column with three serial passes and uncoalesced row reads. Per-pixel kernel that finds the nearest anchors. Measured 32 ms native. Also check `UNSET_ANCHOR_COORDINATE = 3000` in `highlight_restoration.wgsl`, which is a valid coordinate on lines longer than 3,000 pixels.
7. [x] **Classic log reconstruction (GPU).** Rejected (see Done): tiling the row recurrences through workgroup memory was slower. Original note: Serial filter per row with uncoalesced reads, 73 ms native. Shared-memory tiles, a lane per channel, and one dispatch for the independent residual and guide chains (exact). Blocked scan at fixed columns (Quality-safe).
8. [ ] **Classic ordered signed despeckle (GPU, exact). Parked:** the sweep is bound by per-row latency (two barriers per row over every row), so larger batches would not help; only the speculative rewrite would. About 10 ms per fresh Classic render. 56 dispatches bound by dispatch latency. Parallel pass with an ordered fix-up for changed neighbours.
9. [x] **Dehaze colour estimate (GPU, exact).** Quality tail done; the Speed heap partition is unchanged. 256 single-lane workgroups in Quality, 16 in Speed. Integer atomics in 256-lane workgroups.
10. [ ] **Smaller GPU items.** Merrill cluster matching to 256 lanes; Quattro dark-offset stage with 63 of 64 lanes idle; Quattro two-scale recursive mean with channels and directions in separate lanes; Merrill highlight blue table divisions in parallel; Classic recursive chroma pooled sums; Classic highlight stream bands; Quattro dynamic-range fit as wavefronts.
11. [ ] **GUI host work.** Done: scope images are built lazily. Remaining: rendered-preview readback runs about 8 million `powf` calls on one thread without cancellation, then `linear_image` decodes the encoded samples straight back to linear (another `powf` per sample). It runs on the background preview worker behind the priority gate, so it costs CPU, not interactive latency; low value.
12. [ ] **Photo open.** Done: Quattro keeps 16-bit codes and plane row sums run in parallel (see Done). Quattro plane prefix sums run serially per plane. Embedded-preview preparation is serial.
13. [ ] **Export.** Host RGB16 repacking, DNG profile fit, and the JPEG XL encoder's own thread pool outside the priority tiers.

Already wide, where only Speed approximations would help: Merrill noise bilateral, column bilateral, Quattro RGB prefilters and reconstruction.
