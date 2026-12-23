---
summary: "Speed up edits and renders by widening narrow GPU passes and removing repeated host preparation, one measured slice at a time."
---

# Width and host performance

**Next** — Check the [Quattro results](#quattro-working-memory-and-sparse-repair-2026-12-12) against the [allocation failures](./archived/one-memory-ledger.md#recheck-after-reducing-quattro-working-memory-2026-12-12). The lower highlight peak came after sensor upload and phase extraction.

**Review goal** — Retain only demonstrated costs with an affected workflow and a way to measure it. Defer the rest before choosing another optimisation.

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

- [ ] **Adaptive Tone scoring: Windows check.** Done on the Mac (below). Confirm rounding-level output on DX12 with matched revisions.

## Round two (2026-11-29)

- [x] **Windows timed waits.** GPU completion polls sleep instead of waiting on a channel. A paused pool worker's idle loop sleeps too, and Windows pickup of a new pool job fell from 16 ms to about 1 ms (test `paused_pool_workers_pick_up_new_jobs_within_milliseconds`). Spinning between completion polls instead of sleeping gained 0.2–3 ms per render on the RTX 3090 and was rejected.
- [x] **Half-float display textures.** A photograph shown on its own uses `Rgba16Float`, halving resident display memory (about 235 → 118 MB for a full Merrill view). Inspection layouts and comparison pairs keep `Rgba32Float`. The inspect and viewport acceptance smoke jobs (scopes, inspection, display, comparison, fast, smart, crop, rotate) passed on the M1 Pro, and the texture tests passed on DX12.
- [x] **Rejected trials.** Submitting each graph tick as one command buffer, or sharing one encoder per tick, was 2–11% slower on the M1 Pro. Reusing the small per-dispatch uniform buffers changed fresh renders and edits by −1 to +6%, within noise.
- [x] **GPU buffer recycling. Deferred here, then done in round three by recycling only inside render jobs.** The measurements below are the cross-render pool the owner deferred. About 300 node call sites allocate temporaries through `Gpu::storage`. Only image outputs go through `Scratch`, which saw no reuse. A throwaway exact-size pool, clearing each reused buffer, kept output identical (macOS, M1 Pro):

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

  Only 8-up same-camera editing gained clearly, and only at 1 GiB. Mixed cameras gained nothing, because sizes rarely repeat. The owner deferred it: the memory cache budget is usually used up quickly unless set very high, so there is rarely room for spare. If revisited, let spare use only the free part of the existing memory budget and release it first, rather than adding a setting. Use a Linux discrete GPU for timing. The reviewed design: one recycler owned by `Gpu` and shared by its executors, buffers returned when their last guard drops (after their commands are submitted), cleared by the first encoder that uses them, spare counted in the engine's memory accounting and released before anything else under memory pressure, and eviction by sizes the last job did not request rather than oldest-first. `Scratch` would be removed.

## Round three (2026-11-29)

Implemented with owner approval on 2026-11-29, as five slices: storage recycling inside render jobs, in-place repair through `Gpu::own_or_copy`, direct-mapped uploads on Apple unified memory, reply delivery in the app, and shaders compiled without wgpu's loop countdown. The owner accepts rounding-level changes. A patch must still match the same area of a whole render.

Branch against `main`, alternating builds, medians of warm runs (M1 Pro: three rounds with peak footprint; RTX 3090: three rounds):

| Case | M1 Pro | M1 Pro peak | RTX 3090 (DX12) |
|---|---|---|---|
| Merrill quarter | 104 → 79 ms | 840 → 727 MiB | 75 → 69 ms |
| Merrill native | 493 → 405 ms | 1987 → 1993 MiB | 177 → 139 ms |
| DP2 Quattro quarter | 197 → 132 ms | 967 → 821 MiB | 65 → 58 ms |
| DP2 Quattro native | 681 → 556 ms | 1424 → 1461 MiB | 187 → 154 ms |
| sd14 quarter | 65 → 53 ms | 376 → 263 MiB | 40 → 34 ms |
| sd Quattro H native Speed | 781 → 612 ms | 1998 → 2012 MiB | not run |
| Merrill noise edit | 18.1 → 17.1 ms | | 9.6 → 9.2 ms |
| Quattro Exposure edit | 15.1 → 14.8 ms | | 19.0 → 16.7 ms |
| Quattro noise edit | 59.4 → 55.9 ms | | 61 → 32 ms (noisy) |

Output is identical on Metal for Quattro and sd14 and differs by at most 6.2e-4 of peak for Merrill, all from the loop countdown. On DX12 Merrill and Quattro differ by at most 1.0e-3 of peak. Without the loop countdown change every case was byte-identical on Metal. The sd14 Exposure edit read 0.7 ms slower in some runs. Its GPU pass time is lower (2.49 → 2.27 ms), so that is run-to-run noise.

Checks: the full required test plan passed on the M1 Pro and on the RTX 3090 under DX12 (15 commands each, including 186 original-photograph and 260 synthetic GPU tests), with workspace lints and unit tests on the M1 Pro. The Windows run predates the final review fixes, which changed no shader or storage rule. An audit of every shader loop (19 `loop` or `while` statements and 698 `for` headers) found each terminates for any buffer contents under the existing host checks. Independent reviews covered the recycler and the whole branch.

The app scenarios on the final code (M1 Pro, three rounds, `main` → branch): opening one Merrill photograph 453 → 364 ms, eight Merrill 2319 → 1710 ms, eight mixed cameras 3313 → 2064 ms, an 8-photo warm edit 103 → 74 ms (mixed 121 → 88 ms), an 8-photo slider drag 233 → 173 ms and a native zoom 1284 → 1140 ms. Idle footprint stayed level (one photo 1271 → 1282 MiB, eight mixed 2778 → 2818 MiB, eight Merrill 2295 → 2401 MiB, within the spread of earlier runs).

The native acceptance inventory on the M1 Pro passed all 47 jobs on the final code, including the cache-pressure scenarios and all 1,440 slider cases. The Tiger smoke job ran separately with the pinned sd Quattro H sample. The decoded cache folder was empty after the run, which confirms the harness cleanup.

### Coverage audit of the caches

Two read-only audits listed the intended cache rules, the tests that exercise each and the gaps. They led to one fix and these tests:

- **Fixed: storage evicted while another job runs stayed resident as spare.** Trimming dropped spare before evicting, so the evicted storage became spare again and the trim reported memory within target while up to 512 MiB stayed resident. Spare is now also dropped after the eviction. `storage_evicted_while_a_job_runs_does_not_stay_as_spare` held 48 MiB before the fix.
- **Recycler rules:** trimming at and over the target, a seeded random sequence of requests, releases, jobs and trims against a model, and a checkpoint held in a larger recycled buffer counted and freed at its held size.
- **Warm against fresh:** seeded random sequences of edits, Before views, cancelled jobs and trims on a working photo large enough to recycle storage, with every completed render compared with a fresh one.
- **Copy record:** a one-off render repairs in place, and requesting the repair input as an output forces one copy that the profile names.
- **Decoded cache:** a long run of insertions of varied sizes stays within the budget, and what eviction counts matches the directory.
- **Profiling harness:** each scripted run generated its own decoded-cache namespace with its own budget and nothing removed it, which filled a test machine's disk (212 GB). Runs now delete the namespace they generated.

Opening photographs with the decoded disk cache off against warm, on the M1 Pro's internal SSD (three rounds, medians): one Merrill 362 against 342 ms, eight Merrill 1620 against 1670 ms, eight mixed cameras 2120 against 2179 ms. On fast storage the decoded cache gains nothing measurable now that decoding takes 35–52 ms. Its remaining value is on slow media, where it avoids reading the original.

Open, for the owner to decide:

- **A protected photo loses sensor data a later recipe did not need.** Committing a recipe releases versions that recipe did not plan, including sensor data only an earlier recipe used (the black table for color-field highlight recovery). Switching the setting back then needs the original again. Pixels stay correct and the cost is a decode. A test reproduces it and is not committed because it fails. Keeping such data needs a rule for when it may go.
- **Interrupted decoded-cache writes.** A write interrupted by quitting leaves a `.writing` file that eviction neither counts nor removes until the cache is cleared or the machine restarts. Counting them would let another process's write in progress be evicted. Removing those of dead processes at startup is the alternative. Not confirmed on the app's exit path.
- **Done: eviction continues past a file it cannot delete** and treats one that is already gone as removed. An insertion is refused when a planned removal fails. An unwritable cache directory is still untested.
- **Windows cache directory.** The directory key there is the process ID and time, so the audit expects each launch to delete the previous launch's decoded cache. Not verified on Windows.
- **Tests that use the real cache location.** Some unit tests open the default decoded cache, which starts with a 10 GB budget, so running them can evict a larger real cache.

Not done in this round: the Quattro reconstruction guides and the other in-place candidates listed below, skipping the clear of recycled storage for nodes that overwrite everything, direct uploads on integrated GPUs other than Apple's, and the delivery items other than channel size and the display wait.

The sections below record the measurements and prototypes that led here.

A survey of the current code on the M1 Pro showed that GPU pass time is well under half of a quarter-scale render: 40 of 103 ms for Merrill, 105 of 193 ms for DP2 Quattro and 42 of 67 ms for sd14. A trace of every storage allocation showed where much of the rest goes. One quarter-scale render requests 865 MiB (Merrill) or 1809 MiB (Quattro) of fresh buffers, and a quarter-scale Quattro noise edit requests 530 MiB. A Merrill quarter render spends 552 MiB of its total on three sensor-size Float32 buffers (the widened sensor, calibration output and a full copy made by camera repair) before it reduces anything.

Three throwaway experiments, each switched by an environment variable in one build so base and candidate share a binary (alternating runs, medians of warm renders):

| Case | Now | Loop guard off | Direct-mapped uploads | Reuse within a render | All three |
|---|---|---|---|---|---|
| Merrill quarter | 106 ms | +1.5% to −3% | −6.5% | −10 to −14% | 73 ms (−31%) |
| Merrill native | 487 ms | −4% | −2% | −10 to −12% | 389 ms (−21%) |
| DP2 Quattro quarter | 200 ms | −2% | −4% | −25 to −29% | 132 ms (−34%) |
| DP2 Quattro native | 677 ms | −5% | 0% | −12 to −15% | 523 ms (−23%) |
| sd14 quarter | 67 ms | −13% | −5% | −1% | 54 ms (−20%) |
| sd Quattro H native Speed | 780 ms | −5% | −1% | −16 to −21% | 566 ms (−27%) |
| Merrill Exposure edit | 10.4 ms | noise | noise | noise | 8.3 ms |
| Merrill noise edit | 19 ms | −6% | noise | −10% | 17.3 ms |
| Quattro Exposure edit | 16 ms | −5% | −2% | −9% | 13.5 ms |
| Quattro noise edit | 60 ms | −1% | 0% | −10% | 52 ms |

On the RTX 3090 (DX12, three rounds, noisier), the loop guard and reuse together gave Merrill quarter 63 → 51 ms, Merrill native 176 → 148 ms, Quattro quarter 63 → 42 ms, Quattro native 187 → 141 ms and sd14 quarter 40 → 34 ms. Edits did not change beyond noise. Direct-mapped uploads were not tried on DX12.

- **Loop guard.** wgpu adds a 64-bit countdown to every shader loop so a loop cannot run forever. `create_shader_module_trusted` with `force_loop_bounding: false` removes it. Output changed at rounding level on Merrill (at most 6.2e-4 of peak) on Metal, and on Merrill and Quattro (at most 1.0e-3 of peak) on DX12, because the backend compiler optimises the loops differently. The sd14 Exposure edit was about 9% slower in two of three runs and should be checked per kernel. Also disabling bounds checks gained nothing more, so those stay on. Before adopting, confirm every loop terminates. The loops whose end depends on data are in `color_field.wgsl` (`root_of`), `highlight_restoration.wgsl`, `shield_noise.wgsl`, `row_guard.wgsl`, `calibrated_defects.wgsl`, `dehaze_estimate.wgsl`, `mono.wgsl` and `noise_calibration/training.wgsl`.
- **Direct-mapped uploads.** `mapped_at_creation` on a buffer without `MAP_WRITE` makes wgpu allocate a staging buffer, zero it, take the copy and then copy again on the GPU. With the `MAPPABLE_PRIMARY_BUFFERS` feature the upload buffer is mapped directly. Output is identical. This suits unified memory. On a discrete GPU the buffer would live in host-visible memory, so measure there first or keep the staging path.
- **Reuse within a render.** A released storage buffer serves any later request it can hold, bound to the requested size, cleared before use, and everything is dropped when the job ends. Nothing is kept between renders, which is what separated this from the deferred pool. Output is identical. Exact-size matching reused too little. Holding spare only up to the job's own high-water mark kept peak footprint flat for Merrill (1987 → 1993 MiB native, 840 → 851 MiB quarter) and quarter Quattro (970 → 983 MiB), but native Quattro still peaked higher (1435 → 1928 MiB, sd Quattro H 2010 → 2697 MiB), probably because the spare defeats the deliberate handoff before residual RGB. That case needs a tighter rule before this can ship. Without clearing, Quattro output changed by up to 71% of peak, so the nodes that rely on zeroed buffers (atomic histograms and the comments in `range_reconstruction.wgsl`, `noise_base.wgsl`, `neighborhood_decorrelate*.wgsl` and `resample.wgsl`) would have to clear for themselves before clearing can be dropped. Dropping it was worth a further 3–8% on native renders.

### Follow-up measurements

**Spare and peak memory on native Quattro.** A footprint timeline per allocation showed why reuse raised the peak. Without reuse, many buffers at the logical peak are created but not yet physically backed, while spare buffers always are. Any-fit matching also put small requests in large buffers (61 MiB requests in 268 MiB buffers), which inflated what counted as live. The peak therefore follows the amount of spare, and a cap sets the trade:

| Rule (M1 Pro) | DP2 Quattro native | sd Quattro H native | DP2 Quattro quarter | Merrill quarter | Merrill native |
|---|---|---|---|---|---|
| Spare capped at 256 MiB | −6%, +43 MiB | −7%, +26 MiB | −25%, −101 MiB | −16%, −12 MiB | −1%, +1 MiB |
| Spare capped at 512 MiB | −16%, +160 MiB | −11%, +221 MiB | −26%, +14 MiB | −14%, +12 MiB | −11%, +7 MiB |
| Up to the job's high-water mark | −15%, +490 MiB | −21%, +690 MiB | −25%, +13 MiB | −10%, +11 MiB | −12%, +6 MiB |

The owner accepted about +160 MiB for −16% on 2026-11-29: latency matters more, and most editing is one photograph.

**Idle memory in the app.** Two prototype faults raised idle footprint, and both are resolved in the experiment. Spare must belong to render jobs: the first version kept buffers freed after a render (0.2–2 GiB), and scoping it to ticks disabled most reuse, because a tick's storage is released after its wait. Spare is now kept while any render job is alive and dropped with the last one. Any-fit matching also left cached images in oversized buffers (a 61 MiB image in a 268 MiB buffer), which raised idle footprint by 110–140 MiB with mixed cameras and after a native zoom. The rule that fixed both:

- a reused buffer is at most 1.5 times the request
- spare is at most 512 MiB and never lifts live plus spare above the job's high-water mark
- the oldest spare is evicted first, so stale sizes do not block fresh ones

With that rule (M1 Pro, two rounds): DP2 Quattro native −10.5% and +65 MiB peak, sd Quattro H native −13% and +72 MiB, DP2 Quattro quarter −25% and −77 MiB, Merrill native −9% and +4 MiB, Merrill quarter −4% and +2 MiB. Idle footprint in the app matched the current build in every scenario below.

**Node changes that lower the Quattro native peak (read-only analysis, exact, not yet built).** At the logical peak (1113 MiB on a DP2, 1507 MiB on an sd Quattro H) blue-guided reconstruction holds two full-size guides of 247 MiB each. Its restore pass reads both only at its own pixel, so it can compute them itself: about −331 MiB at the peak and −247 MiB of requests. Wavelet contrast can write its final pass into its input (−247 MiB of requests). "Extracted blue codes" (82 MiB) stays alive for the whole render although its only reader runs first, and the holder is not yet found. Six repair nodes copy their input and then patch it, and could patch in place (−511 MiB of requests and six full-image copies). Proportional sharpening, the pointwise calibration nodes, raw-colour blend and chroma sector are further in-place candidates.

**Merrill camera repair in place (exact).** Repairing in the calibration output when it has no other reader: Merrill quarter 106 → 93 ms and peak 839 → 726 MiB. Native renders did not change.

**The app (scenario runner, M1 Pro, two rounds, medians, decode cache emptied before each run).** "Reuse" is the rule above. "Engine" adds the loop guard off, direct-mapped uploads and in-place repair. "All" also sizes both reply channels at 16 and drops the wait after the display texture.

| Scenario | Now | Reuse | Engine | All |
|---|---|---|---|---|
| Open 1 Merrill | 442 ms | 429 ms | 367 ms | 354 ms |
| Open 8 Merrill | 2138 ms | 2145 ms | 1678 ms | 1736 ms |
| Open 8 mixed cameras | 3182 ms | 3117 ms | 2769 ms | 2591 ms |
| Warm edit, 1 Merrill | 38 ms | 38 ms | 40 ms | 35 ms |
| Warm edit, 8 Merrill | 104 ms | 104 ms | 104 ms | 77 ms |
| Warm edit, 8 mixed | 119 ms | 117 ms | 117 ms | 89 ms |
| Slider drag, 8 Merrill | 238 ms | 213 ms | 234 ms | 153 ms |
| Native zoom, 2 Merrill | 1313 ms | 1305 ms | 1142 ms | 1117 ms |
| Idle footprint, 1 Merrill | 1271 MiB | 1268 MiB | 1272 MiB | 1260 MiB |
| Idle footprint, 8 Merrill | 2416 MiB | 2378 MiB | 2438 MiB | 2358 MiB |
| Idle footprint, 8 mixed | 2817 MiB | 2788 MiB | 2830 MiB | 2800 MiB |
| Idle footprint after native zoom | 1872 MiB | 1878 MiB | 1830 MiB | 1842 MiB |

Reuse alone changes little in these scenarios. Opening Merrill photographs gains from in-place repair, direct uploads and the loop guard. Reuse shows in the profiler's fresh renders, mostly on Quattro, which these scenarios hardly cover. Slider drag varied between rounds as before, so its 153 ms needs more rounds.

The scenario runs also filled the test Mac's disk twice: the decoded-source cache in the temporary folder grew by about 1 GB per run to 212 GB and was never evicted. That is worth its own look.

**Shader candidates.** With default settings none of the kernels named below costs more than about 3 ms of a native render (colour matrix 2.4 ms, sharpen 2.7 ms, tone 2.6 ms), and the pattern mask and box contrast do not run. They matter only when those tools are enabled, so they rank below the items above.

Other candidates from the code audits, not yet measured:

1. **Merrill sensor stage in fewer buffers (exact).** Camera repair copies its 193 MB input before applying sparse fixes. It can repair in place when it is the last reader, as packed Lab does. Calibration could also read the 16-bit codes directly, which removes the widened sensor. Together these cut a fresh Merrill render's sensor-size Float32 buffers from three to one.
2. **Quattro per-photo preparation on every edit.** A CPU sample of Exposure edits shows 6.5 of 15 ms rebuilding preparation that does not depend on Exposure (`luma_cluster`, `hlp_calibration`, `hlp::prepare_for`, cluster preparation and recipe hashing). This is the item deferred to the [coherence cleanup](./coherence-cleanup.md), and it is now the largest part of a Quattro Exposure edit. sd14 spends 2.7 of 10 ms the same way.
3. **Delivery in the app.** In 8-up, replies pass through two channels of two slots each, so the worker may block until the next UI frame. Each delivered image creates two browser preview textures on the UI thread while editing. Each delivered image waits for the whole GPU queue twice (the graph settle and the display texture). The selected photo of a multi-edit finishes only with the whole group. Scopes are computed while their section is collapsed. Discrete view jumps wait the 120 ms drag settle.
4. **Memory in the app.** History photos keep full frames (about 73 MB each at quarter Merrill) that trimming cannot release. The browser keeps up to eight 2048-pixel previews (about 180 MB) for photos that already have a frame. The decode-cache writer holds a decoded source and its file bytes outside the inventory.
5. **Startup.** Folder discovery and the first decode wait for all pipelines to build. Metal pipeline builds are serialised by a device lock in wgpu 25, removed in wgpu 28.
6. **Shader work (exact).** Separable extrema for the pattern selection mask (81 reads per pixel today). Merrill stitch, colour matrix and DQ in one pass. The noise edge map in one tiled kernel. Column conditioning reading its source through the tile mapping. Box contrast with a precomputed luma plane and sliding integer sums.
7. **Speed-only.** A real downsampled pyramid for the coarse local-contrast levels, and a two-pass (pseudo-separable) form for the wide bilaterals.

Methods judged not to fit: bilateral grid and constant-time bilateral filters need one range kernel for the whole image, and these scale it per pixel by the noise model. The guided filter and permutohedral lattice would change the algorithm. Bilinear tap merging is not rounding-level.

### Host work before the first GPU call (2026-11-30)

**How busy the GPU is.** Summed pass timestamps over wall time for a fresh render: the RTX 3090 is busy 20% of a Merrill quarter render, 42% of Merrill native, 14% of Quattro quarter, 31% of Quattro native and 41% of sd14. The M1 Pro is busy 37%, 79%, 60%, 75% and 63% of the same renders. The rest is host time.

**Where the host time goes (temporary counters, not kept).**

| Fresh render | 3090 Merrill quarter | 3090 Merrill native | 3090 Quattro native | M1 Pro Merrill native |
|---|---|---|---|---|
| Wall | 49 ms | 127 ms | 156 ms | 394 ms |
| Creating buffers | 9 ms | 58 ms | 73 ms | 0.7 ms |
| Submitting | 7 ms | 12 ms | 15 ms | 2 ms |
| Small uploads and parameters | 6 ms | 10 ms | 10 ms | 14 ms |
| Waiting for the GPU | 10 ms | 12 ms | 31 ms | 354 ms |
| Before the first GPU call | 16 ms | 17 ms | 18 ms | 18 ms |

On DX12 creating a buffer costs about 23–29 ms per GiB on the host thread, and a submission about 36 µs against about 10 µs on Metal. Those two are the next candidates for the 3090: create fewer fresh buffers, and make fewer submissions (fold the recycle clear into the dispatch that uses the buffer, and retest batching on DX12).

**What was done, with owner approval on 2026-11-30.** A CPU sample split the time before the first GPU call into the sensor upload (5–9 ms on the M1 Pro, all of it wgpu zero-filling the mapped buffer), Merrill repair ordering (about 5 ms in the default hasher) and Quattro preparation (about 7 ms, the same tables every Quattro edit rebuilt).

- Quattro HLP calibration and both cluster lists are built once per photo through the engine's preparation cache, which now holds any prepared type. The cluster tables are shared tables, so their keys are fingerprinted once.
- Merrill repair ordering hashes pixel indexes with one multiplication.
- Luma cluster preparation marks excluded centers in a grid.

Against the previous `main`, alternating builds, medians of warm runs (M1 Pro four rounds, RTX 3090 nine rounds with the fastest run in brackets because its medians are bimodal). Output is identical in every case.

| Case | M1 Pro | RTX 3090 (DX12) |
|---|---|---|
| Merrill quarter, fresh | 80.6 → 72.5 ms | 65.8 → 50.6 ms (48 → 45) |
| Merrill native, fresh | 398.8 → 393.7 ms | 133.0 → 129.4 ms (126 → 123) |
| DP3 Merrill medium quarter, fresh | 49.8 → 43.9 ms | 25.7 → 22.7 ms (25 → 21) |
| DP2 Quattro quarter, fresh | 130.6 → 125.3 ms | 58.4 → 53.6 ms (57 → 52) |
| sd Quattro H quarter, fresh | 136.9 → 137.8 ms | not run |
| DP2 Quattro Exposure edit | 14.9 → 8.5 ms | 16.8 → 10.3 ms |
| DP2 Quattro noise edit | 55.9 → 50.0 ms | 27.3 → 21.1 ms |
| sd Quattro H Exposure edit | 10.5 → 10.0 ms | not run |
| Merrill Exposure edit | 9.2 → 8.8 ms | 3.3 → 3.3 ms |

Tried and not kept:

- **Staged sensor upload without the zero-fill** (`write_buffer_with`): 8–13 ms slower on the M1 Pro, no change on the 3090.
- **Sensor copy on the decoding pool:** −2 ms on the M1 Pro, nothing on the 3090, and a foreground render would wait for workers busy with background decoding.
- **A level table over every pixel for Merrill repair ordering:** as fast as the cheap hash on the M1 Pro, 3 ms slower on the 3090.
- **Parallel lanes for these loops:** repair ordering and cluster levels depend on earlier records in order, so they stay serial.

Still open: starting the sensor upload while the recipe is built would hide the remaining 2–3 ms of build behind the upload, but needs the upload to start before the plan knows it is needed. The upload's zero-fill would go only if upload buffers were reused between photos.

**Allocator blocks on DX12 (adopted with owner approval on 2026-11-30).** A native Merrill render requests 5.2 GB of storage and recycles 2.4 GB, so about 2.85 GB is created fresh, close to the render's own peak. What could be tuned is how wgpu's allocator places it. The allocator's report gave memory held against memory in use, at idle between edits and at peak. "Default" is 256 MiB blocks for image buffers and 64 MiB for host-visible memory. "128 host" raises only the second.

| RTX 3090, fresh render | Default | 128 host | 256 host | 128 image blocks |
|---|---|---|---|---|
| Merrill quarter | 49–55 ms | 41–42 ms | 40–50 ms | 62 ms |
| DP3 Merrill medium quarter | 33 ms | 24.5 ms | 28 ms | not run |
| Merrill native | 125 ms | 117 ms | 117 ms | 140 ms |
| sd Quattro H quarter | 64 ms | 59 ms | 59 ms | not run |
| DP2 Quattro quarter | 52 ms | 52 ms | 52 ms | 58 ms |
| Idle held, Merrill quarter session (97 MiB in use) | 576 MiB | 640 MiB | 768 MiB | 320 MiB |
| Idle held, sd14 quarter session (24 MiB in use) | 320 MiB | 384 MiB | 512 MiB | 192 MiB |
| Peak held, Merrill native | 2112 MiB | 2176 MiB | 2560 MiB | 1759 MiB |

The Radeon integrated GPU gained 2–5% on the same Merrill and sd Quattro H renders and the Intel UHD 630 nothing, with the same memory figures. Edits did not change anywhere.

On Vulkan (Linux, NVIDIA open driver and Mesa) the hint sets the allocator's chunk sizes and also its first pool for small buffers, so it cannot raise one without the other. wgpu reports no allocator memory there, so memory is GPU use sampled from outside the process: whole-GPU use above idle on the RTX 3050, and the process's DRM resident bytes on the Intel UHD 630. Fresh quarter renders, two rounds:

| Vulkan | Default | 128 MiB | 256 MiB |
|---|---|---|---|
| RTX 3050, Merrill | 80 ms, 445 MiB peak | 78 ms, 525 MiB | 76.5 ms, 654 MiB |
| RTX 3050, DP2 Quattro | 106 ms, 628 MiB | 104 ms, 620–702 MiB | 103 ms, 748 MiB |
| RTX 3050, sd Quattro H | 120 ms, 506 MiB | 115 ms, 610 MiB | 111 ms, 742 MiB |
| RTX 3050, sd14 | 56 ms, 158 MiB | 55 ms, 269 MiB | 55 ms, 397 MiB |
| Intel UHD 630, Merrill | 508–521 ms, 604 MiB | not run | 485–498 ms, 941 MiB |
| Intel UHD 630, sd Quattro H | 899–907 ms, 637 MiB | not run | 855 ms, 1014 MiB |
| Intel UHD 630, sd14 | 209 ms, 311 MiB | not run | 206 ms, 679 MiB |

Native renders did not change, and editing sessions held 60–340 MiB more with 256 MiB blocks. Buffer creation on the RTX 3050 costs about 17 ms per GiB, close to DX12, but the default allocator already gives large buffers their own memory, so the hint mostly changes the small-buffer pool. Vulkan keeps wgpu's defaults. The allocator holds several times what is in use at idle with any setting, because a block stays while anything in it is alive. Smaller image blocks would return about 300 MiB of that for 9–22 ms per fresh render.

**Other measurements from this round, not yet acted on.** Direct-mapped uploads on DX12 integrated GPUs (trial build): Radeon −2 to −5% on fresh renders, Intel UHD 630 −1.4 to −6.6% at quarter scale, native unchanged, output identical. The decoded-source cache on Windows makes a new folder per launch and deletes the previous one, and a second running instance deletes the first one's live folder.

## Quattro working memory and sparse repair (2026-12-12)

Tested against `fdb323a6`. Figures below are medians from six alternating fresh processes per build with `profile_pipeline --render-only --profile gpu --warm 0 --wb Sunlight --mode Standard`. Memory is the renderer's peak attributed to the node. The application can peak at another stage.

- [x] **Finish highlights as they are interpolated.** This removes a temporary RGB image. On the M1 Pro the DP2 Quattro node fell from 356 to 232 MiB and the two passes together fell from 2.58 to 0.93 ms. On the sd Quattro H the changes were 498 to 327 MiB and 2.97 to 1.20 ms. On the RTX 3050 the times fell from 2.45 to 0.99 ms and 3.37 to 1.38 ms. Whole-graph GPU peaks on Metal stayed at 1017 and 1459 MiB. On Vulkan they fell from 1390 to 1370 MiB and 1714 to 1629 MiB.
- [x] **Smooth blue in place.** Each invocation owns its four samples and reads neighboring medians from separate storage. DP2 Quattro sparse repair fell from 398 to 315 MiB on Metal. The timing difference was inconclusive.
- [x] **Dispatch the sparse grid directly.** Five phases use one lane per 16 × 4 cell and density uses one per bucket per row. Together they launch 765,440 lanes on the DP2 Quattro, down from 32.5 million. The first implementation took 26.9 ms for the node on Metal against 32.0 ms before this step. The simplified version retained the improvement in a separate run (33.9 against 40.7 ms).

On the RTX 3050 one six-run comparison suggested a sparse repair slowdown (13.4 to 15.2 ms). Repeating with 18 alternating launches per build gave 14.1 ms on main, 13.4 ms with the first in-place blue implementation and 11.6 ms with all changes. The last build ranged from 11.59 to 11.72 ms. Total GPU time fell from 199 to 196 ms.

Across seven Quattro originals, full colour, full monochrome, Fast and Draft matched main on Metal and Vulkan after the highlight change. The five DP originals also matched on Vulkan after both sparse changes, including the native repaired blue plane.

On the M1 Pro, `coordinate.py compare --memory` against main put application latency and peak memory within noise after highlights, after sparse repair and in the combined build. The final comparison used six trials with separate memory runs. Peak footprint changed by +10 MiB on initial selection (8 photos), −5 MiB on cache workflow (2), +7 MiB on warm edit (8) and −24 MiB on memory pressure (8). See the separate [monochrome zoom measurements](./monochrome-patch-latency.md#native-application-check) and [GPU pressure diagnosis](./archived/one-memory-ledger.md#recheck-after-reducing-quattro-working-memory-2026-12-12).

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
12. [ ] **Photo open.** Done: Quattro keeps 16-bit codes and plane row sums run in parallel (see Done). Quattro plane prefix sums run serially per plane. The [embedded display preview](./archived/one-original-reader.md#removing-the-embedded-display-preview) was removed.
13. [ ] **Export.** Host RGB16 repacking, DNG profile fit, and the JPEG XL encoder's own thread pool outside the priority tiers.

Already wide, where only Speed approximations would help: Merrill noise bilateral, column bilateral, Quattro RGB prefilters and reconstruction.
