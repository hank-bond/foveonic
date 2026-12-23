---
summary: "Earlier memory and scheduling trials preserve observations, failures and comparison workloads for the render memory redesign."
status: archived
---

# Rendering within a memory budget

**Handoff, 2026-12-21.** Continue in the [new memory plan](../render-memory.md). This file preserves the earlier trials as evidence. Their proposed next steps and implementation constraints belong to those trials.

## How much precision is worth keeping?

**Owner direction, 2026-12-21.** Aim for a contract as simple as node ports. Let planning and execution derive their answers from the same declaration. Reconsider the node's implementation and the contract together. Use forecast error to diagnose a poor decision. Better prediction alone does not justify more machinery.

**Open questions.** Do finished images and intermediate checkpoints need separate owners, stores or retention rules? Trace who still needs the pixels and what it costs to recreate them. The [current policy](../../docs/specs/render-scheduling.md#cached-images) evicts cached images first. Keep [the public image cache question](../refactor.md#v1-and-v2-use-a-magnified-view-as-the-test) open.

**Scope.** Compare the first render, repeats and photos running together. Match warm-up history across designs. Keep the [whole-job admission rule](../../docs/specs/render-scheduling.md#admission-and-width) and [live usage measurements](../../crates/foveonic/src/gpu/attribution.rs).

**Proposed stopping rule.** Preserve [correctness and scheduling guarantees](../../docs/specs/render-scheduling.md#memory-decisions). Aim to finish the same workloads as the current build [at matched budgets](#what-a-maintained-comparison-should-catch) with no [repeatable regression](../../docs/profiling.md#compare-two-builds) in latency or peak memory. Include drag feedback, [editing a photo after switching back](#when-only-the-application-target-changes) and time to the last edited photo in a group.

If several designs meet that target, choose the simplest. Keep extra precision only when a decision it changes produces a measurable benefit over the simpler design or lets a constrained workflow complete. For example, [admitting a second photo](#does-the-estimate-change-a-decision) increased peak GPU usage. That trial did not measure latency.

### Can we drop memory learning?

**Trial, 2026-12-21.** Keep [GPU time learning](../../docs/specs/render-scheduling.md#execution), scheduling, checkpoint policy and recovery unchanged. Plan the remaining graph from required outputs, aliases, last reads and the temporary requests on the selected path. Keep the existing headroom and delivery estimate. Count actual capacity while held, through retirement. The recycler chooses storage at allocation. No future match is guaranteed.

**What changed a decision?** Switch from a native DP2 Quattro to a DP1 Quattro and back at a 2 GiB app target on Linux. Start each policy with the same expanded declarations. Only the use of history on later runs differs.

| Memory history | Second graph plus delivery | Dispatches on return, RTX 3050 / 3090 |
| --- | ---: | ---: |
| None | 1,414 + 299 MiB | 65 / 60 |
| Scratch only | 1,414 + 299 MiB | 65 / 60 |
| Outputs only | 1,527 + 299 MiB | 135 / 135 |
| Both | 1,527 + 299 MiB | 135 / 135 |

On the first photo five outputs each requested 61.86 MiB and got 82.48 MiB. Following the [charge](../../crates/foveonic/src/gpu/attribution.rs) across reuse found just two allocations. BlueRefresh used one. SparseRepair, ChromaRepair twice and HighlightRestoration used the other. The forecast for the second photo added 20.62 MiB five times while crediting releases at the requested size. With 10% headroom this explains all 113.41 MiB at the WaveletContrast peak. Live accounting counted each allocation once.

Without history the first working photo survived. Its median return fell from 324 to 237 ms on the 3050 and 92 to 58 ms on the 3090 over four alternating runs per policy. The scheduler harness used decoded sources and dropped delivered results. At the automatic target both returned in one dispatch. Keeping the old cold estimates forever also cost a rebuild at 2.25 and 2.5 GiB.

**Open trade-off.** Separate counter runs measured a repeatable increase in peak engine-tracked GPU capacity during the second render. Held and in-flight storage rose from 1,597 to 1,767 MiB on the 3050 and from 1,597 to 1,721 MiB on the 3090. Both policies did the same 143 dispatches, requested the same amount of storage and reused the same number of bytes for that render. Keeping more cached work within target sped up the return. The proposed peak criterion above still flags this cost.

**How much to declare?** One Metal build removed the learner and expanded temporary sizes. All 366 image hashes and node sequences matched across 328 requests on 17 originals. Replay each graph from the start of every executed node. Measure the largest net increase in requested bytes through the last node using [allocation and release IDs](../../docs/profiling.md#trace-gpu-buffer-lifetimes). These 3,898 points include hypothetical decisions and exclude spare capacity, staging, deferred retirement and delivery.

| Forecast | Largest shortfall | Over by more than 100 MiB |
| --- | ---: | ---: |
| Current learning | 10.52 MiB | 1,071 |
| Current starting estimates every time | 35.86 MiB | 1,561 |
| Existing contracts and sensor upload, other scratch zero | 423.31 MiB | 339 |
| Expanded temporary declarations | 1.70 MiB | 895 |

All 328 initial forecasts with expanded declarations covered observed demand. Only one later forecast fell short. Thirty kinds still lacked a scratch price in this trial. The largest omitted request total for any of their 945 runs was 187,780 bytes. Even among priced nodes, temporary requests exceeded their sum in 238 runs by up to 1,456 bytes, including uniforms. A fixed allowance of 1 or 4 MiB for unpriced kinds changed no return work on either Linux GPU. Neither amount is a proven bound. Adding only four costly nodes to existing contracts and the sensor upload, with an output-sized allowance for the rest, missed a Texture inspection by 146 MiB at graph start.

**One release credit was premature.** With no pixels to repair, [ColorField](../../crates/foveonic/src/nodes/sensor/color_field.rs) returned a cached input unchanged. The plan expected a new output that Despeckle would release. At quarter scale on a DP3 Merrill the 3.26 MiB stayed held. NoiseBase brought remaining demand to 18.87 MiB against 17.17 planned. Omitting that credit gave 20.76 MiB. In two-photo runs both policies used this credit at half and quarter scale. At native scale the output itself was retained and the credit was zero. Both photos finished. Track the alias at its source if it affects a decision.

**What finished?**

- On M1 Pro, RTX 3050 and RTX 3090, 392 deliveries per host matched by photo, view and pixel hash across current learning, cold estimates and expanded declarations. This included preparing reduced photos on demand, starting with them ready and opening native photos individually.
- On the 6 GiB 3050, eight native photos completed open, zoom, pan, full view and two edits at automatic and 4 GiB app targets. At automatic, the current and declared runs recovered from five and four shortages respectively. At 4 GiB neither had one. A separate stress case starting eight native sessions together at quarter scale exposed a stall staging packed sensor data. Polling without waiting before staging reduced its median from 6.85 s to 0.89 s. [Ordinary reduced previews](../../crates/foveonic-gui/src/rendering/request.rs) use reduced working photos. Keep the upload investigation separate.
- On Metal with simulated device limits and a 4 GiB app target, both policies finished all 180 deliveries at 2 and 3 GiB. The same 13 of 128 failed at 1 and 1.5 GiB. Each sequence stopped on its first failed action. Physical 4 GiB hardware remains untested.
- The Mac app comparison with the current branch found no latency or peak memory regression in slider drag, eight-photo warm edit, cache and pressure workflows for either the old starting estimates alone or expanded declarations before the Texture changes. The latter also stayed within noise against main.

**For review.** Favor declared requests and actual charges. Removing the learner alone saved 213 lines including tests. The prototype with expanded declarations ended 1,021 lines above the starting point. Size and allocate temporary planes from the same typed description, as tried in [Local Contrast](../../crates/foveonic/src/nodes/finish/photographic/local_contrast.rs), [Directional Banding](../../crates/foveonic/src/nodes/color/directional_banding.rs) and [Texture](../../crates/foveonic/src/nodes/color/texture.rs). Keep execution and drops local. Discard the parallel sizing tables and duplicated calculations. Resolve unpriced work and agree on changes to [node memory](../../docs/specs/render-nodes.md#memory) and [admission](../../docs/specs/render-scheduling.md#admission-and-width) before implementation. The [repeat test](../../crates/foveonic/src/render/driver_test.rs) requires the next plan to cover prior capacity. Tone and Color failed it on oversized spares even when they requested exactly what they declared. Test actual charges and additional demand separately.

### What if every temporary lived to the end of its node?

Replayed [buffer lifetimes](../../docs/profiling.md#trace-gpu-buffer-lifetimes) on M1 Pro Metal across 271 requests from 14 originals, including 120 edits. The [graph binding](#graph-input-binding) test harness recorded each successful edit for reuse. All 307 image hashes matched the earlier runs. Count requested bytes once per live allocation ID, including retained inputs. Replay the same allocations moving only the releases of buffers created and dropped within one node to that node's end. This includes uniforms. It measures logical overlap, excluding driver residency and work still in flight.

The peak stayed unchanged in 182 requests and rose by over 1 MiB in 55. The mean increase per request was 3.14%, the median zero, the 95th percentile 24.3% and the largest 46.9% (638 to 937 MiB). Of 1,911 node runs with temporaries, 83 overstated their temporary peak by over 1 MiB. One NoiseBase run requested 764 MiB of temporaries and held at most 529 MiB of them at once. Its 235 MiB output arrived after several temporaries had gone.

Preserving the observed release times for TwoScaleNoise, LogReconstruct and NoiseBase alone lowered the mean request increase to 0.46% and the 95th percentile to 2.0%. This hindsight comparison locates the cost of summing requests. It does not establish a scheduling or latency benefit from declaring lifetimes.

### Can a scratch declaration cover the first run?

Try summing the temporary sizes on the selected path for the first plan. Use the same declarations to allocate each buffer when needed. Keep ordinary drops and let the [existing learner](../../crates/foveonic/src/gpu/attribution.rs) take over on subsequent plans.

Matched the same traces to [per-node memory reports](../../docs/profiling.md#gpu-memory-by-owner). The engine learned from 219 runs planned before their kind had a measurement. The current scratch estimate came within 1 MiB of the measured peak above returned storage in 30 runs. Summing the temporary requests in hindsight put 195 within 1 MiB, including 60 of the 84 that used over 1 MiB. The sum ran high in 13 and low in 11 by more than 1 MiB. Using actual buffer capacities removed nine of those underestimates. This assumes we can identify the requests before execution. It tests scratch alone, with no change to admission.

Replaying the [graph estimate](../../crates/foveonic/src/render/allocation.rs) for the 32 plans containing those runs changed only the cold scratch figures. Compared with putting their measured scratch into that same calculation, the mean absolute difference fell from 99.4 to 4.2 MiB. This isolates how the starting estimate affects the plan. It does not measure device usage.

Measurements affect new plans. Existing reservations keep their estimates. For all 13 high sums, the next run eligible for learning used the measured scratch per input pixel. Nine estimates landed within 1 MiB. Multiscale requested 161.36 MiB, measured 75.72 MiB and repeated at 75.72 MiB. For NoiseBase the input grew 15 times while temporary requests grew from 44 to 48 MiB. The next estimate was 465 MiB for 33 MiB measured.

Compared three ways to estimate the 1,807 subsequent runs, using the same temporary requests in hindsight. The current learner keeps the largest measured scratch per input pixel for the kind. The last alternative keeps the largest ratio of measured scratch to total temporary bytes requested, using the sum until it has a nonzero denominator.

| Subsequent estimate | Mean absolute scratch error | Low by over 1 MiB | High by over 1 MiB |
| --- | ---: | ---: | ---: |
| Current learner | 9.24 MiB | 34 | 453 |
| Sum alone | 4.25 MiB | 46 | 102 |
| Sum scaled by the observed ratio | 5.28 MiB | 22 | 217 |

Use the sum alone as the simplest comparison when testing admission. Check whether learning changes a decision enough to justify keeping it for scratch.

### Did the sum miss an allocation?

In all 57 runs where the sum fell short of [measured scratch](../../crates/foveonic/src/gpu/attribution.rs) by over 1 MiB, the difference came from storage already allocated. Matched each larger allocation to the preceding `REUSE` event and each input written in place to its allocation ID through the last write and release.

- In 49 runs (40 warm), the [recycler](../../crates/foveonic/src/gpu/storage.rs) supplied more capacity than requested. PurpleFringe asked for two 61.86 MiB planes and got two 82.48 MiB spares.
- In eight runs (six warm), [blue repair](../../crates/foveonic/src/nodes/sensor/ordered_blue_repair.rs) took over an input and released it without returning it. Six used the 5.15 MiB defect map. Two used the 82.48 MiB blue plane. The learner counts both as scratch when it subtracts returned storage from peak ownership.

Count the full capacity while held. A change of owner alone costs no new allocation. General copied the map in eight other runs. Both paths measured about 5.2 MiB of scratch. Only the copy needed another map. The replay assumes we know which requests actually happened, including any copies and outputs discarded after dispatch. It does not prove the next run can reuse the same buffers.

The largest misses with learning have different causes. For [BlueGuidedReconstruct](../../crates/foveonic/src/nodes/color/blue_guided_reconstruct.rs), the current learner carried the reduced path's rate into full reconstruction (21 MiB predicted, 330 measured, 413 summed). For [Banding](../../crates/foveonic/src/nodes/sensor/banding.rs), two native runs requested identical buffers and got identical capacities. Both dropped the large workspace before taking the output. Measured scratch was 21 MiB in one and 205 MiB in the other. [In-flight storage](../../docs/profiling.md#gpu-memory-by-owner) can still count after the last host guard drops. Scaling the sum by the learned ratio predicted 77 MiB for the latter run.

**Separate work to investigate if it costs time.** In two Quattro inspections of `luma-repair.blue`, the cache held the directional blue result but lacked its defect map. Directional ran 23 and 26 repair dispatches just to return the map. The [shader](../../crates/foveonic/src/nodes/sensor/ordered_blue_repair.wgsl) always marks each selected center repaired. Check whether the prepared marks and jobs can supply that final map directly. Repairs still need the changing map while computing blue pixels.

### What set the Quattro estimate?

In the native DP2 edit above, [ToneMask](../../crates/foveonic/src/nodes/finish/tone_equalizer.rs) set the estimated graph peak. Its 18.70 MiB output matched the declaration. The node requested 229.13 MiB of scratch and the owner peak above outputs was 236.79 MiB. One 74.82 MiB request took an 82.48 MiB spare. The 308.65 MiB forecast came from an earlier SD14 preview where all three 1.11 MiB planes took 1.50 MiB spares. Replacing only ToneMask's forecast with its measured scratch in the planner reduced the estimated graph peak from 1,643 to 1,564 MiB including headroom.

[Tone](../../crates/foveonic/src/nodes/finish/tone.rs) has a different issue. A one-eighth preview and a full render of another DP3 Merrill photo each requested a 256 KiB curve and a 32-byte uniform. Scaling the preview cost by input pixels predicted 32.25 MiB of scratch for the full render. The measured peak above output was 256 KiB. Both nodes already describe their scratch for a first run. Compare keeping those sizes with replacing them after learning.

## Follow one render

Keep the coast open, switch to the parking sign and zoom. The app needs the sharp patch first. Once that arrives, it can ask for the rest of the sign in the background. That second request is one **job**. It can run many nodes.

1. **What does the user need?** The [app](../../crates/foveonic-gui/src/rendering/viewport_plan.rs) marks this job speculative. The [worker](../../crates/foveonic-gui/src/rendering/worker/mod.rs) reports what the app still holds, including displayed frames. A retained frame can show the coast immediately. Editing it again also needs processing data.
2. **How much more will the job need?** The [graph](../../crates/foveonic/src/render/execute.rs) knows the selected outputs, their sizes and their last readers. It uses these facts and observed node costs to estimate peak additional storage. The [driver](../../crates/foveonic/src/render/driver.rs) asks about the remaining nodes and includes an allowance for delivery.
3. **Can it run now?** The [scheduler](../../crates/foveonic/src/render/scheduler.rs) considers the job's purpose, what is running and the available room. For a first speculative job, the result must fit beside what the app keeps under its target. The temporary peak must fit on the device. These checks answer different questions. The same texture can appear in both counts.
4. **What can go?** The [working set](../../crates/foveonic/src/render/working_set.rs) keeps decoded photos and saved stages. Losing the former can cost a decode. Losing the latter can cost another run of the earlier nodes. The [allocator](../../crates/foveonic/src/gpu/storage.rs) can also hold an unused buffer to save a future allocation. It no longer needs the pixels in that buffer.
5. **What actually left?** A read guard keeps an allocation alive. Dropping a checkpoint releases one claim. Another reader may still need the same storage. Even after the last reader lets go, the allocator may reuse the buffer or the device may still be finishing work. [Check the available room again](#when-a-reader-survives-eviction) before counting on the release.

The [trial](#who-may-evict) asks whether the same job still has the same permissions after an allocation refusal. The [broader proposal](#where-the-policy-belongs) carries the requested product and job purpose from preparation through delivery, updating the remaining demand and current usage along the way. This is still research.

## Background

Owner direction, 2026-12-03. The original goals below predate the implementation. See [the combined work](#the-memory-chain-combined-2026-12-11) and later checks for progress. Requirements live in [render scheduling](../../docs/specs/render-scheduling.md), [browser previews](../../docs/specs/browser-previews.md) and the [disk cache](../../docs/specs/disk-cache.md). Related plans: [GPU memory limits](./gpu-memory-limits.md) and [one reader of an original](./one-original-reader.md) for the earlier disk work.

## Goal

The memory setting is one number, but today several caches divide it by fixed rules and trim by their own. A photo's stages, a browser thumbnail and a displayed image cannot be weighed against each other, so one cache can drop what is expensive to rebuild while another keeps what is cheap.

## Decisions

- **Two caches overall.** The disk cache is read-through and holds parts of originals. Memory is get-or-compute and holds derived products. Both hold immutable products keyed by what they came from.
- **Memory has several stores but one ledger, so one budget and one trim order.** Today's stores are the working set (graph stages, preparations, uploads), the browser thumbnail textures (a fixed quarter of the memory setting), up to eight larger previews, and the displayed-image cache.
- **Each store keeps its own entries on its own thread.** It reports their bytes and offers its evictable entries to the ledger, each with a recreate cost and a likelihood of use. The ledger decides, and the owning thread drops entries on its next turn. This removes the fixed splits and the per-cache trim rules.
- **The ledger counts in-flight render memory and upload staging.** Today a render's own storage and each upload's staging copy are not counted: a native edit peaked 0.5–0.7 GiB above the count at a 3 GiB target.
- **The GPU limit belongs to this ledger (owner, 2026-12-04).** GPU and CPU memory are counted separately, as [view planning](./view-planning.md) requires. On a discrete GPU the GPU limit follows the driver's live budget where one is reported (`VK_EXT_memory_budget` on Vulkan, DXGI on DX12). On unified memory one limit covers both, as now. This replaces the GPU limit step in [GPU memory limits](./gpu-memory-limits.md). A 6 GB card is expected to work: jobs that do not fit wait in line instead of running out of memory and retrying.
- **Each node's memory is learned while the app runs (owner, 2026-12-04).** Every GPU resource a render creates is attributed to the node and output that asked for it. The ledger keeps the largest seen per node, since the same node at the same size allocates the same bytes. A node may give a starting estimate for its first run, and a gap closes after a render or two. This replaces hand-written per-operation estimates. The node side is in [render nodes](../../docs/specs/render-nodes.md).
- **Memory waits belong to the ledger.** Memory released by finished nodes is counted until its GPU work retires, and work waits only when its planned allocation would not fit. This replaces ResidualRgb's wait for reconstruction to retire.
- **Three numbers per device (owner, 2026-12-04).** The technical limit, what other processes occupy, and the limit we set ourselves. Vulkan reports heap sizes and, through `VK_EXT_memory_budget`, a per-heap budget that already excludes other processes and the display. DX12 reports a budget through `QueryVideoMemoryInfo`. Metal reports `recommendedMaxWorkingSetSize` and this process's allocation. Other processes show only as system memory pressure. Our limit is the smaller of the owner's setting and the live budget less a margin for the display, GUI textures and staging. Where a driver reports no budget (wgpu disables the extension on RADV), heap size less a conservative margin is used.
- **One adapter per backend reads them (owner, 2026-12-04).** wgpu does not expose these numbers through its public API, so each backend gets its own small reader behind one interface, through wgpu's backend access. Nothing else in the application knows which backend it is on.
- **The memory setting differs by hardware.** On a discrete GPU the GPU limit follows the live budget, and the setting can lower it but never raise it, since wgpu does not spill to system memory and anything over the budget fails. The setting then governs system-memory caches. On unified memory the setting stays the one limit, under the system's working-set ceiling.
- **Defaults on a discrete GPU (owner, 2026-12-04).** The GPU limit defaults to the whole card less the margin, which is the live budget less the margin, so the cache may fill the card. The budget is read at every admission, and a smaller budget trims caches. System memory gets its own limit, 4 GB by default.
- The [eviction protection](../../docs/specs/render-scheduling.md) rule stays: only the editing photo's restart inputs are protected, and other optional stages are releasable (owner, 2026-12-03).

## Open questions

- [ ] A cost scale that compares thumbnails with GPU stages fairly.
- [ ] Memory-pressure sensitivity. Deferred by the owner on 2026-12-03, to revisit only if swapping still hurts now that uploads no longer zero mapped buffers under the device lock ([optimization log](../../docs/optimization-log.md#never-map-an-upload-buffer-while-the-display-presents)).
- [ ] Caps that remain beside the working-set target: the preparation store's eight photographs, the source preparation's 32 entries and the twelve cached uploads. The store's 64 MiB byte cap made six Quattro photographs evict each other's constant tables on every slider value (MacBook q6 drag: mean update gap 260 → 22 ms, and 72 → 18 ordered blue repair builds in a traced drag), so it was removed. The ledger should make the others unnecessary.
- [x] The unified-memory default: one combined target of 4 GiB, raised from 2 GiB (owner, 2026-12-10, [below](#the-unified-default-2026-12-10)).
- [x] The first job in a tick releases cache until its estimated peak fits the limits before it runs, and runs anyway, alone, only if releasing cannot make room, so progress is still guaranteed (2026-12-05, below). It still runs beyond the target, which describes the steady state. Since 2026-12-10 it releases spare storage too and waits for released memory before running over the limit ([GPU out of memory](#gpu-out-of-memory-2026-12-10)).
- [x] Whether learned memory is kept between launches. Not for now: learned estimates stay in memory, since they converge within a render or two (owner, 2026-12-10, [below](#owner-decisions-2026-12-09-and-2026-12-10)). Revisit if a fresh launch measurably loses time to retries or cautious estimates.
- [ ] When one job's peak cannot fit even alone. First lower the peak without changing output: release buffers at their last read and reuse them in place, or recompute cheap stages instead of keeping them. Rendering in smaller regions is the general fallback. Half-float intermediates would halve memory but change output. Goal (owner, 2026-12-04): one full native render fits in 2 GB of GPU memory, as a measurement compared before release, not a gate. Today a native sd Quattro peaks at about 2.0 GB and a DP3 at about 1.9 GB.
- [x] The `memory.target_bytes` trace counter reported each trim's limit, not the target. It now reports the target, split by side beside a discrete GPU (2026-12-05).

## Steps

- Baseline before per-node learning. We compared admission estimates with attributed peaks in bytes per megapixel for each node and checked waits, releases, churn and out-of-memory retries ([memory per step](../../docs/profiling.md#memory-per-step)). The scenario ran on an M1 Pro with two Merrill photos (2026-12-09): generic estimates were 1.2 to 7 times the attributed node peaks, and Sharpen, ColorDq and Tone showed almost no allocation of their own against estimates of 44 to 176 MiB, perhaps because their outputs reuse spare storage. Both sides count a node's scratch with its outputs until it returns them. A graph added up to 0.93 of its estimate, often under a tenth, since it reuses spare storage that admission leaves out. Only a 128 MiB target made jobs wait, five times for 29 ms in all, with no cache released to admit them and no out-of-memory retry. The process peak was about 1.2 GiB, during setup. Later [Linux and Mac measurements](#learned-per-node-estimates-2026-12-10) cover a different workload.
- [ ] Check whether the original render-worker failures are covered on the 6 GB Linux card and a Mac. If needed, log the three numbers beside per-node attributed bytes during those tests. Find how much the display and other processes take, whether the budget moves during a run, which nodes set the peak, and how far over the budget runs go.
- [ ] Every GPU allocation the app makes is counted and caught through the one owner-tagged allocator, so running out of GPU memory never panics. This covers storage, outputs, uploads, uniforms, readback staging, the display path and egui-wgpu's GUI textures in the vendored copy. Upload staging moves from `queue.write_buffer` to the app's own staging buffers. Allocations inside wgpu and the driver, such as pipelines and bind groups, stay inside the margin.

## Progress

Measurement only, with no change to admission, scheduling or pixels.

- [x] Each node the executor runs gets an execution context bound to its owner, and node modules allocate only through it (`ctx.storage`, `ctx.output`, `ctx.upload`, `ctx.uniform`). They cannot reach the device or the creation functions. Inline arms that produce a fixed-size output create it from the declared size. Every other output is retagged to its declared name when it returns. A pass-through keeps its producer's owner.
- [x] Code outside nodes charges fixed owners: spare storage, cached uploads, upload staging, readback, profiling queries, the floating view textures and uniforms, picks, scopes, export, preparation and calibration.
- [x] Bytes an owner lets go stay counted to it until the submission that last used them retires, read from the submission ledger. Storage handed to spare counts to its last user until then. An upload's staging counts as held until a submission carries its copy, then in flight until that retires. A wait carries any staged copy that nothing else submitted.
- [x] Every resource the engine creates goes through the one allocator inside the out-of-memory scope, including uniforms, readback staging and timestamp queries. Full memory fails the work with `OutOfGpuMemory` instead of panicking. Timing is diagnostic, so it is skipped instead. On an M1 Pro the scope costs about 1.5 to 2 µs per uniform, against about 9 to 18 µs to create one.
- [x] One device-memory reader per backend: Metal (`recommendedMaxWorkingSetSize`, `currentAllocatedSize`), Vulkan (device-local heap sizes, and `VK_EXT_memory_budget` where wgpu enabled it) and DX12 (`QueryVideoMemoryInfo` and dedicated video memory). Each reports this process's usage. The Metal reader ran on an M1 Pro. The Vulkan reader passed its check on the Linux RTX 3050 (media-box) at bb0f9ed, without printing its values. The DX12 reader ran on the Windows RTX 3090 (gaming-box-win) at 9214b74. It read 25.5 GB dedicated memory, a 24.7 GB budget and 620 MB usage on a fresh test device. Usage did not move after two 64 MiB buffers. wgpu places DX12 buffers in heaps that gpu-allocator reserves in blocks, 256 MiB on the device here (`DX12_MEMORY_BLOCK_BYTES`), so a buffer that fits a block reserved earlier changes nothing. `QueryVideoMemoryInfo` reports what the process has reserved, which is also what wgpu checks its own budget against. The check now allocates 1.1 GiB and expects usage to grow by at least that less one block. It also prints wgpu's allocator report. The cause still has to be confirmed on gaming-box-win, which did not answer from the Mac on 2026-12-05.
- [ ] What usage means for the untracked figure. On DX12 and Vulkan, usage counts reserved allocator blocks, so untracked includes free space inside them. That is up to one 256 MiB device block plus a 128 MiB host block on DX12, and up to 64 MiB blocks on Vulkan. It also includes descriptor heaps, pipelines and driver memory. The 620 MB a fresh DX12 test device uses is not broken down. On Metal, usage is the device's current allocation with no suballocator in between.
- [x] Output: `gpu_memory.*` trace counters after each node, per-owner held, in-flight, peak and at-peak bytes in the profile's `gpu_memory`, an untracked figure (device usage less what the engine counts), and one JSON line per graph run to the file named by `FOVEONIC_GPU_MEMORY_LOG`.
- [x] Not counted: the GUI's thumbnail, browser and preview textures, its own uniforms and egui-wgpu's textures. The owner treats them as other, inside the untracked figure, with no egui hook (owner, 2026-12-04). The next slice routes our GUI code through the engine and removes `Engine::device()`.
- [ ] The display texture's charge ends with its `ImageTexture`, but views and bind groups the GUI made from it can keep the texture alive longer. This belongs with the GUI work above.
- The DX12 reader created a DXGI factory on every read during tracing. The Windows checks cover correctness and startup.
- [ ] The Vulkan reader checks the instance's API version, not the physical device's, before the memory-budget query. `VK_EXT_memory_budget` requires the properties-2 query, so this is safe in practice. On an integrated GPU the device-local heap can be system memory shared with the CPU, so its size overstates what the GPU alone may use.
- [ ] Compare latency against the base before release. Each release and report takes the ledger's lock and the books' lock. Charging takes only the books' lock.
- The current comparison covers macOS and Linux. Windows coverage is limited to correctness and smoke tests.

### Live GPU limit and two totals (2026-12-05)

Admission and trimming now use the limits. Estimates are unchanged: generic three times the output, plus the audited contracts.

- [x] `DeviceMemory::limit_bytes` is the live budget where the device reports one, otherwise the device size, less a margin of a tenth and at least 256 MiB. On Apple silicon the budget is `recommendedMaxWorkingSetSize`, which is fixed. `others_bytes` is the size less the budget, unknown on Metal. Both are traced as `gpu_memory.limit_bytes` and `gpu_memory.others_bytes`, beside the three device numbers. `DeviceMemory::pool` is `MemoryPool::Shared` unless wgpu reports a discrete GPU or the build has its own CPU ceiling (since 2026-12-10, replacing the `unified` flag).
- [x] `Gpu::memory_now` reads the device once per decision. What the device reports this process using counts as used, so other devices, the GUI's textures and driver memory are counted. Spare storage and cached uploads are left out, as the target leaves them out. Where the device reports no usage, what the engine holds and has in flight stands in. Tests report device memory through `Gpu::report_memory`.
- [x] One ledger, two totals. `MemoryResources` counts the host's exclusive pools on their side (`exclusive_cpu_bytes`, `exclusive_gpu_bytes`). `MemoryTarget::for_device` turns the memory cache preference into the target: one combined total on unified memory (2 GiB by default then, 4 GiB since 2026-12-10, under the GPU limit), and beside a discrete GPU a system-memory target (the preference, 4 GiB by default) and a GPU target (the GPU limit, lowered by a preference below it). The preference is now optional, and Automatic is the default in settings.
- [x] Trimming and release follow the side that is short: spare, cached images and optional checkpoints only for the GPU, cold preparation only for system memory. The least-recent pass runs for the GPU first, restart inputs and whole photos, then for system memory, whole photos only, since restart inputs are GPU stages. On a combined target the GPU pass meets the one total, as before. Admission checks what could be released on each side before releasing: GPU memory alone against the GPU limit.
- [x] The scheduler admits every job, the first included, only when device usage plus the remaining estimated peaks of every admitted job and the candidate fit the GPU limit. Later jobs must also fit the target. A first job short of the GPU limit releases GPU-side cache, and waits for submitted work when it is still short and released memory is in flight, but only when an upper estimate of the GPU memory that could go, with memory in flight, covers the shortfall. The wait is for all of the engine's submitted work, not only this job's. If it still does not fit, it runs alone, leaves the cache, records `memory.over_limit_alone` and relies on the retry after a shortage. Replaced on 2026-12-10: it now releases what it can whatever the reach ([GPU out of memory](#gpu-out-of-memory-2026-12-10)). Later jobs that do not fit wait and retry when memory changes.
- [x] `memory.target_bytes` now reports the combined target. A split target reports `memory.cpu_target_bytes` and `memory.gpu_target_bytes`.
- [x] Behavioural tests in `scheduler_test.rs`:
  - the limit follows a changed budget between admissions;
  - the first job releases cache to fit the GPU limit;
  - a job too large for the limit runs alone;
  - a job too large to ever fit leaves the cache in place (replaced on 2026-12-10 by a lone job over the limit releasing what it can);
  - memory the engine does not hold counts as used;
  - a shortfall releases only from its side;
  - spare storage does not count against the GPU limit.

  The scheduler tests report a unified device with a roomy limit, so they behave alike on every host.

  Tests without a GPU in `memory_test.rs` cover the preference's targets on each kind of device and the shortfall arithmetic. `device_memory_test.rs` covers the margin rule.
- Decided in this step:
  - **The preference follows this plan** (coordinator for the owner, 2026-12-05). The plan says both that the setting can lower the GPU limit and that the GPU limit defaults to the whole card, so the default has to be Automatic, not a number. Smoke scenarios and the profiling scripts still pass 2 GiB explicitly.
  - **A saved 2 GiB loads as Automatic** (coordinator for the owner, 2026-12-05). It was the default of earlier versions, so keeping it as a number would bring a GPU cap nobody chose. Any other saved number was chosen and stays. Since 2026-12-10 this applies only to files saved before the 4 GiB default ([below](#the-unified-default-2026-12-10)), and a 2 GiB chosen since stays 2 GiB.
  - **Switching Automatic off starts from what Automatic stands for on the device** (coordinator for the owner, 2026-12-05): the combined target on unified memory, 4 GiB of system memory beside a discrete GPU. The render thread reports it with its memory status. Beside a discrete GPU whose limit is above 4 GiB, that number also lowers the GPU limit to 4 GiB, since one number sets both, so the switch does change the GPU side there.
  - **Usage, not the engine's count, is what the GPU has used.** It includes free space inside allocator blocks on Vulkan and DX12 (up to one 256 MiB block on DX12), so admission is cautious there by about that much.
  - **Running jobs are not checked against the GPU limit between ticks.** Their usage grows into estimates already counted. A budget that shrinks under running jobs is met by the shortage retry.
  - **System memory has a target and no separate ceiling at admission.** Estimates cover only GPU allocations, so a job adds no system memory to check.
  - **Spare storage and cached uploads do not count against the GPU limit**, as they do not count against the target (accepted by the coordinator for the owner, 2026-12-05). The engine reuses them: the next render allocates out of them. Counting them, as first built, made admission near the limit drop spare and evict cache it did not need, then reallocate the same storage on the next frame (independent review, 2026-12-05).
  - **The first job's wait is for all of the engine's submitted work**, exports included, not only its own.
- [ ] **Known gap for per-node learning:** system memory has a target but no ceiling at admission, because estimates cover only GPU allocations. Learned per-node estimates should include system memory so admission can check it.
- [ ] ResidualRgb still waits for reconstruction to retire inside the node. Moving that wait to the ledger needs per-node admission between steps, the next step.
- The DX12 reader still created a DXGI factory on each read, now on every trim and one to three times per admission.
- [ ] A job deferred by the GPU limit retries when the engine's memory changes or a job ends, not when another program frees GPU memory.
- [ ] The GUI's memory pressure tests and the smoke pressure scenarios set one preference. Beside a discrete GPU each side gets that number, which is looser than the combined target they were written for.

## Owner decisions (2026-12-09 and 2026-12-10)

- **Learned per-node GPU estimates come first.** Bytes per megapixel of the node's input, for its outputs and scratch, the largest seen, kept in memory only. They are not saved between launches, since they converge within a render or two. This settles the open question on keeping learned memory between launches for now.
- **The seed is today's static estimates:** generic three times the output, and the audited contracts. A slow first run from overestimates is acceptable.
- **Underestimated kinds risk running out of memory on their first run** (BluePattern's seed is 0.4 of its attributed peak), so the out-of-memory fix lands before or with the estimator. On out-of-memory, release memory down to what the node needs and retry once. A failed retry reports a clear error and does not panic. A job never starts alone over the GPU limit on a guess. Done in [GPU out of memory](#gpu-out-of-memory-2026-12-10).
- **After the estimator,** profile every node kind on the Mac, media-box and gaming-box-win, and replace the seed with one table, the largest across hosts.
- **No margin over the learned maximum** unless measurement shows repeat runs exceed it. Memory is deterministic per size, so only shape rounding and unseen sizes could.
- **Reuse stays behind `ctx`.** Nodes only declare what they need.
- **Spare credit in admission and changes to the release order are dropped for now.** The stress test of 2026-12-09 measured no payoff.
- ~~**The recycler's active cap becomes a fitting function.**~~ Superseded on 2026-12-10 by [spare up to the target](#spare-up-to-the-target-2026-12-10): the fixed cap goes, and trimming to the target bounds spare.
- **GPU saturation is recorded by default in performance A/B runs,** from the ledger in wall mode if it matches timestamps.

## GPU out of memory (2026-12-10)

Owner decisions:

1. A failed allocation must not lose the render. On GPU out-of-memory inside a node, release memory down to what the node needs (cache in the trimming order, plus spare storage), then retry the node once.
2. A retry that still fails ends that job with a clear, reportable error: which node, how much was requested, used against the limit. No panic, and no crash of the app or other jobs.
3. Admission must not start a job alone over the GPU limit on a guess. When even a lone job does not fit, it releases what it can. If it still does not fit the live GPU limit, it waits for running work to finish and release memory rather than starting.

Evidence (media-box, RTX 3050 6 GB, Vulkan, eight full-resolution Merrill photos in the cache workflow, 2026-12-09 and 2026-12-10):

- Generic estimates were about 5.6 GiB a job against about 0.9 GiB the job actually added, so a full-resolution job never fit the target or the GPU limit. 73–78 jobs a run started alone over the limit.
- Device usage reached 4.3–4.5 GiB against a 4.28 GiB engine limit and a 4.75 GiB driver budget.
- Every fatal shortage had one shape: HighlightRestoration's 276 MiB "Directional highlight work" in a job started alone over the limit, about the tenth such start of the run. 3 of 16 trials failed at the default cache with a 2 GiB smoke preference, 1 of 5 at 1 GiB in one series and none of 10 in another. Usage was 4439 MiB when the driver refused it, under its 4742 MiB budget, so the driver refused 30–400 MiB below its reported budget. The engine held 3339 MiB, almost all of it eviction-protected editing photos, with 256 MiB spare (998 MiB in the 1 GiB fatal) and 85 MiB in flight.
- **The one retry released nothing.** Held memory, spare and memory in flight were the same at the retry as at the failure. Cache release ran while the failed attempt still held its storage, then that storage returned as spare, and the retry started at once, before anything released had retired.
- Other programs held a steady 1–1.6 GiB of the card. It shrank the budget but did not cause the failures.

Implemented:

- [x] **A test device that refuses what does not fit.** `Gpu::limit_capacity` makes an allocation fail when what the engine holds and has in flight would exceed a capacity, as a full device does, whatever admission estimated. Allocations served from spare never reach it, as on a device. Before the change, both tests below failed: the retry ran out again and the job failed.
- [x] **The retry frees what the failed attempt held,** wherever the device refuses: in a step, while the job starts, or while it packages its results (`Scheduler::retry`). After a shortage the scheduler returns the job to the queue, so the failed attempt's storage returns as spare, guards the job's photo, releases GPU-side cache and every spare buffer and cached upload, and waits for submitted work, so released memory is free on the device. Before, cache went while the failed execution still guarded its photo, which held only on the step path: when starting or packaging failed, the photo was unguarded and could be evicted. That case has no reproducing test, since the test job's first allocation is in a step; guarding the photo on every path replaced the order that protected only one. The retry resumes at the failed node from the stages the attempt stored. Test: `a_job_out_of_gpu_memory_retries_with_released_memory_freed`.
- [x] **A lone job over the limit releases what it can.** Cache in the trimming order, keeping eviction-protected photos' finishing inputs as admission does, then every spare buffer, then a wait for submitted work. The reach check that left cache in place is gone for the lone job. Beside running jobs, admission still releases only what can make the room, since it does not wait. Test: `a_lone_job_over_the_limit_releases_what_it_can_before_it_runs`, which replaces `a_job_too_large_to_ever_fit_leaves_cache_in_place`.
- [x] **The error names the node and the device** (the budget in place of the limit is open, below). `OutOfGpuMemory` reads "not enough GPU memory for Directional highlight work (HighlightRestoration): 276 MiB requested with 4439 MiB in use of the device's 4742 MiB budget". Usage is the device's figure, or what the engine holds and has in flight where the device reports none. The budget is the driver's, or the device's size where it reports none. It is not the engine's limit, which a preference can lower to 1 or 2 GiB and which says less about why the device refused. The render worker already reports failed renders in the support log. The panic in the 1 GiB trial was the smoke harness's own assertion that no render fails (`foveonic-gui/src/main.rs`), not the app.

Decided in this step:

- **The rule for a lone job.** A lone job runs over the GPU limit only once nothing else can free memory for it: it has released every GPU-side cache admission may release and every spare buffer, and submitted work has retired. No other job of the scheduler is admitted when a job runs alone, so there is no running job of its own to wait for, and deferring would wait forever. Batch export and calibration run on executors of their own on the same device. Their submitted work is waited for, but a lone job does not wait for their jobs to end, and freeing spare also frees spare they could have reused. The job must make progress, since an estimate is a guess that only the device can check: today's estimates are about six times too large, and learned ones may still be short for a size not yet seen. The shortage retry then covers a device that refuses it. Owner decision 3's wait for running work is the wait for submitted work. **This departs from the decision's wording and needs the owner's confirmation.**
- **The retry releases everything releasable, not only the node's estimate** (a departure from decision 1's wording, for the owner to confirm). The device refused what the estimate allowed, and the driver refuses up to a few hundred MiB under its budget, so no figure says how much the node needs. A shortage is rare, so releasing every cache once costs less than a second failure. The retry is the job's own, resuming at the failed node, rather than a rerun of the node inside the step: the traversal moves past a node before running it, and a requeued job keeps the stages it stored, so the job path already reruns only that node and what was not stored.
- **Spare after a shortage.** Spare still does not count as used at admission, and a lone job that fits keeps it. After a shortage every spare buffer goes, since a full device cannot place a request no spare buffer fits.
- **The cost for now:** until learned estimates land, a full-resolution job's estimate never fits, so every lone job releases all releasable cache and spare and waits before it starts. This trades the cache's next use and a wait per job for not running out. Measured on media-box below.

Checks:

- [x] Mac (M1 Pro): formatting, both Clippy runs, workspace tests, the renderer example's tests, the three Python suites, the documentation check, and the ignored scheduler, GPU, memory and driver groups.
- [x] media-box, cache workflow, eight full-resolution photos, 1 GiB memory cache, 10 trials each. The base is the 2026-12-10 run of b7c10e8a, 10 trials.

  | build | trials passed | out of memory, fatal (recovered) | started alone over the limit | step latency ms, median (range) | admission wait ms a trial |
  |---|---|---|---|---|---|
  | base | 10/10 | 0 (0) | 78 | 9071 (8872–9146) | 6200–6700 |
  | this change | 10/10 | 0 (0) | 78 | 9976 (9672–10172) | 7493–8301 |
  | this change without freeing spare for a lone job | 10/10 | 0 (0) | 78 | 9839 (9638–9982) | 7409–8030 |

  Neither build ran out of memory at 1 GiB, so these trials cannot show the fix. Earlier series had 1 fatal in 5 there and 3 in 16 at a 2 GiB preference with the 512 MiB spare cap. Every job still starts alone over the limit, as expected: its estimate is about 5.6 GiB against a 4.4 GiB limit, and eviction-protected photos left nothing to release. The step is about 10% slower. The wait for submitted work and freeing spare were first taken for the cause. Traces showed otherwise (below): the wait took 30–50 ms a trial.
- [x] media-box, the same workflow at the default memory cache with a 2 GiB GPU preference, 16 trials. The base ran out of memory in 3 of 16 trials across its earlier series. Its latency and wait are from its 3-trial run of 2026-12-09.

  | build | trials passed | out of memory, fatal (recovered) | started alone over the limit | step latency ms, median (range) | admission wait ms a trial |
  |---|---|---|---|---|---|
  | base | 13/16 across series | 3 (0) | 73 | 8901 (8808–8908) | 6283–6539 |
  | this change | 16/16 | 0 (0) | 73 | 10103 (9746–10401) | 7617–8645 |

  No trial ran out of memory, so none needed the retry: releasing cache and spare and waiting before each lone start kept the device clear of the refusals. Three in sixteen against none in sixteen is suggestive, not conclusive. The step is about 13% slower. The cause and its removal are below.

**The slowdown was memory walks (2026-12-10).** Both builds did the same work: the same trace event counts, 73 lone starts, 772 fresh allocations. In this workload the lone job released no cache and about 320 MiB of spare a trial. The render thread did no more GPU work. It sat between scopes about 850 ms longer a trial. Each lone start spent six units of about 3.4 ms before its first node, where the base spent two. Each unit was one walk of everything held (`memory_resources`, which deduplicates every owner and buffer of eight full-resolution photos). `make_room_alone` checked the GPU limit three times through `needed()`, which walks, though `over_gpu_limit` reads only the device's usage and the estimate. `release_shortfall`, `release_down_to` and `release_memory` each walked the same state again.

- [x] The GPU-limit check takes the remaining peaks and needs no walk. Releasing starts from its caller's walk, and `release_memory` takes that walk rather than walking again. A lone job over the limit walks once, and every scheduler trim walks once instead of twice. Behaviour is otherwise unchanged. Test: `a_lone_job_over_the_limit_walks_what_is_held_once_more_than_one_that_fits`. It counted 6 walks against 1 before the change, and 1 against 0 after.
- [x] media-box, the same workflow at the default cache, interleaved runs of 5 trials, 2026-12-10:

  | build | trials passed | out of memory, fatal (recovered) | started alone over the limit | step latency ms, median (range) | admission wait ms a trial |
  |---|---|---|---|---|---|
  | base b7c10e8a | 10/11 | 1 (1) | 73 | 8521 (8462–8839) | 6831 |
  | out-of-memory fix cc7ae945 | 10/10 | 0 (0) | 73 | 9717 (9563–9974) | 8441 |
  | this change | 15/15 | 0 (0) | 73 | 7904 (7788–8043) | 5705 |

  The fix is now 7% faster than the base rather than 14% slower. Each lone start spends one 3.4 ms walk before its first node, where the base spent two. Each scheduler trim also walks once instead of twice. The base's fatal shortage was its first trial of one run, in Directional highlight work. All runs used the dummy plug at 3840x2160@30.

Open:

- [x] **Freeing spare for a lone job over the limit.** Settled on 2026-12-11: it always frees spare ([one make-room policy](#one-make-room-policy-2026-12-11)). Today's estimates never fit at full resolution, so this frees spare before every such job, though spare does not count as used and freeing it never changes the decision. Measured on media-box above.
- [ ] **The error reports the driver's budget, not the engine's limit** that decision 2 named. The engine's limit is the budget less a margin, lowered by the preference to 1 or 2 GiB in the field runs, which says less about why the device refused. For the owner to confirm.
- [ ] Eviction-protected editing photos alone held about 3.3 GiB on the 6 GB card, over a 1 or 2 GiB GPU limit set by the preference. Nothing can be released for a lone job then, so it still runs over the limit. Whether protection should give way when protected photos alone exceed the GPU limit, rather than only the target, is for the owner.
- [ ] The engine limit's margin is a tenth of the budget, at least 256 MiB. The driver refused allocations up to 400 MiB under its budget. Whether the margin should grow on Vulkan, or follow the learned peaks, can be decided once lone jobs no longer run over the limit.

### Recheck after reducing Quattro working memory (2026-12-12)

Replayed the Automatic cache workflow from the temporary stress harness on an RTX 3050 with 6 GB. This workload uses five Merrill and three Quattro originals (DP0, sd and sd H), eight native photos, import in the background and no disk cache. A temporary diagnostic recorded the failing allocation before the retry. Main (`fdb323a6`) and the [Quattro changes](../width-and-host-performance.md#quattro-working-memory-and-sparse-repair-2026-12-12) each passed five of five trials, with one recovered shortage every time.

On main the driver refused phase extraction five times (one 86 MiB RGB buffer and four 114 MiB blue buffers). With the changes the failures were three at extraction and two at the earlier 171 MiB sensor upload. The retry released 1485–1577 MiB of spare storage across the two builds. Median cache workflow times were 5953 and 5780 ms in these separate batches. The driver budgets differed by about 33 MiB and a previous pair of batches was nearly level. No reliable workflow gain established.

Keep the policy unchanged. The next question is how much spare storage is reusable by the incoming sensor buffers when the lone job is admitted. Lowering the later highlight peak did not prevent an earlier allocation from failing.

**Why the incoming buffers miss spare (2026-12-12, from the code; the shortage also happens on main, so it predates this branch).** No existing rule frees that spare before the new photo allocates:

- Admission reads the device through `Gpu::memory_now`, which subtracts spare on the premise that the next render allocates out of it. A job that fits the GPU limit only because spare counts as free is admitted without releasing any. `make_room`, which frees every spare buffer, runs only for a lone job over the limit by estimate or after a shortage.
- When the first job of an idle engine starts, `Recycler::scope` raises the high-water mark to everything held plus spare, so `hold_new` frees nothing for that job's fresh buffers.
- `Recycler::take` reuses a spare buffer only if it is at most half again as large as the request. The sensor upload (171 MiB) and the phase extraction buffers (86 and 114 MiB) of a photo from another family or size usually find none, so they are fresh allocations beside 1.5 GiB of spare.

Making that spare reusable means releasing spare that admission counts as free whenever a fresh allocation needs the room, using the device's live usage. That is the second bound left open under [spare up to the target](#spare-up-to-the-target-2026-12-10), so it is the owner's decision and was not implemented here. The retry recovers each shortage.

## Learned per-node estimates (2026-12-10)

Follows the [owner decisions](#owner-decisions-2026-12-09-and-2026-12-10). Admission keeps its structure: what is held and the remaining estimated peaks of running jobs, against the target and the live GPU limit. Only each node's numbers change. Spare credit and the release order stay as they are; the 512 MiB spare cap stayed too until [spare up to the target](#spare-up-to-the-target-2026-12-10) removed it. What is learned is read from the allocator's attribution, so nodes need no code to learn, and buffer reuse stays behind the node's context.

Built:

- [x] Each node run is an owner of its own (`Owner::Node { kind, run }`). Runs of one kind in other jobs, on other threads, or still in flight from earlier runs no longer add to a run's count, so learning needs no window per graph or per job. Reports give each node kind together: held and in flight summed over its runs, and its largest run's peak. A report's window is still device-wide, so the scenario report still compares nodes only in graphs that ran alone.
- [x] A node's declared outputs are the run's until it returns them, then move to their output owner as before. So a run's peak is its outputs and scratch, the two parts admission estimates.
- [x] After a node returns its outputs, the executor asks its context to learn: the outputs are the run's own storage it returned, and the scratch is its peak less them. A run that fails part way is not learned, so an out-of-memory failure cannot teach a figure that is too small. The plan and the run size a node by one input-extent rule and one output-size rule.
- [x] **Outputs scale by their planned size, not the input's pixels** (owner-confirmed 2026-12-10). An output's planned size is its declared size: the extent the node's call parameters give it, times its image description's bytes per pixel. In the memory logs of the earlier stress runs, output bytes per input megapixel varied within one kind by up to 38 times: ImageRegion 0.28 to 10.6 MiB/MP, StitchLayers 0.1 to 11.4, Texture 0.2 to 15.3, Banding 1.7 to 11.4, CodeCrop 0.7 to 6.9. Crops, regions, resampling and optional outputs make the ratio vary. A first run on a small crop would then teach too little for a whole photo, and a learned largest ratio would overestimate every crop after it. The plan already sizes each output exactly from its declaration, which [render nodes](../../docs/specs/render-nodes.md) makes the one source for memory planning. So the learned output figure is what a run returned per planned byte: 1 for a fresh output or an input rewritten in place, up to 1.5 for a spare buffer larger than asked. A pass-through such as ImageAlias is not learned (below), so it keeps the zero its audited contract gives.
- [x] Each node run's own bytes are written to the memory log under `runs`, beside the estimate. Unlike the device-wide window, they hold with jobs running together. The scenario report does not read them yet.
- [x] The plan takes each node's learned figure when its kind has run and its seed otherwise. **The learned figure replaces the seed whichever it was, audited contracts included.** One rule is simpler than deciding per kind which source to trust, and an audited contract states logical sizes while the learned figure is what the allocator gave, including a spare buffer up to half again as large as asked. The memory log names each node's `basis`: `learned`, `audited` or `generic`.
- [x] **Preparation graphs are learned the same way**, since their nodes run through the same executor step: Source, Repair, Calibrate, ReduceLayers and the rest. Their estimates are used wherever they run inside a render job. A reduced photo's preparation runs before any job through its own bare graph, outside admission, so it still has no estimate. Admitting it would make preparation a job of the scheduler, which is a change of structure, not of numbers.
- [x] Behavioural tests: the scaling arithmetic and that a smaller run does not lower what was learned; a finished run is learned and a failed one is not; runs of one kind beside each other, with an earlier run's scratch in flight, learn only their own memory; a node is planned from its seed until it runs, then from what it took, matching its measured peak, and four times the pixels plans four times the output and scratch.
- [x] Scheduler and driver tests that compared estimates across renders now compare them in one learned state: the profiling check begins both renders before either runs, and the admission tests that take turns all start from a scheduler that learned from a render of another photo it no longer holds.
- [x] **The plan sizes a node at the extent it runs at.** The run takes its input extent from the first input with an image description and falls back to the graph's root extent; the plan passed on the extent it planned for undescribed outputs too. A node reading only undescribed buffers, such as Ratio and Texture reading banding tiles, was planned at a quarter of the pixels it ran at, so its learned figures came out four times too small: on the Mac cache workflow Ratio and Texture were planned at 0.25 and 0.35 of what they took. The plan now passes on only described extents, as the run does. A repeat render of a Merrill photo with reconstruction is planned at least what each node kind took (behavioural test; it failed for Ratio, Texture and StitchLayers before).
- [x] **A run that passes an input on is not learned** (review). Sharpen at zero and an unresized ResampleRgb return their input; learning that run taught an output of zero, which replaced the seed and underestimated the next run that writes. Outputs found in the cache are no longer reported as returned. A node that rewrites its input in place takes it as its own storage through one context call, so it is learned as writing its output: PackedLab and the residual RGB finish checked for sole ownership themselves and now use that call.
- [ ] Open risk: scratch scales by input pixels. For nodes whose working size follows a crop or a resampled output, such as ImageRegion, CodeCrop and ResampleRgb, scratch learned from a whole-photo run overestimates a crop, and fixed-size scratch learned at a small preview stays as a per-pixel rate. Either order can underestimate once: a crop-following node first learned on a small crop underestimates a later whole image, and fixed-size scratch first learned on a large photo underestimates a later small preview. The largest-seen rule corrects each after that run, as for any first run.

Measured (2026-12-10, release builds, 8-photo cache workflow at the default cache, 5 trials each, plus the 1 GiB rapid-supersession and cached-switch scenarios, 3 trials):

- **Estimates now match what nodes take.** Each node run's own bytes against its learned estimate: the median per kind is 1.08 on both media-box and the Mac (range 1.0 to 2.0), where generic estimates were about 4. The estimates of the jobs that waited in a run, summed, fell from 5625 to 1978 MiB on media-box and from 5125 to 1730 MiB on the Mac. Those are totals over about 60 waits, not one job's: on media-box about 33 MiB estimated per wait against about 12 MiB a job actually added (761 to 766 MiB added in all).
- **No margin is needed.** Of 2400 learned estimates per host, a run at a size its kind had already run at exceeded its estimate 81 to 95 times. Most were over by under 10 MiB, from spare buffers up to half again as large as asked. Highlights was over by 48 MiB once per trial. Runs at a size not yet seen exceeded 150 to 165 times, by up to 76 MiB (Fppd). No trial ran out of memory.
- **Full-size jobs still run one at a time, and estimates are not why.** On media-box, 360 of the 365 lone starts over the limit found the GPU already holding more than the 2 GiB target before the job (median 3.1 GiB held against a median 30 MiB still to allocate). The Mac's deferred jobs needed 90 to 180 MiB but were 1.9 GiB short of the target. The target, not the estimate, keeps the cache workflow serial.
- **Latency.** Media-box cache workflow step, median of trial medians: 8768 ms before the out-of-memory fix (b7c10e8a), 10000 ms with it (cc7ae945), 9778 ms with learned estimates on top. All three had the same 73 lone over-limit starts. Waiting for submitted work before them took 30 to 50 ms per trial in both later builds, so it does not explain the fix's cost. The extra time shows as admission waits: 6.2 s, 7.8 s and 7.7 s per trial. The Mac step was 7834 ms against 8404 ms before the fix.
- The 1 GiB scenarios on media-box were compared only with runs before the out-of-memory fix: rapid supersession took 501 ms against 435 ms, and cached switch kept 133 ms. Process and GPU peaks stayed within 3% of the earlier runs.

## Spare up to the target (2026-12-10)

Owner design, 2026-12-10. The recycler is a cache of spare GPU buffers inside the allocator, and admission already treats spare as free room (`Gpu::memory_now` subtracts it).

- **The fixed 512 MiB cap on active spare is gone.** Spare may fill the room up to the target. Trimming to the target already frees spare first, whatever of it does not fit beside what is retained, and beside a discrete GPU the GPU target is the GPU limit, so spare stays under the limit too. While jobs run, spare still never lifts held storage above their own high-water mark.
- **The 192 MiB idle cap stays on unified memory only** (`MAX_IDLE_UNIFIED_SPARE_BYTES`), where the combined target already keeps spare small. The recycler takes the device's memory pool (`MemoryPool`) when the device is made. Beside a discrete GPU it keeps no idle cap: the render thread's trim after each render bounds idle spare by the target.
- Tests: `spare_outgrows_the_old_cap_and_idles_by_device_kind` keeps 640 MiB of active spare (the old cap kept 512) and checks the idle rule of each kind of device. The random recycling model runs for both kinds. The tests that check the idle cap build a unified recycler, so they pass on a discrete host.


Independent review (2026-12-10) found two gaps that removing the cap exposes beside a discrete GPU:

- [ ] **The target trim does not see memory the engine does not count.** Beside a discrete GPU, spare may fill `gpu_limit − retained` (`MemoryTarget::gpu_room`), which leaves out the display, GUI textures, driver memory and memory in flight. The limit's margin (a tenth, at least 256 MiB) is meant for those, but nothing now bounds spare by the device's live usage, as the 512 MiB cap did in effect. A fix would also keep spare within `limit − used` from `Gpu::memory_now` in `trim_kept_for_reuse`: a second bound, so a new rule.
- [x] **A request no spare buffer fits allocated before spare was trimmed.** `Context::allocate_storage` created the fresh buffer, then trimmed spare to the high-water mark. Admission counts spare as free, so a device near full could refuse an admitted job's allocation while spare it could release was still held. Fixed (owner, 2026-12-10: part of "spare is the first thing released"): `Recycler::hold_new` counts the capacity as held and trims spare before the device is asked, for storage and uploads alike, and `Recycler::take` counts a reused buffer as held, so `ReadGuard::recyclable` no longer holds. Test: `a_request_no_spare_fits_releases_spare_before_asking_the_device`, which failed before. Spare freed this way is counted until its work retires, so a job's peak now varies by about a buffer with GPU timing: `a_job_out_of_gpu_memory_retries_with_released_memory_freed` drops spare before measuring, takes the largest of three measured peaks, and leaves the device short by the leftover photo rather than one byte. An upload's staging allocates inside the same call, so a staging failure does not leave its buffer counted as held.
- [ ] Batch export leaves spare between its photos until the render thread trims when the export ends.

The first gap was to be measured before any second bound (owner, 2026-12-10). The media-box stress run below shows it: the device refused an allocation while 1.7 GB of spare was held, which the retry recovered. For the owner: whether to add the second bound.

Measured (2026-12-10, release builds through the coordinator, against c36f286c; profiling-only driver changes on temporary commits: memory cache Automatic passed as "no preference", and 4 and 6 GiB):

- **media-box (RTX 3050 6 GB), latency comparison at the discrete default (Automatic), 8 trials:** memory pressure, cache workflow, cached switch, rapid supersession, slider drag and warm edit were all within noise. Cache-workflow zoom 326 → 329 ms, slider drag 157 → 158 ms, rapid supersession 106 → 104 ms.
- **broken-screen-macbook-pro (M1 Pro 16 GB), the same six workflows at 2 GiB (the unified default) with peak memory, 8 trials:** all within noise. Peak memory moved within its floor: cache workflow 1447 → 1397 MiB, cached switch 1599 → 1623, rapid supersession 1594 → 1616, the others within 6 MiB. At 4 and 6 GiB (6 trials) the four workflows compared were also within noise with the same peaks: these workflows stay under 2 GiB, so the target never binds.
- **media-box stress, eight native photos in the cache workflow at the discrete default, 5 trials each:**

  | build | trials passed | out of memory (recovered) | spare freed at the shortage | device usage peak against its budget | engine-held peak | process peak | cache-workflow step |
  |---|---|---|---|---|---|---|---|
  | base c36f286c | 5/5 | 1 a trial (5) | 94–157 MiB | 4845–4909 of 4917 MiB | 4056 MiB | 1621 MiB | 6098 ms |
  | this change | 5/5 | 1 a trial (5) | 1664–1728 MiB | 4736–4902 of 4917 MiB | 4091–4114 MiB | 1630 MiB | 6069 ms |

  The GPU limit is 4425 MiB and the target equals it. Both builds ran over the limit, to within 15–180 MiB of the driver's budget, and the device refused one engine allocation a trial, which the retry recovered. No trial failed, and no log of the app, display or GUI recorded running out of memory or a panic. **Finding 1 shows in practice:** with this change the device refused while 1.7 GB of spare was held, against at most 157 MiB with the cap. Releasing spare before a fresh buffer frees only what the running jobs' high-water mark no longer leaves room for, not what the device lacks. Peak usage, latency and the shortages per trial did not change. Medians of trials: process peak and step.
- **Mac, the unified target (the held amount) at 2, 4 and 6 GiB, the same stress workflow, this change, 5 trials each:**

  | memory cache | cache-workflow step, median | process peak, median | GPU usage peak | jobs that waited for memory | out of memory |
  |---|---|---|---|---|---|
  | 2 GiB | 6292 ms | 5278 MiB | 3656 MiB | 60 | 0 |
  | 4 GiB | 5528 ms | 6207 MiB | 4563 MiB | 8 | 0 |
  | 6 GiB | 4981 ms | 7073 MiB | 5150 MiB | 0 | 0 |

  Each step up costs about 0.9 GB of process memory and saves 0.6–0.8 s of the 8-photo step. The owner raised the default to 4 GiB ([below](#the-unified-default-2026-12-10)).

## The unified default (2026-12-10)

Owner decisions, 2026-12-10, from the sweep above (2, 4 and 6 GiB on the M1 Pro 16 GB: cache-workflow step 6.29, 5.53 and 4.98 s, process peak 5.3, 6.2 and 7.1 GB, jobs that waited for memory 60, 8 and 0):

- [x] **The unified-memory default is 4 GiB** (`DEFAULT_COMBINED_TARGET_BYTES`). The discrete default (4 GiB of system memory and the GPU limit) and the browser build's fixed limits are unchanged. The [interactive-rendering goal](../../docs/specs/interactive-rendering.md) becomes about 4 GB steady and 6 GB peak on a 16 GB machine.
- [x] **A memory cache size the user chose keeps loading as that number, 2 GiB included.** Main's [saved-file migrations](../../docs/specs/saved-file-migrations.md) already give this: settings live in `settings.v1.json`, and only the step from the unversioned `settings.json` of 0.10 and 0.11 reads a saved 2 GiB as Automatic. The branch's own `format_version` field, written before that landed, was dropped when the memory chain was combined (2026-12-11). Test: `a_saved_2_gib_memory_cache_stays_a_choice`.
- [x] **Thumbnails keep 512 MiB under Automatic** (`DEFAULT_THUMBNAIL_BYTES`, its own constant rather than a quarter of the combined default), natively and in the browser.
- [x] **One memory description per device.** `DeviceMemory::pool` (`MemoryPool::Shared` or `MemoryPool::Separate`) is decided once in `device_memory::with_build` and replaces the `unified` flag. The target, the GPU limit and the recycler's idle limit read only that ([render scheduling](../../docs/specs/render-scheduling.md#goals)). A bandwidth distinction, if it ever matters, is measured and added to the same description.

## One signature per node kind (2026-12-10)

Memory is learned per `Operation::kind()`, so a kind whose outputs change with a parameter learns one figure for different steps. Two kinds did that (owner decision: split them, with `kind()` staying the one identity).

- [x] **OrderedBlueRepair is three operations:** `DirectionalBlueRepair`, `DarkOffsetBlueRepair` and `GeneralBlueRepair`. Directional returns the blue plane and the repair mask, and General reads that mask. The preparation keeps its stage, since record selection depends on it, and `Operation::ordered_blue_repair` picks the operation from it. Each stage has its own entry function sharing one dispatch loop and one shader.
- [x] **Fppd is two operations:** `FppdMono` on the full-resolution blue plane and `FppdColor` on the RGB layers, picked by `Operation::fppd` from the preparation. FppdColor already allocated only a 4-byte placeholder mask.
- [x] **The mask was working state in every stage, not a discarded output.** Directional and General search past pixels marked 2 and mark each repaired center 1, so later jobs see earlier repairs. Dark offsets read only the marks. So:
  - Dark offsets look their marks up in the sorted mark list in the shader and allocate no full-size mask (one 4-byte placeholder).
  - General continues Directional's mask in place through `own_or_copy` when nothing else holds it, instead of copying it into a new mask.
  - The shader's first pass, which copied blue and cleared or copied the mask, is gone. Blue is a buffer copy and fresh storage is already zero.
- [x] Outputs are bit-identical. Base and branch release builds rendered seven Quattro originals (DP0, DP1 pblog, DP2, DP3, DP3 ISO 800, sd Quattro, sd Quattro H) and two Merrills in colour and monochrome. The final images matched byte for byte, and so did every Quattro capture of `luma-repair.directional`, `luma-repair.dark-offsets`, `luma-repair.blue` and, on the sd bodies, `phase-detection.blue` and `phase-detection.rgb`.
- [x] Recipes and sidecars store neither the stage nor the kind, so saved edits are unaffected.
- [x] **Measured on broken-screen-macbook-pro (M1 Pro), release builds, base c36f286c against this change,** the 8-photo cache workflow (5 trials) and the 1 GiB rapid-supersession and cached-switch scenarios (3 trials each). Dark-offset repair's scratch fell from 82–115 MiB to 2 MiB. Replaying the logged runs through the built learner (scratch per input pixel, largest seen), the worst scratch underestimate fell from 85 to 39 MiB per run and from 107 to 27 MiB per job, and the 90th percentile of overestimates from 6.0 to 5.3 MiB per run and from 32.0 to 30.5 MiB per job. The remaining worst misses are other kinds. Process and GPU peaks did not change (cache workflow 5249 against 5241 MiB process, 3431 MiB GPU in both): the peak falls elsewhere in the workflow, not during Quattro blue repair. General repair's learned scratch is still about one mask (open item below).
- [x] **Resolved by [defect sets](./defect-sets.md): Directional's mask had no image description,** so the plan sized it at the widest layout, 16 bytes a pixel, and overstated the memory released after General by about 230 MiB on a Quattro. The mask is now a packed two-bit map, and the plan sizes `DefectMap` outputs at their own byte length, `defect_set::map_bytes`: ceil(width / 16) × height × 4 bytes.
- [ ] **Open: General's in-place mask is learned as scratch.** `own_or_copy` transfers the mask to the running node, so its run counts the mask in its peak, while the plan also counts it as held until General releases it. The [packed map measured 5.15 MiB](#did-the-sum-miss-an-allocation) on the DP1 and DP2 Quattro. When something else holds the mask, General needs a writable copy.

## The memory chain combined (2026-12-11)

`integration/memory-chain` merges, in order and without fast-forward, measure/memory-scenarios, fix/gpu-oom, work/learned-gpu-estimates, work/recycler-cap and work/node-split onto main (bf946c4d). Each had its own review. This records the combined review and checks.

Conflicts and how they were resolved:

- `scripts/coordinator/jobs.py`: main's startup limit and the scenario branch's build comparison on every platform both kept. The comparison passes the startup limit and runs wherever the scenario driver does, since the exact process peak is read on each platform. `coordinate.py compare --memory`'s help no longer says macOS.
- `crates/foveonic-gui/src/preferences.rs`: main's saved-file migrations already read a saved 2 GiB as Automatic only in the unversioned `settings.json`, so the recycler branch's `format_version` field was dropped ([the unified default](#the-unified-default-2026-12-10)). The 512 MiB thumbnail default stays.
- `docs/specs/multi-edit.md` and `docs/optimization-log.md`: the 4 GiB default and the unified-only idle cap, with main's migration wording and archived plan link.
- This plan: both branches' sections kept.
- One test main added after the scenario branch forked patched the renamed `scenarios.wait_guarded` (now `wait_measured`, which also returns the process peak).

Combined review (independent, of the net diff against main), fixed as separate commits:

- [x] **A fatal second shortage was reported twice.** `step_all` offered the step's error its retry, then `finish` passed the same error through and offered it again, so `memory.out_of_gpu_memory` fired twice and the scenario report counted two shortages for one. `finish` now offers a retry only for an error the step had not already offered one. Test: `a_job_out_of_gpu_memory_retries_once_and_then_fails` counts one shortage event per shortage; it counted 3 for 2 before.
- [x] Simplifications that keep behaviour: callers requeue a job before `retry` makes room, instead of passing a closure; a viewport group computes its shortfall once; the out-of-memory message drops an arm no owner reaches (outputs are allocated under their node's run, and the label names the output); a node run keeps its kind and id; the memory pool is one rule of adapter type and build, which the recycler reads without a second device read.
- Rust lines against main: +2162 −574 before the review, +2205 −593 after (the fix and its test +21, the simplifications +3 net).

For the owner, from the review (not done):

- [x] **One routine to make room on the device** (owner-approved, 2026-12-11, [below](#one-make-room-policy-2026-12-11)). `retry` and `make_room_alone` now share `make_room`, and a lone job over the limit always frees spare.
- [x] **Freeing spare for a lone job over the limit** (open above), settled by one make-room policy. It had its data: with learned estimates, 360 of 365 lone starts on media-box were still over the limit because eviction-protected photos held the cache, so spare and cached uploads are still freed before nearly every full-size job.
- [ ] **Other kinds still learn several stages under one `kind()`:** DirectionalBanding (tiles, window, measure, correct), BlueDespeckle, ColumnGain and HighlightRestoration with and without evidence. Only scratch per input pixel mixes, since outputs scale by planned bytes. The memory log's `runs` can show each kind's spread before deciding whether to split.
- [ ] **Fixed-size scratch learned on a small run** keeps a high rate per pixel for the session (1 MiB at 0.25 MP plans about 96 MiB at 24 MP), an overestimate the largest-seen rule never lowers.
- [ ] Smaller ones left: the recycler's `take` and `hold_new` could return the guard themselves (about 5 lines); the Automatic help text hard-codes 4 GB; `AGENTS.md` still says `--memory` runs on macOS only.

Checks on the combined branch (after the review's commits):

- [x] This Mac: formatting, Clippy native and for the browser, the documentation check, workspace unit tests (1612 passed), the three Python suites (6, 415 and 220 tests), and the ignored GPU and original-file tests in release: `gpu::` (57), `render::` (240, covering `render::memory`, `render::scheduler`, the Quattro and monochrome repair and phase-correction tests), `interactive::cache_tests` (7) and `nodes::sensor::fppd` (1). Seven `render::` tests first failed only for their inputs (two need the DP1s environment, one the sd Quattro environment, one the Merrill-only folder, three a Quattro original outside the standard set); all passed with the inputs their inventory group declares.
- [x] **broken-screen-macbook-pro, `coordinate.py compare --memory` against main, 8 trials:** overall an improvement. Every latency and peak memory was within noise except warm edit under memory pressure, 91.8 → 66.6 ms. Peak memory: memory pressure 1607 → 1632 MiB, cache workflow 1450 → 1404, cached switch 1619 → 1603, rapid supersession 1599 → 1607, slider drag 984 → 985, warm edit (8) 1601 → 1593, initial (8) 1593 → 1582. Scenarios pass 2 GiB explicitly, so the 4 GiB unified default is not what these measure.
- [x] **media-box, `coordinate.py compare` against main, 8 trials, the same seven workflows:** overall an improvement, the rest within noise. Warm edit under memory pressure 108.3 → 83.5 ms, cache-workflow zoom 320.7 → 316.3 ms, slider drag 158.7 → 158.5 ms, rapid supersession 124.9 → 127.3 ms, cached switch 33.3 → 33.2 ms, warm edit (8) 41.5 → 33.5 ms, initial (8) 1209 → 1217 ms.
- [x] **media-box stress at the discrete default (Automatic), eight native photos in the cache workflow, 5 trials,** with the same temporary profiling-only harness as [spare up to the target](#spare-up-to-the-target-2026-12-10), deleted afterwards. 5/5 passed. One shortage a trial, each recovered by the retry and now reported once. Spare freed at the shortage 1664 MiB, device usage peak 4902 of a 4917 MiB budget (limit 4425 MiB), engine-held peak 4113 MiB, process peak median 1627 MiB, cache-workflow step median 6047 ms (5994–6091), 3–4 lone starts over the limit a trial. These match work/recycler-cap's own row (6069 ms, 1630 MiB, 1664–1728 MiB spare at the shortage), so combining the branches changed nothing there.

## One make-room policy (2026-12-11)

Owner-approved on 2026-12-11, on `work/make-room`. The scheduler freed memory for a job about to run alone in two places: `make_room_alone`, before a lone job over the GPU limit by estimate, released cache in the trimming order and freed spare and waited only while still over, and `retry`, after a shortage, released everything not guarded, spare included, and waited. Both now call one `make_room`: release cache as a `Release` asks (the shortfall, or everything after a shortage), free every spare buffer and cached upload, and wait for submitted work. The retry guards its job's photo around it, since its job is back in the queue. A lone job's running execution already guards its photo.

- **Behaviour change:** a lone job over the limit always frees spare and waits for submitted work, even when releasing cache made the room. 360 of 365 lone starts on media-box freed it anyway.
- Unchanged: eviction-protected photos keep their finishing inputs below the target for a lone job and lose them after a shortage, now stated by `Release` rather than by which limits a caller passes. `memory.over_limit_alone` is recorded only for a lone job still over the limit. `memory.released_for_admission` is recorded only for a shortfall, as before, since `memory.out_of_gpu_memory` already marks a shortage.
- Test: `the_first_job_releases_cache_to_fit_the_gpu_limit` now also checks that spare goes. It failed before the change.
- Independent review: no regression found. Fixed: the finishing-input rule was read from the spare-release reason (now `Release`), the lone path took a guard that always failed (now only the retry guards), and the retry emitted `memory.released_for_admission` with an unbounded shortfall (now not emitted). The extra wait is recorded above. Rust lines against main: +71 −56. The scheduler is 3 lines shorter, `SideBytes::gpu` adds 7, and the test and its helper export add 12 and remove 2.

Checks:

- [x] This Mac: formatting, Clippy native and for the browser, the documentation check.
- [x] broken-screen-macbook-pro: workspace tests in release, and the ignored `render::scheduler` (34), `render::memory` (11) and `gpu::` (57) groups with their declared inputs. `a_command_buffer_the_driver_aborts_fails_only_its_job_which_runs_once_more` passed in the first run and then failed 4 of 5 reruns at its precondition, "the driver did not abort the stalled command buffer", which its own comment names as the driver's choice, not the scheduler's.
- [x] **broken-screen-macbook-pro, `coordinate.py compare --memory` against main:** memory pressure, warm edit (8), cache workflow (2) and initial (8) all within noise, peak memory included (memory pressure 1601 → 1621 MiB, warm edit 1607 → 1604, cache workflow 1401 → 1399, initial 1611 → 1629).
- [x] **media-box, `coordinate.py compare` against main:** the same four workflows within noise (warm edit under memory pressure 83.2 → 80.9 ms, warm edit (8) 33.3 → 33.2 ms, cache-workflow zoom 310.8 → 310.5 ms, initial (8) 1180 → 1178 ms).
- [x] **media-box stress at the discrete default (Automatic), eight native photos in the cache workflow, 5 trials each, base main and this change back to back,** with the temporary harness of [spare up to the target](#spare-up-to-the-target-2026-12-10), deleted afterwards. Both 5/5, one shortage a trial recovered by the retry, 2–3 lone starts over the limit a trial, device usage peak 4708–4772 MiB, process peak 1603–1675 MiB (base) and 1619–1723 MiB (this change), cache-workflow step median 6055 ms (base) and 6084 ms (this change). These lone jobs were still over the limit after releasing cache, so both builds freed spare before them, as expected.

## Simplification pass (2026-12-11)

A pass over the memory work as a whole (`bf946c4d..work/make-room`), after an independent review of its Rust production code. No agreed behaviour changed. Production Rust against bf946c4d: +1612 −488 before, +1612 −510 after.

Applied, one commit each:

- [x] A first speculative job's admission walks what is held once: its delivered result is checked against the target from the walk `needed` already made, and `result_shortfall` goes. Guarded by `a_lone_speculative_job_short_of_free_memory_holds_nothing_back`.
- [x] The output size a node run learns from is named `planned_bytes`, as the plan sizes it, not the size the node declares.
- [x] The recycler's trim frees a released buffer too large for spare, instead of `release` repeating that rule. Guarded by the oversized-buffer test in `storage_test.rs`.

Considered and not done: one match in `release_cache` and passing the target into `make_room` (more lines, one device read saved); moving `MemoryReport::node` and `Needed::total` into tests (test-only already, nothing gained).

For the owner:

- [x] (approved and done, see [owner cleanups](#owner-cleanups-2026-12-11)) One test sink in `diagnostics::event` would replace the scheduler's seven test-only counters and the recycler's `take_freed` (about 70 production lines). It is a new test hook, and the scheduler and storage tests would read events by name.
- [x] (approved and done, see below) The memory pool is one rule (`pool_of`), but it is evaluated on every device read and again for the recycler. Holding it once on `Gpu` would drop `DeviceMemory::pool` (about 10 lines), which the scenario report reads and the test hooks set.
- [ ] `DEFAULT_COMBINED_TARGET_BYTES` and `DEFAULT_CPU_TARGET_BYTES` are both 4 GiB. One constant, unless the two defaults are meant to diverge.

Checks:

- [x] This Mac: formatting, Clippy native and for the browser, the documentation check.
- [x] broken-screen-macbook-pro, at 366e5f54: workspace tests in release, and the ignored `render::memory`, `render::scheduler` and `gpu::` tests together (101 of 102 passed). The one failure was `a_command_buffer_the_driver_aborts_fails_only_its_job_which_runs_once_more` at its precondition, "the driver did not abort the stalled command buffer", after the GPU failure tests, as its comment describes. Run alone it passed 5 of 5 on this branch, and on main (4386c6c6) 2 of 5, failing at the same precondition. The flake is the driver's and predates this pass.
- [x] broken-screen-macbook-pro, `coordinate.py compare --memory` against main: memory pressure, warm edit (8), cache workflow (2) and initial (8) all within noise, peak memory included (1601 → 1608, 1607 → 1626, 1401 → 1394, 1611 → 1621 MiB).
- [x] media-box, `coordinate.py compare` against main: the same four within noise (warm edit under memory pressure 83.2 → 83.2 ms, warm edit (8) 33.3 → 33.3 ms, cache-workflow zoom 310.8 → 313.1 ms, initial (8) 1180 → 1176 ms).
- [x] media-box stress at the discrete default, eight native photos in the cache workflow, with the temporary harness of [spare up to the target](#spare-up-to-the-target-2026-12-10) on temporary commits, deleted afterwards. Main 10 trials, this pass 10 trials, interleaved: all passed, one shortage a trial recovered by the retry, 3–4 lone starts over the limit a trial, 1664–1728 MiB spare freed at the shortage in both, process peak 1553–1682 MiB (main) and 1584–1720 MiB (this pass), cache-workflow step median 6097 and 6025 ms (main) and 5964 and 5999 ms (this pass).

## Owner cleanups (2026-12-11)

The owner approved the first two items above. One commit each, then a tock and the review's fixes. No production behaviour changed.

- [x] Tests read diagnostics events instead of test-only counters. `diagnostics::test_events::start()` captures the events the test's own thread emits through `diagnostics::event`, by name and fields, until its guard drops; a captured event is not traced. The scheduler's seven counters and the recycler's `take_freed` are gone (scheduler and storage −103 lines). The hook adds about 75 test-only lines and a test-only sink arm to each `Fields` method, so the crate's line count is about even; the gain is that production code no longer keeps copies of what it already reports. None of the counters was read outside tests. A test starts its capture just before the work it checks, so helpers' own schedulers are not counted. `abandoned` is now the `memory.admission_deferred` events with `running` false, which only `abandon` emits.
- [x] `Gpu` decides its `MemoryPool` once, when it is built, and executors copy it. `DeviceMemory::pool` is gone; `MemoryReport` carries `pool` beside `device`, and `scenario_memory.py` reads `report['pool']`. The test hook is `report_memory(pool, memory)`, overriding `memory_now` only, as before.

Checks:

- [x] This Mac: formatting, Clippy native and for the browser, workspace unit tests, the documentation check, the profiling Python tests (415).

- [x] broken-screen-macbook-pro, at 76ab9b73: workspace tests in release (at eda60188, before the review's test-only fixes), and the ignored `render::memory`, `render::scheduler` and `gpu::` tests together, 102 of 102 passed, the driver-abort test included.
- [x] broken-screen-macbook-pro, `coordinate.py compare --memory` against ba597960: memory pressure (8) and warm edit (8) within noise, peak memory included (1619 → 1593, 1595 → 1618 MiB).

## Allocation ownership and prediction trials

**Scope.** Research after [node conformance](../self-contained-nodes.md#node-conformance-implementation). Keep existing guards, node declarations, submission order and production admission policy. Check three questions independently. Can the engine explain what is live? Can it predict a request using the rules that allocate it? Can it actually recover the space admission credits without additional waits?

### Identity and retirement

A charge ID already follows a physical allocation within a device ledger. A guard ID and its write generation identify a particular use. Join those IDs when storage changes hands. In three Metal replays, 723 charges had multiple bindings at least 1 MiB in size. Of those, 348 served multiple requested sizes. At 93 traced input visits the graph had one remaining consumer while the guard had multiple strong owners. At 246 visits one guard served multiple remaining graph consumers. Consumer counts include requested results. Keep graph uses and guard references separate. These counts alone imply no erroneous writes or copies.

The Classic DP1 monochrome render at eighth scale added 205.85 MiB against 184.48 MiB predicted. Calibration allocated its output while packed sensor codes and their upload staging still accounted for 27.56 MiB each. The node estimates missed the overlap.

On the Merrill rocks and tree shadows image, Column's output matched exactly and its scratch estimate missed by 304 bytes. At its peak about 310 MiB had left the recycler and was still charged. A 184 MiB allocation returned to spare at submission 715. When it was evicted, 715 had retired and 728 had not. Eviction used 728. Remembering the submission at handoff and clearing that marker on reuse changed recorded growth from 1,451 to 1,298 MiB. This changes the books. It establishes no physical memory saving.

**Counterexample from independent review.** The GPU can still write to an upload destination after its last guard drops. Releasing and trimming a 4 MiB destination before submission left only its 4 MiB staging copy charged in the baseline. Using the handoff marker alone also missed the destination when trimmed after submission. Checking for any pending upload protected only the latter case. Associating the destination with the staging copy kept both charged across four orderings. Check the owning account as well as the total, including an upload submitted concurrently with release. A submission taken after a thread reads progress can carry a write to its destination.

### Predicting allocations

One Rust implementation of buffer selection, growth, return and trimming operated on actual buffers or a snapshot of capacities. The snapshot held no guards. With the same inputs the predictions matched 1,200 allocation and release transitions including 415 reuse hits. With real graphs the snapshot instead received demanded output sizes and planned last reads. Scratch remained an aggregate estimate. No node API changed.

On 271 requests, 2,026 node runs had comparable observed output capacity. A mismatch over 1 MiB counts in the last two columns.

| Output capacity rule | Exact | Low | High |
| --- | ---: | ---: | ---: |
| Current learned or starting rule | 1,299 | 80 | 359 |
| Logical declarations alone | 1,605 | 267 | 0 |
| Shared recycler rules | 1,881 | 53 | 47 |

The worst output underestimate grew from 66.6 to 74.8 MiB. For graph growth, subtract opening charges from the tracked high point before delivery. The current graph estimate fell short by over 1 MiB twice. A dry run predicting incremental growth from the opening pool did so 32 times with the original accounting and 12 times with the linked upload and earlier retirement trial. The current estimate missed twice in both replays. It omits the actual order and release times of internal allocations. The scheduler already discounts opening spare. Subtracting it again in a forecast would grant double credit. Keep this dry run diagnostic.

### Pressure and admission

The current high-water trim already handled an ordinary storage miss. At a simulated capacity with 16 MiB of spare, trimming the deficit before a fresh allocation also enabled packed sensor allocation, upload staging and readback. This did not resolve an optimistic device report, a retained reader, work awaiting retirement or a request larger than the available room. The trial read the device at fresh allocations. Measure the cost and handle simultaneous executors before considering production use.

With two warmed Merrill regional edits at seven simulated GPU limits and separate CPU accounting, five policies delivered matching artifact hashes in all 35 runs. Predicting live output capacities with the shared rules affected the initial reservation only. At 7,200 and 7,500 KiB above the opening balance before seeding spare it preserved a checkpoint, reducing 13 ticks to two. Both jobs still ran sequentially. Counting all spare and cached uploads as occupied led to 17 ticks in each case. No shortage occurred in this series. The host retained artifacts without allocating display textures.

**Admission threshold.** Repeated the comparison on the revised ledger. Hold both delivered artifacts and create both full-precision view textures after the jobs finish, under the same cap. With 14,500 KiB available above the initial balance the current estimate deferred one job by 613,196 bytes. The live-capacity forecast admitted both. The measured increase including both textures was 13,627,200 bytes in either run. At 13,800 KiB both rules deferred and at 15,200 KiB both admitted the pair. All nine runs across three policies produced the same artifact hashes and two textures. No retry occurred. The inputs were two working photos of the same original with the same edit. This deliberately chosen threshold demonstrates an admission decision, not its frequency.

**Checks and limits.** Independent review raised the upload case and prompted separate limits and verification of the original artifacts. With the linked upload trial, all 307 image hashes, cache decisions and 12,920 ordered launch records matched the conformance replay. The 120 edit requests compare launch counts only. The follow-up ledger passed 36 focused checks including the new probes. It retained the total across the four upload orderings but counted 4 MiB as in flight with no submission yet in the cancellation case. Verify attribution and the ordering of concurrent submission and release before adopting any change. These are instrumented Mac runs with synthetic limits. They do not establish latency, physical VRAM savings or the effect on retries in the [6 GB mixed-camera workload](#recheck-after-reducing-quattro-working-memory-2026-12-12).

**Direction after the first trials.** Resolve the upload and spare retirement contract first. Keep allocation policy in the GPU layer and test the same selection rules with real and simulated storage. Evaluate reclamation separately from prediction. A forecast would also have to cover remaining steps and prevent two jobs spending the same spare. Retain the existing node contract and shortage retry throughout.

### Queue order and recoverable storage

**Which submission owns an upload?** Keep the staging copy and destination charged while queued. A return or eviction can be recorded on the existing destination charge until a submission takes the copy. Reuse cancels the pending return. Once submitted, keep a released destination charged through the later of its carrying submission and its last use. Evicting an already idle buffer does not extend its lifetime through unrelated work.

The first linked trial passed six forced races between reading progress and releasing storage. It failed four of 18 checks by owner across queueing, submission and retirement. The destination moved to in-flight before submission. Deferring the transition passed those checks. Independent review prompted a second test. Pause between counting pending copies and submitting work, queue and release a 4 MiB upload on another executor, then wait only for the first executor's submission. Both an ordinary submission and a queue marker left 8 MiB charged after wgpu's buffer count returned to baseline. A later marker cleared the excess.

The simpler trial used the existing queue lock for two operations. Dropping the upload view queued the write and recorded both charges. Registering tracked work took every pending pair, removing the copy counter, ordering field and list partition. Filling the view stayed outside the lock. This cleared the 8 MiB excess. Without the lock, taking the entire list freed a later upload against an earlier submission. With the lock, both 4 MiB charges remained held until the next submission. Tests forced both orderings on the two paths.

**A reservation can outlive the upload.** Hold an unrelated later reservation open while the first submission carries an upload. Recording the latest reservation alongside the pending return kept 4 MiB charged in flight after the copy completed. With eviction this overstated total bytes. With return to spare the total was right and the owner was wrong. Using the carrying submission alone for returns and evictions already pending when the list drains passed 57 focused checks. Later guard drops still use the conservative progress bound.

**Can the next request use the space?** At an artificial cap equal to the tracked balance, try a matching 4 MiB allocation, an incompatible 2 MiB request, a fresh 512 KiB allocation and an exact table lookup where applicable. Compare the room reported to admission with actual allocation success. Across 23 directed cases, discounting all spare and cached uploads suggested room for 13 requests that failed. Discounting only idle spare left one such case and missed five successful requests. Three reused storage still awaiting submission or retirement. Two read the requested cached table, including one with another live reader. These are allocator probes. The scheduler does not admit individual allocations this way.

| State of a 4 MiB buffer | What worked at the cap |
| --- | --- |
| Returned with a pending write | Reuse for compatible storage in queue order |
| Returned and idle | Reuse or evict for a fresh allocation. The existing high-water trim covered 2 MiB but skipped 512 KiB below the recycling threshold |
| Held in the upload cache | Look up the same table without rebuilding it |

**Recovery order.** Return a 4 MiB queued upload and an idle 4 MiB buffer in both orders. Request 512 KiB of fresh storage. Trimming the deficit oldest first failed when it removed the queued buffer. Inventory fell by 4 MiB and the charge stayed. Rechecking the balance succeeded in both orders but sometimes discarded both buffers. A change in the global balance could also come from another executor.

Selecting idle storage for deficit recovery kept the queued buffer reusable in either order for 512 KiB. Repeat with a 2 MiB miss. The earlier high-water trim had already discarded the queued buffer when it was first. Applying the same idle preference at both trims preserved a 4 MiB buffer across both sizes and both orders. A follow-up request after lifting the cap confirmed reuse. The prototype examines individual charges under the recycler lock. It skips the usual release statistics in deficit recovery. The capacity-only simulation cannot make this choice. It would need to know which entries are idle.

**Evidence and limits.** The trial using the queue lock and draining all pending pairs passed 56 focused checks. This trial and the follow-up using the carrying submission each matched 307 image hashes, cache decisions and 12,920 ordered dispatch records across 271 requests. The 120 edit requests used launch counts. The existing rule underestimated graph growth by over 1 MiB on two requests in both runs. The incremental dry run did so on 12 and 13 respectively. One SD14 request changed sides of the threshold. These runs do not isolate the cause of that variation. These replays used the existing admission and trim policies. The forced cases above exercise the alternatives separately.

At the three warmed Merrill limits above, six variants of credit and recovery all made the same scheduling decisions with the existing estimator. Every run produced the same artifact hashes, two textures and no shortage. Switching the initial estimate to live capacities again widened only the middle case. Verification readback could still trigger a trim after the enforced cap was removed. No evidence here establishes a benefit to normal renders, driver reclamation, GUI queue lock cost or performance on discrete hardware.

**Proposed boundary.** The engine can answer two questions from the same allocation record. Does this request match storage it can use in queue order or an existing cached value? On a miss, which charges can eviction release now? Counting a known match separately from idle credit explained the 23 directed outcomes with idle recovery in hindsight. This does not predict a graph's sequence of requests. Count each physical allocation once, allow shared readers and reuse after return, and never count matched storage as simultaneously free.

**Next review.** Consider the upload accounting change independently. Require per-owner checks before submission, after submission and after completion, including cancellation, reuse and concurrent executors. Check GUI contention and writes carried by untracked submissions. Keep the current admission rule and retry until the same recovery choices can be tested with competing jobs and the mixed-camera workload.

### What limits the prediction?

**Keep two scorecards.** A node's output capacity is the sum of the capacities it returned and owns. A graph's measured growth is the increase from its opening balance to its peak before delivery. Opening spare, allocator policy, uploads still in flight and the timing of scratch allocations all affect the latter. Evaluate admission separately because it also discounts spare and budgets delivery.

**Where the 145 output misses came from.** Replayed the same 271 requests on Metal. At each node, start with its actual pool and replay the observed recyclable requests and returns through the Rust recycler. All 3,730 in-node large requests matched. Giving the earlier output-only simulation the actual pool at each node corrected 112 of 145 misses and introduced 12. Within a node, scratch can take an oversized buffer first, leaving the output to allocate exactly its declared length.

**Retention.** The planner kept every session hint alive even without a session. The recipe already adds selected checkpoints to its roots before traversal. In an isolated build using those roots alone, 28 earlier last reads matched 28 actual guard drops across 12 uncached DNG requests. Six peak estimates fell by 2.70 to 202.49 MiB. Scheduled DNG work uses a cache. This trial establishes no throughput benefit for it. Two tests assumed a session hint retained the sensor or adaptive fit without a cache. Paired trials varied the actual targets. Both failed with the hint rule and all 50 focused checks passed with the roots rule. The 60-byte fit and 12-byte levels still received their own release credit.

**Predicting the request sequence.** Detect a potential in-place rewrite from the declared ports and the last use of a fresh input. All 143 identified transfers reused their guard in these samples. Keep the runtime exclusivity check. For the history trial, replay the last matching node's large local allocations and returns using size, requested ports and rewrite eligibility. History starts empty per series and updates after each request. Preserve the node's existing scratch estimate for the graph comparison.

| Capacity prediction on 2,026 comparable node runs | Exact | More than 1 MiB low | More than 1 MiB high |
| --- | ---: | ---: | ---: |
| Original dry run with session hints | 1,881 | 53 | 47 |
| Actual roots, outputs only | 1,876 | 50 | 54 |
| Actual roots and rewrites | 1,873 | 49 | 58 |
| Actual roots and previous allocation patterns | 1,939 | 30 | 20 |
| Actual roots, rewrites and previous patterns | 1,948 | 27 | 16 |
| Actual roots and rewrites with the current run's internal requests supplied in hindsight | 2,021 | 0 | 0 |

Previous patterns and rewrites fixed 80 misses and introduced eight against the roots-only dry run. Scaling earlier scratch patterns to other sizes gave 1,935 exact and introduced 32 misses. The hindsight row uses information unavailable before execution. Of 2,585 executed nodes, 559 had no comparable measurement because forwarding an existing buffer suppresses learning.

**Graph sensitivity.** Substitute observed output capacities where available into the existing graph calculation, preserving logical release credit. On the roots replay mean absolute error fell from 123.11 to 117.37 MiB. The same two requests still exceeded the forecast by more than 1 MiB. Substituting observed per-node scratch too left seven underestimates. Even accurate node measurements omit overlap across owners. Adding the whole scratch estimate on top of returned scratch in the simulated pool could count it twice. Discard that approach.

The DP1 miss involved packed sensor data and staging. Carrying both charges through the next step covered the 21.37 MiB shortfall and raised 15 other estimates already above observed growth. The Quattro miss of 1.32 MiB involved a 768 KiB response table and its staging copy. The node learned 16 bytes of scratch. A blanket switch to scratch per declared output byte also increased mean graph error. Keep the sequence model diagnostic while investigating how the GPU layer can expose pending uploads and actual table misses.

### Would a global allocation pool simplify prediction?

The recycler already shares whole buffers across executors on a device. A suballocator could give each guard an aligned range of a larger buffer. An output would then have a predictable length. To predict growth, the engine would still need to know whether a compatible range is available, what else pins its backing buffer and when a whole block can be released.

**Metal feasibility.** In a small wgpu test, copy a known word between disjoint aligned ranges and read it back. Separate buffers passed all four cases. On the same buffer wgpu rejected a direct copy and a dispatch binding one range read-only and another read-write. Both tests using read-write bindings succeeded. The mixed-camera, extra Merrill and edit traces contained 216 distinct large source and destination pairs for direct copies across the three series. A single buffer would require changing those copies. Shader compatibility depends on declared binding modes. Guard mutability alone cannot establish it.

**Range simulation.** Replay the order and lifetime of the 3,738 recyclable requests at least 1 MiB across 271 renders. Compare whole buffers with 32-byte aligned best-fit ranges, merging adjacent free spans and releasing empty blocks. Grow by at least the block size. In the conservative trial keep buffers used together by a copy, dispatch or recorded kernel batch in separate blocks. This can exclude legal placements and uses future access information. The separate whole-buffer replay reproduced all observed capacities and creation counts under each fit rule.

| Storage policy | Mixed peak MiB | Extra Merrill peak MiB | Edit peak MiB | Buffers created |
| --- | ---: | ---: | ---: | ---: |
| Whole, up to 50% larger | 2,088 | 1,623 | 1,715 | 1,756 |
| Whole, up to 10% larger | 1,998 | 1,563 | 1,591 | 1,958 |
| Whole, exact size only | 1,998 | 1,563 | 1,589 | 2,121 |
| Ranges, 16 MiB minimum | 2,005 | 1,621 | 1,632 | 2,864 |
| Ranges, 64 MiB minimum | 2,046 | 1,909 | 1,712 | 2,045 |
| Ranges, 128 MiB minimum | 2,511 | 2,278 | 1,968 | 1,417 |

These peaks include retained spare or block slack and exclude evicted storage still awaiting retirement. Only whole buffers ran the photographic pipeline. In the 64 MiB trial, 658 block creations had enough total free bytes in eligible blocks, split across spans too small for the request. Relocating live buffers would introduce another source of copies and lifetime constraints.

**Measured whole-buffer alternatives.** Repeat all three series on Metal with the same roots and upload accounting trials. Change only how much larger than requested a recycled buffer may be. Track the full graph peak including charges awaiting retirement. The dry-run column compares forecast output capacity to actual returned capacity. The last column compares the existing graph estimator against measured growth, each run using its own prior observations.

| Allowed excess | Exact outputs from declarations alone | Exact outputs from dry run | Mixed peak MiB | Extra Merrill peak MiB | Edit peak MiB | Growth over 1 MiB above forecast |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 50% | 1,605 | 1,876 | 2,090 | 1,623 | 1,731 | 2 |
| 10% | 1,844 | 1,997 | 2,225 | 1,565 | 1,607 | 5 |
| 0% | 2,026 | 2,026 | 2,225 | 1,565 | 1,605 | 3 |

**Regression case for the next allocation trial.** On the native DP2 Quattro DNG render with the color editor enabled, the apply pass requested 224.46 MiB. It could reuse the map pass's 299.27 MiB in queue order. Both tighter limits allocated fresh storage while the evicted map buffer was still charged. The graph peak rose 134.91 MiB. Changes to the fit rule also change what the estimator learns. For one DP1s render, growth held at 194.35 MiB while the 10% limit lowered the forecast from 203.25 to 183.56 MiB.

**Checks and limits.** The three builds matched all 307 image hashes, cache decisions, launch counts and 12,920 ordered dispatch records where captured. Tighter fits changed submission counts. Exact fit used 147 fewer submissions and 10% used 104 fewer. These are instrumented runs. No latency comparison, discrete GPU measurement or concurrent admission result is implied. Independent review checked the paired retention tests, allocator simulation, shader constraints and comparison.

## When does an oversized buffer earn its keep?

**Research only.** Repeat the three Metal series above. Start by allowing 10% excess capacity over the requested bytes. Allow up to 50% excess for the smallest eligible candidate under four different conditions. Pending means a queued upload or work the ledger has yet to retire. Eviction means allocating fresh would trim the candidate from the spare queue. A shared scope starts when the active render count goes from zero to one.

| Condition for the wider fit | Large buffers created | Mixed peak MiB | Extra Merrill peak MiB | Edit peak MiB | Exact output forecasts of 2,026 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Always | 1,756 | 2,090 | 1,623 | 1,731 | 1,876 |
| Never | 1,958 | 2,225 | 1,565 | 1,607 | 1,997 |
| Pending | 1,905 | 2,090 | 1,565 | 1,607 | 1,904 |
| Eviction | 1,881 | 2,315 | 1,623 | 1,726 | 1,921 |
| Pending and eviction | 1,921 | 2,315 | 1,565 | 1,607 | 1,937 |
| Returned during the shared scope | 1,795 | 2,090 | 1,623 | 1,726 | 1,886 |

The dry run knows sizes and order. It treats unknown retirement as idle. All 94 exceptions for pending storage involved buffers returned during the current request. A more detailed opening snapshot alone cannot tell when those buffers will retire. All four variants had five graph growth underestimates over 1 MiB, versus two for the 50% rule. The 307 images, logical cache decisions and dispatch counts matched in every series. The 12,920 ordered dispatch records matched where captured.

**Why eviction failed.** A later DP2 Quattro step requested 224.46 MiB. Its best candidate was 247.43 MiB, slightly beyond 10%. A fresh allocation would evict an older 299.27 MiB filter buffer and leave that candidate in the queue. The older buffer remained charged. The entire new allocation added to the peak. At a synthetic limit equal to the opening balance, a 3 MiB request could reuse a pending 4 MiB buffer without a wait. Insisting on 10% failed with both queued and submitted work. An idle 4 MiB buffer could be released to make room.

**Delivering two views.** Warm two Merrill photos, seed two spare buffers and retain both edit results until converting both to display textures. Test 13,800, 14,500, 15,200 and 16,000 KiB above the initial balance. Both edits always rendered. With 3,830,400-byte spares the 50% rule lost one view at each lower limit. Even 3,150,000-byte spares fit the 10% rule and lost one view at the lowest limit. Each render only needed 2,872,800 bytes for that output. Both views and exact outputs used 13,627,200 bytes. Reusing the smaller spares added 554,400 bytes, exceeding the lowest limit by 50,400 bytes.

Switching the initial reservation to the dry run reduced concurrency in seven of 40 paired cases and recovered no views. In 48 additional controls, an unrelated open scope changed the shared-scope rule from two views to one at both lower limits with the larger spares. Exact fits delivered both views in all 16 of their controls. These artificial caps isolate the retained results and later delivery. They do not reproduce a field failure or guarantee exact fits would be safe throughout a graph.

**Checks against existing policy.** In the private build the 50% control passed all 22 storage tests, including four research probes. Every alternative tested in this group failed the randomized model's expected reuse at seed 1, step 12. The 10%, pending and combined rules also missed the asserted idle 3 MiB to 2 MiB reuse. Preserve the binding length and zeroing checks if the policy changes. Those misses stopped the test before readback.

### Discrete GPU allocation latency

**Compare on every policy change.** Use the same build and interleave policies on each Linux GPU. After a warm-up, run three repeats per policy, each series in a fresh process. Use 42 mixed renders and 120 edits of SD14, DP2 Quattro and Merrill. Check ordered requested sizes and clear flags, image hashes and dispatch counts. Measure each host separately. Use a new 50% control for the second build.

Each cell below gives the median total across the series, in milliseconds. Storage includes the CPU time to acquire buffers of at least 1 MiB, including recycling, trimming, creating a buffer and submitting clears where needed. Exclude uploads, staging and readback. Render includes waiting for GPU work and excludes image hashing. CPU work can overlap GPU work. Changes in storage time need not translate directly into changes in render time.

| GPU | Fit | Mixed storage | Mixed render | Edit storage | Edit render |
| --- | --- | ---: | ---: | ---: | ---: |
| RTX 3090 | 50% | 354.2 | 1,663 | 175.4 | 1,229 |
| RTX 3090 | 10% | 488.4 | 1,752 | 208.4 | 1,253 |
| RTX 3090 | Pending | 450.3 | 1,675 | 203.2 | 1,246 |
| RTX 3090 | Eviction | 430.2 | 1,631 | 195.0 | 1,236 |
| RTX 3090 | Both | 469.6 | 1,690 | 212.2 | 1,250 |
| RTX 3050 | 50% | 641.1 | 4,108 | 309.3 | 2,536 |
| RTX 3050 | 10% | 900.8 | 4,212 | 394.4 | 2,665 |
| RTX 3050 | Pending | 856.9 | 4,308 | 380.5 | 2,633 |
| RTX 3050 | Eviction | 874.1 | 4,236 | 367.2 | 2,633 |
| RTX 3050 | Both | 873.0 | 4,262 | 382.0 | 2,602 |
| RTX 3090 repeat | 50% | 341.8 | 1,579 | 175.1 | 1,231 |
| RTX 3090 repeat | Exact | 531.7 | 1,758 | 236.9 | 1,290 |
| RTX 3090 repeat | Shared scope | 421.7 | 1,664 | 196.9 | 1,249 |

The RTX 3090 mixed series made 841 large storage requests. Tightening the limit to 10% changed 119 hits to misses and ten misses to hits. The 32 lost hits of at least 128 MiB alone added 103 ms in paired calls at the median. Lookup took under 0.2 ms across the series. The maximum sampled photo cache after an edit fell from 1,522 to 1,277 MiB. This measures retained buffer capacity, distinct from total GPU memory or graph peak. Across the two 50% controls mixed render time varied by 84 ms, so compare within each run and treat small wall-time differences cautiously.

On the RTX 3050 the same 32 lost hits added 162 ms at the median. Mixed allocation totals ranged from 631 to 939 ms for the 50% control and 877 to 920 ms for 10%. For edits the ranges were 299 to 336 ms and 382 to 400 ms. The pending rule created 377 fresh large buffers on the RTX 3050 and 374 on the RTX 3090 in the mixed series. The fixed policies produced identical counts on both cards. Hardware and timing can affect which storage qualifies. All 84 measured and warm-up series passed the within-device comparisons. Independent review verified the comparisons, paired calls, cap failures and existing test outcomes. These are instrumented trials against a common experimental ledger. They establish neither a release comparison against main nor a physical VRAM peak.

**Next experiment for review.** Keep the current 50% limit. Separate the cost of retaining excess capacity through delivery from the benefit of avoiding a fresh allocation during execution. Test whether known output and view sizes can rule out an oversized idle buffer when it would prevent delivery. Include the smaller seed, pending uploads, native Quattro, and an unrelated open scope. Require both views under the directed caps, compare peak charges and repeat discrete GPU allocation and render timings before adopting a rule. Keep that choice in the engine.

## Can a photo that exports fresh still export after editing?

[Issue 7](https://github.com/hank-bond/foveonic/issues/7) reports a Linux Quadro T1000 4 GiB failing after editing a DP2 Merrill file. The 0.11.1 log shows a 235 MiB Color Editor map failure. The [later report on main](https://github.com/hank-bond/foveonic/issues/7#issuecomment-7797586054) shows a 176 MiB apply failure and 2,112 MiB used against a 2,410 MiB device budget. Only the earlier report includes settings. Its five recorded preview states all have the same recipe. The log does not tell us which scales ran.

**Existing test gap.** The [worker test](../../crates/foveonic-gui/src/rendering/worker/mod.rs) named `an_export_after_editing_makes_room_on_a_full_device` edits exposure in Quality, exports defaults and sets an engine charge limit relative to earlier measurements. The report used Speed previews, a full Quality JPEG and two adjusted Color Editor bands. On Merrill, Speed limits highlight donors, so a Quality export can need new stages starting early in processing even with identical sliders.

**Controlled replay.** Use the worker and batch with the reported effective settings and another full-size DP2 Merrill file, `blue-parking-sign.x3f`. Hold the displayed image during export. Start each case in a fresh process. Compare immediate export with complete Speed previews at quarter, half and native resolution, and a quarter to half to native sequence. Require no reported errors and compare decoded JPEG pixels by hash against the same photo exported fresh. Exclude deliberately changed recipes from pixel comparisons. Batch completion alone also counts failed photos.

**What the cap measures.** First supply only the scheduler budget. The default Vulkan resource threshold was disabled. On each machine all 19 cases completed, including one with Color Editor bypassed. On the refactor the tracked peak at the 2,410 MiB budget rose from 2,086 MiB fresh to 3,803 MiB after native preview. The large device allowed that work. Next enable the optional Vulkan check in an isolated build. Reject a creation if the selected heap's actual usage plus the new resource requirement reaches the simulated budget, using the backend's integer threshold. Verify the check ran. This models refusals under pressure. It cannot reproduce the T1000 driver's allocation behavior, the original photograph or the whole desktop. The tracked engine peak and the heap check measure different things.

**Initial controls.** On main at `9c8c8e90`, both the RTX 3050 and 3090 passed fresh export at simulated budgets of 2,410, 3,072 and 4,096 MiB. After a native Speed preview, both failed at the two lower budgets and passed at 4,096. At 2,410 the half-scale Speed path recovered on retry. A native Quality preview passed on the first attempt. Bypassing Color Editor still failed. Where the chromatic apply dispatch ran, it could reuse a larger buffer. These failures did not reproduce the exact 176 MiB apply refusal from the screenshot. Enabling the optional Vulkan check for every heap on the 3050 initially refused a 16-byte parameter on a separate heap even on fresh startup. Discard that trial. The comparisons above constrain only the large graphics heap.

**What stays live.** The [driver](../../crates/foveonic/src/render/driver.rs) takes the working photo guard before [admission](../../crates/foveonic/src/render/scheduler.rs) makes room for the first job. The [working set](../../crates/foveonic/src/render/working_set.rs) skips executing photos even when trimming optional checkpoints. After a refusal the scheduler takes a guard again before it trims for retry. This protects the earlier edit's checkpoints along with the working photo. Keeping completed work can help a retry. It cannot help if the missing space is held by checkpoints the retry will never read.

**Test realism.** Independent review identified that the worker helper leaves the selection unprotected. Simply omitting the retry guard could then evict the entire photo. Repeat with the [viewport's selection protection](../../crates/foveonic-gui/src/rendering/viewport_plan.rs) and keep the displayed result alive.

**Protected selection, 2026-12-20.** The same native Speed preview followed by a full Quality JPEG gave these results for `blue-parking-sign.x3f` on both the architecture working tree at `bebf33f3` on the RTX 3090 and main on the RTX 3050. Each case ran independently. All successful exports matched the fresh export's decoded pixels. The displayed image stayed live throughout each retry.

| Policy | 2,410 MiB | 2,200 MiB | Photo cache at retry planning at 2,410 MiB |
|---|---|---|---|
| Fresh export | Passed | Passed | No retry |
| Native preview then normal export | Failed | Failed | 11 entries, 1,858 MiB |
| Omit the retry guard alone | Failed | Failed | 4 entries, 733 MiB |
| Drop optional checkpoints on retry and stop adding new non-sensor checkpoints | Passed | Failed | 4 entries, 733 MiB |
| Also release edit restart inputs on retry | Passed | Passed | 1 sensor entry, 184 MiB |

The preview left 10 entries totaling 1,674 MiB. The first export attempt added work that the normal retry protected. On the RTX 3090, trimming optional checkpoints alone before starting export failed. Suppressing new checkpoints alone failed too. Applying both changes only on retry recovered all three DP2 Merrill photographs at 2,410 MiB, including `merrill-hazy-coast.x3f` and `rocks-and-tree-shadows.x3f`. Releasing restart inputs as well recovered all three, the quarter to half to native sequence and the 3,072 MiB native case. At 4,096 MiB the normal export completed without invoking the fallback. Independent review checked the two final matrices of 43 and 16 cases, including deliberate failures and altered recipes.

**Separate preview failure.** On both cards two successive native previews with different exposures at 2,410 MiB failed on the second preview. The device refused tone storage and then the display texture on retry. Exclude these cases even if export later succeeded. The experiment changed only export recovery.

**Follow-up.** The [contract trials](#a-memory-contract-across-real-uses) test the [sensor-only retention ceiling](../../docs/specs/render-scheduling.md#checkpoint-retention) for the job's existing single [out-of-memory retry](../../docs/specs/render-scheduling.md#gpu-out-of-memory). Keep the displayed result and live readers safe. Allow recomputing discarded work and check the cost of the next edit. The current retry specification assumes stored progress survives, so agree on this change before implementation. The probes used process-wide switches in isolated runs and do not establish the minimum that needs to be released. A real rule needs to cover preview delivery and respect other jobs and selections.

## A memory contract across real uses

Research on `6beae1da`, 2026-12-20. Follow the [contract discovery process](../../docs/architecture/principles.md#discover-a-contract-across-real-uses). The question is whether the same rules let a selected photo finish a preview, export and resume editing under pressure, keep current results visible and preserve useful work. Keep the healthy path fast. See [scheduling](../../docs/specs/render-scheduling.md#checkpoint-retention) for today's requirements. These alternatives are experiments.

### What each owner knows

| Use | Fact at the owner | Decision that can follow |
|---|---|---|
| Decoded samples, metadata and shared tables | [Sources and reservations](../../crates/foveonic/src/render/memory.rs) know which objects share storage. A table also has an exact lookup key. | Count storage once. A cache hit can avoid work even if another reader prevents eviction. |
| Patches, zoom, Before, scopes and delivery | The host knows what is still wanted and which results a reader actually holds. The [GUI inventory](../../crates/foveonic-gui/src/memory.rs) also tracks pending replies. | Maintain live views through replacement. A hidden current view can still be required during comparison. A cancelled reply can still own storage. |
| Nodes, aliases and scratch | [Traversal](../../crates/foveonic/src/render/execute.rs) has the required outputs, cached reads and remaining consumers. The buffer guard sees other physical readers. | Release the graph's handle at last read. Check exclusive access before overwriting. An accounting snapshot that clones a guard is itself a reader. |
| Checkpoints, selection and recovery | [Cache](../../crates/foveonic/src/interactive.rs) knows exact versions, restart inputs and sensor data. The [working set](../../crates/foveonic/src/render/working_set.rs) protects the photo. | Determine which values the job reads independently of what to keep for future jobs. Rebuild optional work when allowed. |
| Spare storage, writes and retirement | [Storage](../../crates/foveonic/src/gpu/storage.rs) knows capacities and compatibility. The [device ledger](../../crates/foveonic/src/gpu/attribution.rs) tracks charges and submitted work. | Distinguish queue-ordered reuse from bytes eviction can recover now. A pending upload can outlive its last application reader. |
| Prepared images, textures, readback and encoding | The consumer knows the next representation it will allocate. The [scheduler](../../crates/foveonic/src/render/scheduler.rs) sees a delivery estimate. | Check the overlap with live results through the last GPU allocation. The GUI and CLI encode in host completion. [Quick Look](../../crates/foveonic-quicklook/src/lib.rs) has a direct path. |

Candidate split for review. Let a resource identify **what storage is charged and where**. Let real handles and submitted work describe **who still needs it**. Let caches choose **which handles to keep for later**. Availability is a question about a particular request at a moment in time. Avoid a second writable list of owners or a flag claiming a buffer is free. Protect execution against concurrent mutation. A recovery decision can be made at a safe handoff without allowing general eviction during a running operation.

### Can the same storage satisfy two requests?

Extend the [queue experiments](#queue-order-and-recoverable-storage) on Metal. In each case keep the first result alive while requesting the second. Cross six starting states (idle, queued write, both orders of one each, two idle, another reader) with zero or 2 MiB headroom and two ordered sizes drawn from 0.5, 2, 3, 4 and 5 MiB. Each starting buffer is 4 MiB. Apply an artificial charge cap. The live trial favours idle storage for trimming and recovers idle bytes on a deficit. Of 300 pairs, 139 fit. No explicit wait was added between the requests.

| Prediction for the pair | Predicted fit but failed | Predicted failure but fit |
|---|---:|---:|
| Compare requested bytes with headroom plus all spare | 45 | 0 |
| Count only idle spare with headroom | 4 | 31 |
| Check both requests against the same starting inventory independently | 58 | 0 |
| Apply both in order to one copy of the inventory | 0 | 0 |

For example, a 3 MiB request can take an entire idle 4 MiB buffer. The apparent 1 MiB left over cannot serve a 512 KiB request. The copy holds capacity and idle state without cloning GPU handles. It shares the selection, high-water trim and deficit recovery rules with the allocator. The allocator probe also matched the 23 single requests, using the existing upload key comparison for exact table hits. The comparison assumes a known order and no competing allocations. It measures the prototype allocator under a charge cap. It supplies neither a graph's future scratch sequence nor a guarantee that the driver can place an allocation. Keep the [graph estimate comparison](#what-limits-the-prediction) separate.

### Would ranges simplify releasing checkpoints?

Replay the [range experiment](#would-a-global-allocation-pool-simplify-prediction) at 271 request boundaries. Group cached entries by storage identity. In a hypothetical sensor-only trim, remove the non-sensor entries of at least 1 MiB and check which backing blocks could become empty. Assume no other readers of the removed handles and ignore retirement. With a 64 MiB minimum, 173 snapshots had some discarded ranges sharing a block with a survivor. In 40 snapshots the trim emptied no block at all. With 16 MiB the counts were 113 and 30. One buffer per allocation had zero such cases. Free spans can still serve compatible requests. A texture or a readback allocation needs a different kind of storage. This simulation uses recorded flags and future binding conflicts. It favours keeping whole buffers for now.

### Can recovery preserve work without promising to cache it?

Use the [protected selection replay](#can-a-photo-that-exports-fresh-still-export-after-editing) with simulated Vulkan heap limits. Test three alternatives on the RTX 3090. Each limits newly selected checkpoints to sensor data for the retried render. Compare ten matched workflows per policy from 48 trials including fresh exports and additional controls. These include two successive exposures, a scale sequence and other DP2 originals. Require completed previews and a JPEG matching the fresh decoded pixels.

| Retry plan | Workflows completed | Planned stages on the second preview retry at 2,410 MiB |
|---|---:|---:|
| Existing behaviour | 2/10 | 1, then display failed |
| Remove non-sensor cache entries before resolving reads | 9/10 | 26 |
| Keep sensor data and the exact cached inputs needed by this traversal | 8/10 | 1 |
| Give the traversal those inputs and release the cache's extra handles | 9/10 | 1 |

The useful distinction is **read now versus keep afterwards**. The graph already finds its reads through `required_until`. With two exposures at 2,410 MiB, handing over the inputs took 186 preview submissions across the sequence compared with 345 when starting from sensor data. Creation attempts of at least 1 MiB took 59 and 72 ms respectively. Removing only unused execution handles while leaving cache ownership unchanged still failed. At 2,200 MiB both the early discard and the handoff finished the previews and the main export graph, then failed allocating 118,013,952 bytes for packed pixels. Keeping the exact inputs happened to fail earlier in the graph and recover through its retry. [Export encoding](../../crates/foveonic/src/export.rs) runs after the scheduler hands off the result. That later failure never reached the job retry.

On the RTX 3050, independently use the sensor-only selection already used in preparation. Start with one or two native Speed previews, export and request another exposure, at 2,410 and 2,200 MiB. Stock completed 0/4 sequences. Dropping optional entries and limiting new ones completed 2/4. Dropping restart inputs as well completed 4/4. All delivered JPEGs and all 11 available resumed image hashes matched their controls. The resumed edit made 32–52 large creation attempts costing 43–59 ms for the deeper retry under pressure versus five costing 9–10 ms at 4,096 MiB. Different budgets and instrumented single runs cannot isolate policy cost. The shallower retry can lose restart metadata when planning a new edit. Four retained entries at 2,410 MiB did not reliably predict success across runs.

### Does recovery extend through delivery?

On the RTX 3090 use four sequences on `blue-parking-sign.x3f` at each of 2,200, 2,410 and 4,096 MiB. Request a native preview, two successive native exposures, quarter to half to native, or half alone. Follow every sequence with a full Quality JPEG and a native Speed exposure of 0.6. Hold the latest preview until replacement. Check the preview scales and exposures, compare decoded JPEG pixels with fresh controls and read back the resumed image for comparison. This adds a phase the earlier ten workflows did not require.

The handoff trial now gives the graph its reads directly and lets the cache release non-sensor references afterwards. This removes the earlier intermediate pass that trimmed to exactly the needed inputs. A separate check compares the scheduler's existing [delivery estimate](../../crates/foveonic/src/render/driver.rs) with available room after successful rendering and before [host completion](../../crates/foveonic-gui/src/rendering/worker/host.rs). On a shortfall the probe removes optional checkpoints of the idle photo, then restart inputs as needed, and releases the reuse pool. It adds no explicit wait or additional retry.

| RTX 3090 experiment | 2,200 MiB | 2,410 MiB | 4,096 MiB |
|---|---:|---:|---:|
| Existing behaviour | 0/4 | 0/4 | 3/4 |
| Discard before resolving retry inputs | 2/4 | 4/4 | 3/4 |
| Hand off retry inputs | 2/4 | 3/4 | 3/4 |
| Check delivery alone | 0/4 | 1/4 | 4/4 |
| Hand off retry inputs and check delivery | 4/4 | 4/4 | 4/4 |

These are 60 deliberate workflows and three fresh controls. Every delivered JPEG matched the fresh control. Every resumed image captured matched the same exposure at 4,096 MiB. At 4,096 MiB the unmodified policy completed the JPEG after the quarter to half to native sequence but failed to allocate the next display texture. At that refusal it held 368,902,144 bytes for reuse. The 2,200 MiB packed encoding refusals had only 262,144 such bytes. No retried graph step followed. Both handoffs matter. The reservation assumes one full-precision texture and two uniforms. This JPEG happened to need two 118,013,952-byte allocations for encoding and readback. Other hosts, formats and comparisons can have different requirements. The check also released checkpoints on successful controls that may have needed only spare release or no action. It uses aggregate credit that the Metal trials challenged.

### Does handing over cached reads earn its cost?

Repeat with one build on both Linux cards. Give both alternatives the same delivery check. Run the four workflows at all three limits plus a fresh control at each limit, 39 trials per card. On **each** card the unchanged policy completed 3/12 workflows. Both alternatives completed 12/12. All successful JPEGs and resumed captures matched their controls. The 27 shared cases in the two RTX 3090 matrices repeated the same outcomes, refusal labels, planned stage counts, submissions and large creation counts.

The following totals cover the eight sequences at 2,200 and 2,410 MiB on each card through resumed display, excluding the diagnostic capture. Each policy had the same number of retries on a given card. Count creation attempts of at least 1 MiB including refusals.

| Device | Retry with delivery check | Submissions | Large creation attempts | CPU time creating resources |
|---|---|---:|---:|---:|
| RTX 3090 | Discard first | 6,083 | 1,456 | 1,275 ms |
| RTX 3090 | Hand over reads first | 5,080 | 1,286 | 1,131 ms |
| RTX 3050 | Discard first | 5,600 | 1,356 | 1,795 ms |
| RTX 3050 | Hand over reads first | 5,012 | 1,260 | 1,545 ms |

The handoff saved work in all eight lower-budget comparisons on the RTX 3090. On the RTX 3050 it saved work in the four sequences involving reduced previews. The other four tied on counts. Both alternatives took 1,982 submissions and 540 large creation attempts across the four 4,096 MiB workflows on each card. Neither retried there. Both still trimmed at delivery. These are single instrumented comparisons with a fixed order. Give more weight to the repeated changes in work than the exact timings. They do not establish an end-to-end speedup.

The first preview in the 2,410 MiB two-exposure handoff trial had identical tracked usage on both devices, 1,939,642,368 bytes including 262,144 kept for reuse. The device reading led to a 16,679,040-byte shortfall on the RTX 3050 and none on the RTX 3090. The RTX 3050 dropped one checkpoint. Only the RTX 3090 retried the next preview. This shows why the live device reading remains an input. The cause of the different usage reports was not measured.

### Can another caller use the same rules?

The [Navigator](../../crates/foveonic-gui/src/navigator.rs) was the separate case. On Metal, queue a 341 × 512 RGBA16Float tile made from the same photo. Set split and shared targets to the baseline with its frame visible. Registration of the very same texture changed its reported 1,396,736 bytes from CPU to GPU. The combined total stayed correct. Two original runs failed the split assertion. Clearing demand while the reply waited left the tile owned by its channel until drop. Clearing a displayed tile removed its inventory entry before the renderer freed its registration on the next frame. These observations do not establish a leak.

Two experiments moved the side decision to [staging](../../crates/foveonic-gui/src/display_image.rs). One used separate counters for CPU pixels and GPU textures in each queue. The other gave the texture queue a typed wrapper around the existing single counter and accepted the actual texture at creation. Each passed the three staging, identity and transition checks after correcting the probe's device teardown order. The Navigator queue holds only textures. The [browser](../../crates/foveonic-gui/src/browser/loader.rs) and [preview](../../crates/foveonic-gui/src/previews.rs) queues hold CPU pixels. Prefer one counter per homogeneous queue. Classification alone leaves the renderer retirement gap.

### What the trials suggest

On the RTX 3090 in the 2,410 MiB two-exposure sequence the traversal found ten matching cached handles on retry. Nine had zero consumers. Only `finish.base` had a reader. It could serve the one remaining operation while the cache kept 193,019,904 bytes of sensor data. Dropping the cache's extra reference left the reader intact. The next edit's retry retained 386,039,808 bytes across the existing and planned sensor versions. A sensor-only ceiling can still retain multiple allocations. Returning a buffer to the recycler can keep its entire capacity charged.

```text
requested outputs + exact matches
                ↓
         actual reads ───────────────→ execution holds these through last use
                ↓
   what to keep after this job ──────→ cache holds these independently
                ↓
   available storage for next use ───→ match, reclaim or allocate
                ↓
      delivery and replacement ──────→ keep the previous result until replaced
```

**Candidate for discussion.** Keep the existing typed ports, guards and cache identities. Let graph demand determine which cached values execution borrows. Apply retention separately to both existing entries and new publications. Let a single allocator decision consume compatible storage or recover idle capacity in both a forecast and a real allocation. Supply the next consumer's delivery requirements before relinquishing the job. Keep the host's visibility policy at the host. This calls for no new node declarations, purpose-specific recovery paths or globally mutable owner registry.

**Open decisions and checks.**

- The [current retry rule](../../docs/specs/render-scheduling.md#gpu-out-of-memory) expects stored progress to survive. Agree on how to preserve the reads that advance a retry while allowing other checkpoints to go. Preserve the retry reason. The probes used a retry bit that can also represent a failed submission. A failed submission invalidates its unproduced work.
- Compare a narrower delivery release with the probe. Check spare alone, include actual texture, encoding and readback demand, and measure the cost of consulting the device. Test cancellation, replacement, comparison, competing photos and an unrelated executor. Keep one retry and check any extra waits. The probes use temporary state around preparation and do not establish concurrency safety.
- Use the same selected roots in the forecast and execution. Today the forecast also extends every session hint and credits releases only for producers that run. Never grant credit for a cached input still held elsewhere. Recheck the existing cached-input tests, queued uploads, aliases and retirement before changing admission.
- Check whether the scheduler's [image cache](../../crates/foveonic/src/render/image_cache.rs) has any production writers before carrying it forward. The GUI's [hidden snapshots](../../crates/foveonic-gui/src/rendering/worker/presentation.rs) already retain images. Check API and specification obligations before removal.

These are research results. Independent review covered the source paths, trial matrices, hashes and counterexamples. The probes did not run on the reporter's T1000 or recreate its exact Color Editor failure. The caps simulate device refusals. Timing includes instrumentation and measures the creation call on the CPU, excluding diagnostic readback. Full release comparisons and a production implementation remain open.

## Ownership and retention under pressure

Research on `6beae1da`, 2026-12-20. The [earlier handoff](#a-memory-contract-across-real-uses) raised two questions. Which readers need a buffer now? Which results should the cache keep for later? Eviction and failure exposed a third question. **Did this particular write succeed?** Keep these answers separate before changing the allocator or fitting a predictor.

### Can a valid recipe identify a valid write?

Warm a 64 × 64 edit in the [scheduler fixture](../../crates/foveonic/src/render/scheduler_test.rs), evict its optional and restart checkpoints, and request the same edit again. Leave the sensor input intact. Make Metal report the first submission of each attempt as failed. Five checkpoints became one after eviction, then five again after both attempts failed. Changing exposure also left an extra entry. The existing failed-edit check never evicted the old entries.

[Cache commit](../../crates/foveonic/src/interactive.rs) remembers the generations the successful recipe planned. Cleanup after a failed submission accepts a new allocation under an old generation. With only one injected failure the first attempt needed 18 stages and its retry needed just one. The test reports failure at completion, so the GPU can actually run the commands. Equal bytes in this test cannot establish that a real aborted write is safe.

A trial recorded where the attempt started appending entries. On a failed submission it removed those additions. The two-failure cases kept only the earlier sensor input. A single failure reran the 18 stages and succeeded. This works while insertions append, sibling sorting stays within the new entries, and every removal updates the boundary. Compare that with marking new entries by attempt before committing to an implementation. Keep the successful recipe's pruning rule separate. Valid progress can survive an allocation refusal.

### What does a reader own?

- **Execution.** On Metal, 259 cache-aware requests and 12 DNG controls across 14 originals produced 307 matching image records. Traversal borrowed exact hits and took a handle only for a consumer or target. It took 323 of 1,211 matching handles. The 888 omitted handles had no readers in this traversal. The cache could still own the same storage. Checkpoints, operations, GPU activity, forced copies and all 12,920 traced dispatches matched. The 120 edit cases recorded aggregate activity only. The 888 hits lost their resource descriptions in the profile. Preserve the distinction between available and actually bound when reporting these.
- **Another reader.** During 120 edits with restricted retention, hold the preceding cache's real guards and read them back before and after each render. All 284 held handles kept the same bytes. This exercises a second reader across a handoff, without concurrent mutation.
- **Accounting.** Delay GUI inventories and pending claims after the worker and real readers release a quarter-size DP2 Merrill frame. Their strong handles alone kept 12,862,464 bytes of samples and 7,375,872 bytes of texture alive. A sample ID alone left a stale charge. A weak pointer to the allocation blocked Rust's `Arc::get_mut` even with one real reader. A weak pointer to a separate lifetime marker plus a weak texture handle tracked the remaining consumer correctly, kept `Arc::get_mut` available to a sole reader and counted zero after release. Scopes agreed in all four runs. This measures a deliberately delayed set of observations. The marker cost, concurrent observation, reuse across generations and other reservation totals remain open.

### What survives a change of job?

- Applying the memory restriction to every retry discarded four valid checkpoints in a failed edit without a shortage. Using the existing allocation failure reason passed all ten scheduler probes, including cancellation, replacement and mixed failures. Carrying pressure into a healthy replacement silently reduced five entries to one with identical delivered bytes. Keep the cause on the queued attempt.
- Editing the saved checkpoint selection to restrict a retry caused a panic when a smaller graph reused the same prefix. A former selected name was missing from the new graph. It also suppressed a non-sensor restart input when a healthy request repeated the same recipe after a restricted attempt. Filtering eligible outputs in the current graph left the saved selection intact and passed both probes.
- On Metal, render a reduced DP2 Merrill photo at one eighth, record an edit using the driver's commit operation and [refresh](../../crates/foveonic/src/render/reduced.rs) with immediate cancellation. The first cancellation cleared restart protection. The second cleared the remaining sensor designation. The cache still held 15,858,912 bytes throughout. Only finalising sensor data on success preserved both protections. Check cancellation after planning and partial work before adopting that change.
- A Quattro edit promoted a previously optional `crop.rgb` to a restart input. Trimming from the previous edit alone discarded it. The next edit ran 22 stages. Protecting the planned input as well reduced that to ten. Normal caching ran four. Over 120 edits, normal caching executed 785 stages. The two restart trials executed 1,251 and 1,239. Restricting new checkpoints to sensor data executed 2,299. All images matched.
- These restrictions apply during the handoff. They do not establish a ceiling after commit. In the revised restart trial, 32 of 120 inventories still included an entry outside the new sensor and restart sets. With sensor selection alone seven did. Every exception traced to the same allocation and generation protected on the preceding edit. In particular a change between whole and detail can change which sensor version is current. Decide what earlier images retain when committing the replacement.

### Which part matters on a discrete GPU?

Repeat the [four preview sequences](#does-recovery-extend-through-delivery) at 2,200, 2,410 and 4,096 MiB on each card. Count a success only when every requested preview, the JPEG, the next exposure and its diagnostic readback succeed. Keep the displayed preview through export. Check preview quality, scale and exposure. Compare decoded JPEG and resumed image hashes. The preview sequence had no pixel hashes.

The combined trial takes handles for consumed hits, then releases checkpoints outside the protected sensor inputs before admitting an allocation retry. During the retry it accepts new sensor checkpoints. Before host completion it checks the existing delivery estimate and, on a shortfall, trims optional entries, then restart inputs as needed, and releases spare buffers and cached uploads. It adds no wait or retry. The first run also tried a separate device reading that can trigger a spare release on its own. That completed 24/24 and still used the device safety margin.

| Policy | First 3090 | First 3050 | Revised 3090 | Revised 3050 |
|---|---:|---:|---:|---:|
| Current policy | 3/12 | 3/12 | 3/12 | 3/12 |
| Combined trial | 12/12 | 12/12 | 12/12 | 12/12 |
| Also hold matches without a consumer | 11/12 | 10/12 | 11/12 | 9/12 |
| Delay releasing existing entries until after admission | 12/12 | 11/12 | 12/12 | 10/12 |
| Request restart retention on retry | 10/12 | 9/12 | 8/12 | 6/12 |
| Release only spare buffers and cached uploads at delivery | 10/12 | 11/12 | 9/12 | 11/12 |

The second run reversed the order of variants, budgets and preview sequences. It also included the revised selection, rollback and cancellation probes. This checks whether the finding survives those changes. It cannot isolate the effect of order. All successful decoded JPEGs matched the fresh controls. Every available resumed image hash matched.

The delivery estimate allowed 236,028,032 bytes for a native result. The half-float preview actually requested 118,013,952 bytes for its texture. Export needed 118,013,952 bytes each for packing and readback. In five first-run preview deliveries the combined policy removed a checkpoint when the snapshot would have allowed the actual texture and uniforms if all spare buffers and unused uploads were immediately reclaimable. This observation concerns each snapshot in isolation. Keeping the checkpoint would change the next decision.

Compare the three 4,096 MiB sequences per card and round that both policies completed. Each group took 1,295 submissions and 352 resource creation attempts of at least 1 MiB. On the RTX 3090, CPU time inside creation calls went from 354 to 355 ms in the first round and 357 to 356 ms in the second. On the RTX 3050 it went from 437 to 465 ms and 425 to 435 ms. Check the 3050 again on the integrated path. At both lower limits the current policy completed no sequence, so total times there compare different work. At 4,096 MiB no graph retried. Releasing reusable storage alone at delivery sufficed there in both rounds.

These are simulated Vulkan budget refusals with real allocations. The trials do not reproduce the reporter's T1000 or establish a general delivery size. A first job can run over its estimate. Probe timing includes instrumentation and excludes the diagnostic capture. Neither the extra device reading nor the trimming order is a production recommendation.

### Proposed sequence for review

1. **Protect the validity of writes.** Start with the failing eviction test. Check both the retained allocations and the retry's work, including one failure followed by success. Cover earlier valid inputs, mixed failures and reduced preparation. Keep this separate from any change to recovery policy.
2. **Resolve reads and retention once per attempt.** Use graph demand for actual readers. Give [publication](../../crates/foveonic/src/interactive.rs) and [prediction](../../crates/foveonic/src/render/execute.rs) the same selected outputs. Today the forecast extends all session hints. Let guards protect real readers. Keep the photo protected without forcing every cached buffer to live. Preserve the normal edit's restart plan across a restricted attempt.
3. **Agree on pressure and delivery policy.** The [current recovery requirement](../../docs/specs/render-scheduling.md#gpu-out-of-memory) protects stored progress. Decide which entries a retry may release after taking its reads. Exercise the actual host allocation sequence, comparison, competing photos and [speculative jobs](../../docs/specs/render-scheduling.md#admission-and-width) that cannot evict. Then reconsider spare capacity and prediction with these lifetimes fixed.

The revised rollback and selection prototype passed 121 focused checks, including two new probes. The subsequent cancellation prototype passed three targeted cases, including the corrected healthy-repeat fixture with a non-sensor input. Independent review found the graph-prefix and restart cases and prompted checks of cancellation. Keep the test for a state transition even when its two images match. Warm a result, remove a previously valid dependency, fail or cancel the rebuild, then inspect both the retained state and the next successful request. No production changes or release comparisons in this tick.

## Checkpoint validity

First implementation after the [ownership trials](#ownership-and-retention-under-pressure). A second rollback prototype marked new entries individually. Both approaches passed the two-failure rebuild with identical and changed exposure. The marker required visiting every entry to clear the marks. The [cache](../../crates/foveonic/src/interactive.rs) instead keeps one count of settled entries. Removal adjusts that count. Tests must continue to cover eviction before a rebuild, reuse of an existing entry, sibling ordering and a new submission failure after valid interrupted work.

Moving both preparation paths to [one operation](../../crates/foveonic/src/render/reduced.rs) let the cache settle GPU writes in one place. Keeping only the committed sensor and restart sets still left 3,421,440 bytes of previously preferred optional inputs eligible for eviction after immediate cancellation. The cache now moves the last plan aside during preparation and restores it on cancellation, failure or incomplete retention. This keeps its recipe identities live until preparation finishes. It copies no image data.

The [rebuild regression](../../crates/foveonic/src/render/scheduler_test.rs) checks retained allocation identities before retry, dispatch count on retry and delivered bytes. The [refresh regression](../../crates/foveonic/src/render/driver_test.rs) checks cancellation before planning and after dispatch, then renders the original edit again. Both originally failed. Independent review exposed the additional trimming case and a fixture that simulated successful preparation without requesting any sensor output. The fixture now stores a real declared output.

**Verification.** Snapshot `61785c5c` on `6beae1da` passed 23 focused checks, formatting, workspace Clippy, the documentation checks and all 63 macOS change-gate jobs. The M1 Pro comparison with `main` at `9c8c8e90` used six trials and cached baseline measurements. Both workflows were within the harness thresholds for latency and peak memory. A warm Quality edit took 16.7 ms on both builds, with peak memory moving from 1,160.7 to 1,165.5 MiB. The two-photo cache workflow moved from 1,630.3 to 1,615.0 MiB. The 200% zoom took 15.9 ms longer, below its 20 ms floor. This compares the whole branch with main. Linux, Windows and the full release matrix were outside this check.

The rollback covers photo cache entries in attempts that reach finalization. Check abandoned public executions and cached GPU uploads separately if extending that guarantee. The normal scheduler explicitly finishes each attempt. Retention on allocation refusal and delivery policy remain unchanged.

## Which outputs actually stay live?

Isolated Metal trials on the checkpoint validity snapshot. Keep host requests, cache preferences and actual reads distinct. A host request needs its result at packaging. A checkpoint needs a cache entry. Both keep storage live through the last graph read. A session hint by itself guarantees neither.

### Where the forecast disagrees

The [artifact plan](../../crates/foveonic/src/render/artifacts.rs) adds selected checkpoints to the requested roots. The [forecast](../../crates/foveonic/src/render/execute.rs) also keeps every session hint. Compare three alternatives using the same learned costs within each request. Independent runs sometimes changed estimates even when the release totals matched.

- **Use the expanded roots alone.** This small change removes the extra hint rule. On a four-pixel alias with two readers and no cache, adding a session hint suppressed 48 bytes of release credit even though the last reader dropped those bytes. The same error on a DP2 Merrill at one eighth scale cost 2,872,800 bytes of credit each at LinearBrightness and PhotographicTone. Request final and detail.signal with Universal tone, brightness 0.2 and contrast 0.3. The alias had no later allocation to benefit. The Merrill initial peak stayed the same. This approach still makes a checkpoint a result to be returned.
- **Return only requested results.** Give publication and the forecast the same checkpoint IDs, alongside the real result IDs. Shortening the roots alone would introduce a new error. With ample room, schedule a Merrill edit, two DNG base requests and the same edit again, one at a time. The existing and revised rules gave identical release credits. Counting only requested results for the first DNG base would have credited two live 193,019,904-byte buffers and reduced the graph estimate by 277,042,570 bytes. The two DNG bases matched each other byte for byte, as did the two edits. This checks base images through the scheduler, before encoding.
- **Bind at graph start.** Passing the cache hit and demand lists through the temporary execution context lost the selection if the context was recreated between planning and graph start. The sibling eviction test caught this. Keeping preferences with the guarded photo and resolving actual hits, reads and checkpoint IDs when starting the traversal survived that handoff. Each subsequent step needs only the traversal's decision. The cache still owns version validity, preference order and eviction. A restricted attempt can narrow writes without editing the normal selection.

### What changed in the replay

The first split trial covered 259 requests with a cache, 12 direct DNG bases and 42 direct photographic requests without a cache. Separating results from checkpoint writes reduced traversal result IDs from 1,077 to 365. Traversals took 323 of 1,211 available cached handles. Borrowing descriptions for profiling kept the information lost in the [earlier trial](#what-does-a-reader-own). All 365 image records, checkpoint snapshots, operation decisions, GPU activity, forced copies and 12,920 recorded dispatches matched. The 120 edits and 42 additional direct requests recorded aggregate activity. Combined graph and cache bytes matched after retirement at all 7,699 node observations. Fewer handles alone saved no storage in these runs.

Within each traversal, compare the existing rule (requested results, actual selection and hints) with requested results plus the actual selection. Count a changed release when any node receives different credit. Peak excludes the separate delivery reservation.

| Workload | Requests | Changed release | Changed initial peak | Largest estimate decrease |
| --- | ---: | ---: | ---: | ---: |
| Ordinary cache use | 259 | 0 | 0 | 0 |
| Direct photographs without cache | 42 | 11 | 4 | 153 MiB |
| Direct DNG bases without cache | 12 | 12 | 6 | 202 MiB |
| Repeated edits with new writes limited to sensor outputs | 120 | 37 | 9 | 340 MiB |

The [scheduler](../../crates/foveonic/src/render/scheduler.rs) uses a working photo with a cache even for DNG. The direct controls bypass admission. Dropping all checkpoint IDs from the forecast after separating results would lower the initial estimate in 43 of the 259 ordinary requests, by up to 607 MiB. The current implementation avoids this error.

Limiting new writes kept all 120 images identical but increased executed stages from 785 to 2,254. In 48 requests the cache still held entries outside the current sensor set. All 13 distinct versions previously had sensor status. A filter on writes alone cannot impose a ceiling on older entries. Changing the forecast never moved it from above to below the observed growth in held and in-flight bytes in these trials. Both rules still fell short on three ordinary edit requests and two restricted ones. The window and admission treat spare storage differently. These comparisons do not establish safe width or physical memory savings.

### When an unused output changes eviction

Independent review found a case the replay missed. On the [two-output detail fixture](../../crates/foveonic/src/render/execute.rs), hint both outputs. Request root.rgb, then detail.signal alone, then an independent alias of their input for a detail edit. The third request leaves both previous outputs optional at equal priority. Trim one.

On the second request the current path passes the untouched RGB handle back through `Cache::put` when the node publishes the missing detail. Both entries appear equally recent, so the trim drops detail.signal. The graph-start trial leaves RGB at its true earlier use and the trim keeps detail.signal. The regression expecting the last requested output to survive failed on the existing rule and passed on the trial. This is an observable change to eviction order on a constructed graph. The owner agreed to refresh only demanded hits and new writes. Demanded hits still refresh at graph start, even if the render later stops before a GPU read.

Two other tests used a hint as a substitute for actual retention. Request the sensor alongside the calibrated image to keep it, and separately test the no-cache release of both sensor and levels. Start separate traversals with and without an explicit adaptive fit result to check its 60-byte lifetime. Changing a hint after graph start should have no effect.

**Verification.** Independent stress and review supplied the alias, direct Merrill and sibling cases. The first split trial passed 139 of 142 checks. Binding at graph start passed the sibling handoff and the two revised lifetime checks. The revised trial passed 114 cache, traversal and scheduler checks plus 28 driver and reduced-photo checks, sampling the long preview matrix at one eighth with the adaptive case. Its 120 edits matched original images, observed grids, operations and cache inventories. The deliberately stalled submission was excluded. Diagnostic field parity, the full revised matrix, restricted retries under device pressure and discrete GPU allocation timing remain for integration. These are isolated experiments. No production policy changed.

## Graph input binding

The [implementation](../../crates/foveonic/src/interactive.rs) keeps preference planning separate from binding. Policy considers the full recipe, including ancestors hidden behind a hit. Binding resolves actual demand once at graph start and takes handles only for reached hits. [Artifact collection](../../crates/foveonic/src/render/artifacts.rs) receives delivery roots alone. The traversal carries the selected IDs across steps, so publication, release estimates and copy explanations agree even when the scheduler recreates the execution context. The default retention policy and delivery reservation are unchanged.

On the previous renderer the [lifetime checks](../../crates/foveonic/src/render/execute.rs) reproduced all three failures from the trials. A hint hid the release of the sensor input and a 60-byte adaptive fit in graphs without a cache. Computing detail refreshed an unused RGB sibling and changed eviction order. Independent review also prompted the opposite checks. A selected alias or restart input stays charged without being requested for delivery. The stepped native test checks that a request for one image has one delivery root.

**Replay against the validity snapshot.** The integrated binding passed 143 focused tests on Metal, with the adaptive case at one eighth for the longer reduced-preview matrix. The deliberate driver stall was excluded. Across the same 313 requests as the trials, all 365 image records, 9,176 output observations of demand, grids and descriptions, checkpoint inventories, operation decisions, GPU activity, 30 forced copies and 12,920 recorded dispatches matched. Combined graph and cache bytes matched at all 7,699 post-retirement observations. The new sibling test exercises the intentional recency change outside this replay.

**Discrete GPU checks.** Repeat the [four preview sequences](#does-recovery-extend-through-delivery) twice at a simulated 4,096 MiB on Linux, reversing build order in round two. Both builds on both cards completed all JPEG exports. After quarter to half to native, both failed to allocate the 113 MiB display view when resuming the edit. Every other sequence completed. Preview settings, decoded JPEG hashes and available resumed-image hashes agreed. One additional native run per build and card at 2,410 MiB failed during export and again on resume. These are injected Vulkan limits. The existing shortage remains.

For the three successful sequences per card and round, each build made 1,295 submissions and 352 resource creation calls of at least 1 MiB through the resumed image, excluding diagnostic readback. CPU time in those calls moved from 357.3 to 357.5 ms and 352.1 to 353.1 ms on the RTX 3090. On the RTX 3050 it moved from 430.0 to 423.5 ms and 417.4 to 407.9 ms. Two instrumented rounds are a regression check only.

**Integration checks.** Independent review verified the fixes and replay results. Formatting, workspace Clippy, documentation checks and all 63 macOS change-gate jobs passed on snapshot `5c8787bb`. The six-trial M1 Pro comparison used cached measurements of main at `9c8c8e90`. Warm Quality edits took 16.7 ms on both builds and peak memory went from 1,160.7 to 1,165.0 MiB. Two-photo cache peak went from 1,630.3 to 1,617.0 MiB. Foreground 200% zoom went from 331.8 to 343.6 ms, below the harness's 20 ms regression threshold. This compares the whole branch with main. Windows and the full release matrix were outside this check.

## Recovery through delivery

Isolated experiments on the graph input binding snapshot. Keep one retry. Only an allocation refusal changes the retry's retention. At binding the traversal takes handles for its reads, then the cache releases its own entries outside the current and planned sensor sets and limits new checkpoints to planned sensor data for that attempt. A failed submission by itself does not trigger this restriction. The saved selection stays intact. These trials keep the admission estimator and its allowance for one full precision texture. Changing which checkpoints survive can still change the predicted graph peak.

### Does the next allocation fit?

A [Metal storage probe](../../crates/foveonic/src/gpu/storage.rs) limited additional tracked capacity to 16 MiB. Allocate and release one buffer into the recycler, wait for retirement, ask for 8 MiB of storage, then read back all 8 MiB. The device has the same free plus spare bytes in every case.

| Spare at the start | Capacity given to the 8 MiB request | Fresh 8 MiB readback |
|---|---:|---|
| 8 MiB | 8 MiB | Passed |
| 12 MiB | 12 MiB | Refused |
| 16 MiB | 8 MiB | Passed |

The recycler accepts a buffer up to 1.5 times the request. The 12 MiB match pins four extra MiB through readback. The 16 MiB buffer is too large to match and the recycler releases it when making a fresh allocation. Releasing spare before starting passed all three cases. This isolates the placement problem in the actual allocator with an injected capacity. It does not identify the cause of any particular export failure. A graph that can reuse storage and a texture or readback that needs a fresh allocation cannot always spend the same free plus spare total.

### Can a retry evict another photo?

On Metal, protect two native photos, edit noise on the second and inject one allocation refusal into speculative work on the first. The existing [retry](../../crates/foveonic/src/render/scheduler.rs) completed in two starts and removed the other photo's 2,872,800 bytes of preferred optional inputs. The existing 40 scheduler checks passed. This additional assertion failed. The prototype kept the speculative retry under its ordinary free-memory admission rule and skipped the general cache purge, the restricted checkpoint handoff and the new delivery trim for speculative work. It completed in two starts with all those bytes intact. All 41 checks passed. The deliberate driver abort was excluded on both runs. This covers one transient refusal. An occupied device can still refuse twice or defer a speculative job. Check retention after delivery separately.

### How much to release at delivery

Repeat the [preview sequences](#does-recovery-extend-through-delivery) on the two Linux GPUs with simulated Vulkan budgets of 2,200, 2,410 and 4,096 MiB. Keep the displayed image through export and require every preview, the JPEG, the resumed exposure and diagnostic readback. After successful graph execution check the GPU limit before the host consumes the result. For a shortfall after crediting spare, trim the completed photo's optional checkpoints, then restart inputs if allowed and necessary, and release spare and cached uploads. One alternative also releases spare when it alone pushes usage over the limit. There is no additional GPU wait.

| Completed sequences, first run | RTX 3090 | RTX 3050 |
|---|---:|---:|
| Current policy | 3/12 | 3/12 |
| Change retention only on an allocation retry | 8/12 | 10/12 |
| Also check the existing full precision estimate | 12/12 | 12/12 |
| Instead size the check for the consumer | 12/12 | 12/12 |
| Also release spare when it alone puts delivery over the limit | 12/12 | 12/12 |
| Same, protecting restart inputs during delivery | 12/12 | 12/12 |
| Same retry, release only spare and unused uploads at delivery | 10/12 | 12/12 |

The trial sized the last check for these particular operations. At native resolution the [driver](../../crates/foveonic/src/render/driver.rs) budgets 236,028,032 bytes. A single half precision view needs 118,014,080 including uniforms. The two large allocations for this JPEG, packing and readback, total 236,027,904 bytes before uniforms. The trial inferred the operation from the test case. A real caller must use the chosen representation and extent. A single inspection and a regular edit can have the same scheduler purpose. A graph can also return several artifacts from one root.

With the same release trigger, sizing for the consumer reduced checkpoint removals at delivery from 25 to 20 on the 3090 and 34 to 22 on the 3050. Releasing spare whenever it alone crossed the limit increased large allocation attempts in the eight lower budget cases from 1,285 to 1,310 and 1,296 to 1,326 respectively. No delivery in these ordinary workflows needed to remove a restart input. The allocation retry itself still dropped non-sensor entries after binding its reads.

At 4,096 MiB both stock runs failed to create the next 113 MiB texture after quarter, half, native and JPEG. Both held 368,902,144 bytes for reuse at refusal. Dropping spare and cached uploads alone at delivery sufficed at this budget. At 2,200 MiB that policy still failed twice in JPEG packing on the 3090. Every decoded JPEG and every available resumed image matched the corresponding control. This checks the requested preview settings and keeps the previous frame alive without hashing its pixels.

All three common successful 4,096 MiB cases together took 1,295 submissions and 352 creation attempts of at least 1 MiB per device and policy through the resumed view. Elapsed time inside those creation calls for stock and the consumer-sized check including resident spare was 354.5 and 356.8 ms on the 3090, 440.8 and 426.5 ms on the 3050. The median extra reading of the device bounds cost 11 and 13 microseconds respectively over 308 observations per device. Reversing the order of the ordinary cases, budgets and shared alternatives repeated the completion and removal counts. Those same creation totals went from 352.3 to 350.9 ms and 418.3 to 447.4 ms respectively. These are instrumented measurements, including reads in the control, with simulated budgets on larger cards. The 3050 timing varied in both directions and warrants a matched rerun before accepting a production change.

### Can the existing trim handle delivery?

The preceding experiment reached into a completed photo's cache, bypassing the scheduler's eviction order. A separate prototype on the 3090 used [the scheduler's existing trim](../../crates/foveonic/src/render/scheduler.rs) for the shortfall beyond spare. It included resident spare when deciding whether to release reusable storage. All three alternatives completed the 12 ordinary workflows. Counts include the entire sequence through resumed display, excluding diagnostic readback.

| Delivery limit and protection | Trim calls beyond spare | Whole working photos evicted by those trims | GPU submissions | Large creation attempts |
|---|---:|---:|---:|---:|
| Engine limit, preserve preferred inputs as at admission | 13 | 1 | 7,001 | 1,831 |
| Engine limit, allow preferred inputs to go as at the target | 13 | 1 | 7,076 | 1,855 |
| Reported budget, allow preferred inputs to go | 3 | 0 | 6,966 | 1,783 |

The admission variant fell short of the desired reduction on five calls, even though it met the ordinary target. Meeting that target does not establish that the next allocation fits. Both whole-photo evictions occurred in the half preview workflow at 2,410 MiB. The last alternative spent the safety margin during delivery, took an additional device reading and ignored any lower user ceiling in this check. This does not establish safety on a device that refuses allocations below its reported budget. The existing trimming order sufficed for the tested cases. There is no evidence here for a second per-photo eviction order or for routinely sacrificing protected restart inputs at delivery.

### When delivery skips graph execution

[Presentation](../../crates/foveonic-gui/src/rendering/worker/presentation.rs) can recompose retained images for a crop and allocate display textures in [host startup](../../crates/foveonic-gui/src/rendering/worker/host.rs). A check only at the end of a graph misses that path. Ordinary host completion also happens after the scheduler has settled the render attempt. A refusal during encoding or display can escape the retry.

A separate correctness probe on Metal requested a native Quality comparison of saturation.rgb against tone.rgb on the same Merrill original. Use the settings from the worker's comparison test with saturation 1.2. Change only the crop to [0.1, 0.1, 0.9, 0.9]. The first reply had both outputs. The second reported tone.rgb as the main image and no comparison. Startup passed both images to delivery with no input name. Delivery therefore took the last image as the main one. Supplying the retained second artifact's name for a comparison restored both roles at 2,508 × 3,764. A simpler prototype removed the input field from the job's startup state. Both delivery paths tested the request's comparison setting and took the name from the baseline artifact. This passed the new probe and the existing comparison test on Metal. The latter passed before either change too. These checks cover roles and dimensions. They do not establish pixel equality. Keep this as a separate regression for the GUI. An identical request coalesced without a new reply and timed out in the initial test. An initial Linux comparison setup selected an inactive saturation stage and was excluded.

### How far does recovery extend with a comparison held?

On the 3090, keep the active saturation comparison visible during the same JPEG export and resumed exposure. Each full precision texture asked for 236,027,904 bytes. Both the Linux and Metal crop probes reproduced the missing comparison. Separately, all 20 single-comparison trials below ran before an extra identical-request control timed out, making the overall Linux test command exit unsuccessfully.

| Policy | 4,096 MiB | 3,000 MiB | 2,700 MiB | 2,410 MiB | 2,200 MiB |
|---|---|---|---|---|---|
| Current | Passed | Resume failed | Export and resume failed | Export and resume failed | Export and resume failed |
| Handoff plus delivery check, each of the three variants | Passed | Passed | Passed | Passed | Resume failed |

These variants used the per-photo trial with the full precision allowance, consumer sizing and consumer sizing with resident spare respectively. The ordered trim trial covered ordinary previews only. The comparison itself succeeded in all 20 cases. At 2,200 MiB every variant exported correctly, then failed on the retried graph's 246,497,280-byte immutable column input tiles with no spare bytes. The failure precedes display. A larger delivery allowance alone cannot explain it. Inspect the live allocations at that step before deciding how to handle this limit. The retained comparison was held by the test consumer even after it requested the next view.

**Direction for review.** Use graph binding to protect current reads before releasing cache ownership on a demanded allocation retry. Keep speculative work subject to free memory throughout recovery. Reuse the scheduler's eviction order. Let the delivery operation supply what it will allocate, including reuse, and report a refusal before publishing a result. Keep retry decisions ahead of irreversible effects such as file publication. The tests do not establish a general threshold, guarantee that a preflight check will prevent failure, or cover all encoders. These are independently reviewed prototypes. No production policy changed.

## Can the graph skip checkpoints before starting?

The [binding](#graph-input-binding) supplies the live reads and a separate list of checkpoint IDs. The [forecast](../../crates/foveonic/src/render/execute.rs) already extends those outputs through the end of the graph. A smaller list lets the same forecast credit earlier last reads. An independent reader, an alias or a requested result can still keep the allocation live. GPU completion and actual buffer sizes still matter.

### What was live at the refusal?

Repeat the 2,200 MiB comparison sequence on the 3090 and record current owners when the device refuses an allocation. With the earlier retry handoff and delivery check, the last failure requested 235.1 MiB for [Column](../../crates/foveonic/src/nodes/color/reconstruction.rs) beyond the 2,002.4 MiB already charged. Its horizontal pass needs immutable tiled input alongside the output it smooths. The caller keeps the old comparison until replacement. Use the instantaneous owner report at refusal, since the peak measured during export describes different work.

| Owner | MiB already charged |
|---|---:|
| Two comparison textures | 450.2 |
| Tone and saturation image buffers | 351.6 |
| Two highlight outputs retained as sensor data | 368.2 |
| Banding input, noise tiles and Column output | 656.2 |
| Released storage still charged to submitted work | 176.3 |
| Total before the request | 2,002.4 |

The device reported 1,994.3 MiB in use. There was no idle spare. The device reading and tracked charges are distinct. A display texture is a separate allocation from its source samples. The [native Merrill recipe](../../crates/foveonic/src/render/recipes/merrill/technical.rs) marks the calibrated output at that point as sensor data. With highlight restoration active this is highlight.layers. [Speed limits highlight donors](../../crates/foveonic/src/render/recipes/merrill/native_layers.rs) and Quality does not. The [sampling key](../../crates/foveonic/src/nodes/sensor/highlight.rs) includes the resulting step. The handoff protected the earlier and the planned sensor versions together. The owner report aggregates by output, so the assignment to these two generations is inferred.

### What if we always skip checkpoints?

Use the same sequences, retaining only sensor outputs from the outset or bypassing the native cache entirely. Both sensor-only attempts at 2,200 MiB failed to resume after the comparison, with and without the delivery check. Both uncached native trials finished with no refusals. This proves feasibility with the original available. It does not isolate a single buffer's effect. Native sessions still own decoded samples. [Reduced sessions](../../crates/foveonic/src/render/reduced.rs) can need a reload if their pooled sensor inputs disappear.

At 4,096 MiB request two native Speed previews with exposure moving from 0 to 0.4. The second update took five GPU submissions on the current path, 153 retaining just sensor outputs, and 185 bypassing the native cache. These are counts between preview deliveries, not latency ratios. All three completed the JPEG and resumed edit with matching hashes.

### Let the forecast choose

On the same 3090 compare the delivery check with a decision after binding and before the first graph step. If reported usage less spare plus the estimate including delivery exceeds the engine's device limit, reduce the traversal's checkpoint list and recompute the estimate. Keep the graph's inputs and requested artifacts. Record the actual work on the next edit. The seven cases cover the comparison at 2,200, 2,410 and 4,096 MiB, two successive exposure previews at 2,410, 4,096 and 8,192 MiB and the quarter to half to native sequence at 4,096 MiB. Follow each with export and resume.

At 2,200 MiB keeping even the sensor writes failed. Allowing every native checkpoint to go completed the sequence without a refusal. The three lists fell from five, nine and eight selected outputs to zero. They did so starting with a fresh photo. There was no observed reduction in existing usage at those decisions. The revised estimates including prior usage were about 1,733, 2,626 and 2,354 MiB against a 1,944 MiB engine limit. All three graphs ran. Treat this forecast as a signal to reduce retention. It is too conservative here to reject a lone requested job.

At 4,096 MiB the exposure pair still took five submissions for its second preview. The export forecast triggered a reduction. Keeping the old entries and declining new non-sensor checkpoints left the resumed edit at five submissions. Releasing old non-sensor entries took 166 on resume. Releasing old sensor entries as well took 200. At 8,192 MiB no reduction triggered and all variants kept the five-submission resume. The first trial's per-photo removals occurred before final admission. A production change must respect the scheduler's existing eviction order, including deferred and speculative jobs, and use the user's limit.

### Skip new writes before evicting old ones

Repeat all seven cases twice, with and without the delivery check. On a forecast over the limit, skip all new native checkpoints and leave existing entries alone during planning. Keep required pooled sensor inputs for reduced sessions. All 14 runs completed without an allocation refusal. The JPEG and resumed image hashes matched the controls. The 2,200 MiB comparison succeeded even without the delivery check. At 4,096 MiB the exposure sequence resumed in five submissions even when export skipped every new checkpoint.

The forecast can give up reuse too early. At 2,410 MiB the second exposure preview took 185 submissions with this rule. Keeping only new sensor checkpoints took 153. With the delivery check alone it took five, with one allocation refusal during that update and another on resume. Try declining new writes before evicting old entries. Keep actual pressure handling and measure the next interactive edit as well as completion. These are simulated Vulkan limits on a 3090 with one demanded photo. They do not establish timing or behavior on a physical low-memory card.

## Interactive latency across memory budgets

What is worth keeping during editing? Measure the current policy against two ways to reduce **new** writes after graph binding when the device forecast exceeds the engine limit. One skips all new native checkpoints. The other keeps the [inputs where this edit restarts](../../crates/foveonic/src/interactive.rs). Both keep the sensor inputs required for reduced sessions. Both leave existing entries to ordinary eviction. These trials use the original retry and delivery paths on `5c8787bb`. They isolate retention from the earlier recovery experiments.

### Measured interactions

Use the [render worker](../../crates/foveonic-gui/src/rendering/worker/mod.rs) in release mode with Speed and the earlier Merrill recipe, starting at zero exposure on blue-parking-sign.x3f. Protect the visible selection and hold each old result until its replacement arrives. Time to the accepted worker reply. Wait for submitted work between discrete actions outside the reported times. During a drag, prime exposure once, send 76 changes 8 ms apart and count accepted replies in the first 600 ms. There is no wait between drag inputs. These are diagnostic worker measurements without screen presentation or scopes. Check requested path, exposure, quality and scale. No pixel comparison in this timing probe.

Vary the reported Vulkan budget and refuse allocations at that limit on the graphics heap. Run the edit, drag and switch cases at native scale. For multi-edit, add merrill-hazy-coast.x3f, rocks-and-tree-shadows.x3f and glossy-leaves-and-buds.x3f and measure the last of the four replies at half scale. Use fresh processes for each sequence. Repeat the shared 3090 cases in reverse policy order. The 40 shared cases agreed on completion and refusal counts. The first discarded harness run failed its teardown check because the measurement executor outlived the worker. Drop that executor before the worker.

### When the device refuses allocations

At 2,410 MiB the current policy failed the first native exposure update on both devices. The data below compare the two forecast responses. Ranges span the two RTX 3090 runs. The 3050 ran once. Repeated exposure is the median of updates two through eight. Multi-edit is the median of updates two through seven.

| Device and writes under pressure | First exposure (ms) | Repeated exposure (ms) | Replies during drag | Four-photo edit (ms) |
|---|---:|---:|---:|---:|
| RTX 3090, skip | 123–124 | 107–128 | 4 | 46–47 |
| RTX 3090, restart inputs | 28–29 | 3.7 | 75 | 19–20 |
| RTX 3050, skip | 356 | 355 | 1 | 99 |
| RTX 3050, restart inputs | 81 | 12 | 28 | 32 |

The first photo load selects inputs around detail by default. After exposure changes, the graph can keep just `tonal-ranges.input` and `tonal-ranges.guide` for the next update. The 3090 bound both on all seven repeats at 2,410 MiB. With no new writes it bound no checkpoints on those repeats. Rebuilding from scratch kept the next forecast high enough to skip every write again. This explains why skipping all checkpoints could finish the work yet feel slow throughout the drag.

- At 3,072 MiB both prototypes repeated exposure in about 19 ms on the 3050. Their first exposure took 401 ms skipping writes and 85 ms keeping restart inputs. The first exposure after two fine texture changes took 266 and 88 ms respectively. The current policy failed at the first fine texture change on both cards. The same sequence passed at 4,096 MiB.
- On the 3090 at 2,410 MiB, keeping restart inputs took about 8 ms alternating saturation and exposure before detail. The first exposure after detail took 38 ms. The 3050 took about 19 and 103 ms respectively.
- To isolate processing reuse, clear presentation history on each switch between the first two photos. With restart inputs, returning to the first photo at 3,072 MiB took about 6 ms on the 3090 and 14 ms on the 3050. At 2,410 MiB it took about 200 and 474 ms. The worker recorded seven source loads instead of two across the sequence. An ordinary selection can show an existing presentation. This probe measures the cost when the worker must render it again.
- At 2,048 MiB the 3090 recovered one refusal during four-photo setup in both runs with restart inputs. The current policy failed setup. All 13 half-scale drag cases across budgets and policies in the second sweep delivered 75 replies during motion. Testing only reduced previews would miss the native failure.

These timings describe two particular Linux GPUs under diagnostic instrumentation. A simulated budget does not reproduce a smaller card's bandwidth or driver. The results support keeping restart inputs ahead of optional writes. They do not establish a minimum card size or a policy for a restart set that cannot fit.

### When only the application target changes

On the 3090, leave the Vulkan driver and checkpoint policy unchanged. Set the normal worker memory preference before the first request. Confirm the scheduler's CPU and GPU targets at trim. All 35 sequences completed without an allocation refusal. The table shows one run per interaction and target. Alternate is the median of four changes between saturation and exposure before detail. Return is the median of three requests for the first photo with presentation history cleared.

| App target | Repeated exposure (ms) | Alternate (ms) | Native replies in 600 ms | Return (ms) | Four-photo edit (ms) |
|---|---:|---:|---:|---:|---:|
| Automatic | 7.1 | 6.1 | 74 | 2.6 | 12.5 |
| 4 GiB | 7.0 | 5.9 | 74 | 2.7 | 12.5 |
| 3 GiB | 7.0 | 8.7 | 40 | 208.9 | 15.1 |
| 2,410 MiB | 11.8 | 12.7 | 39 | 208.6 | 19.7 |
| 2 GiB | 12.0 | 12.8 | 39 | 214.5 | 29.7 |
| 1 GiB | 11.8 | 63.6 | 39 | 219.9 | 38.6 |
| 512 MiB | 11.7 | 61.7 | 38 | 223.6 | 30.7 |

At 3 GiB warm exposure alone hid a loss of drag feedback and three additional source loads during switches compared with 4 GiB. At 1 GiB repeated exposure still bound the two tonal inputs, but after switching to saturation, exposure had to start from highlight layers and a tonal guide. Those two exposure changes took about 107 and 105 ms. Half-scale drags delivered 75 replies at every target. A preference can exercise the cost of eviction while the physical card still has room for the transient peak.

### What a maintained comparison should catch

Defer permanent cases until the retention policy is reviewed. Then exercise the chosen behavior in the full performance suite. The [comparison runner](../../scripts/profiling/perf_compare.py) can already pass a memory target to a normal scenario. Compare builds at matched budgets on the same machine and inspect the change across budgets within each build. Choose a constrained budget that demonstrably changes reuse and another with room to retain inputs. Record the effective CPU and GPU targets, actual working grids, quality and geometry. Preserve current work assertions for warm cases with adequate memory. Verify the intended evictions and recomputation separately under pressure.

Measure first edits separately from repeats, drag progress during motion including zero replies separately from settlement, changing controls, returning to each photo and editing it, and time through the last photo of a group. Include both native and reduced requests. Keep refused allocations and incomplete cases visible. Verify the actual images outside timing. Use the production GUI path and repeated, alternating trials for regression decisions. Keep forced device failures separate from app preferences and identify which physical cards ran. These probes set no timing thresholds.

## Progressive checkpoint trials

How much of the next edit can the current graph afford to keep? Repeat the [interactive cases](#interactive-latency-across-memory-budgets) on the same revision. Leave pixel operations and node declarations alone. Change proposed writes after binding. The disposable scheduler uses the effective GPU limit less current non-spare use and the remaining estimates of already admitted jobs. It recomputes the candidate's reservation with its selected list, then runs ordinary admission. Do not change speculative jobs. A protected restart set can still exceed the forecast. Ordinary admission can reclaim, defer or run one demanded job alone.

### Four rules when the estimate exceeds available memory

| Rule | What the attempt selects |
|---|---|
| Restart | Keep the current edit's restart inputs and required reduced sensor data. The comparison control from the previous trial now also accounts for other jobs. |
| Ranked | Remove the lowest priority optional output and re-estimate. Stop at the first fit or at the restart set. |
| Levels | Try the restart set, then sensor data, then no new native checkpoints. Keep required reduced sensor data throughout. |
| Refill | Start with the restart set. When it fits, try adding each optional output in priority order. Keep additions that still fit. |

All four begin with the normal selection. The two incremental variants use the [existing priority order](../../crates/foveonic/src/interactive.rs). All preserve existing reads and rely on ordinary eviction for earlier entries. An attempted selection can include a cached hit or belong to a job later deferred. Check the actual inputs at the next bind to see what survived. The disposable changes used a separate attempt log. The normal diagnostic estimate still describes the original selection. A production design should produce the final estimate once for admission and diagnostics.

### First exposure versus repeated edits

At 3,072 MiB a fresh native preview forecast 2,775 MiB against 2,753 MiB available on the 3090 and 2,706 MiB on the 3050. Ranked dropped just `linear.edits`, bringing the forecast to 2,582 MiB. Refill reached the same nine selections. Both kept the tonal input and guide that the first exposure edit actually read. Restart and Levels kept three detail inputs instead.

| First sweep at 3,072 MiB | RTX 3090 first / repeat (ms) | RTX 3050 first / repeat (ms) |
|---|---:|---:|
| Restart | 35 / 7 | 98 / 20 |
| Ranked | 9 / 7 | 20 / 20 |
| Levels | 35 / 7 | 100 / 21 |
| Refill | 9 / 7 | 17 / 20 |

The first preview required one extra estimate for Ranked and eight for Refill. Across over-budget attempts with a nonempty selection, the median time spent selecting and recomputing was under 6 µs per policy on the 3090 and 15 µs on the 3050. This excludes the original estimate, scheduler inventory, device reading and logging. There is little reason to choose a policy on these timings.

Dropping restart inputs on a conservative forecast had a visible cost. At 3,072 MiB the first return to the second photo and subsequent edit took 112 and 85 ms with Levels on the 3090 versus 35 and 15 ms with Restart. The 3050 took 381 and 325 ms versus 86 and 65 ms. All four sequences loaded two originals. No new source load was required to lose the reusable work.

### Why the fourth photo can fail before its own decision

At 2,048 MiB on the 3090 the third half-scale photo had 452 MiB available. Restart, Ranked and Refill all forecast 433 MiB, with four, seven and eight selected entries respectively. Retaining a later output can leave the earlier peak unchanged. The extra retained memory matters when the next photo starts. With both incremental policies the fourth photo's 184 MiB sensor upload failed before its graph could choose any checkpoints. Restart reached the fourth graph, then recovered a later refusal. Levels completed without a refusal. A peak estimate that fits one graph does not describe what remains after delivery.

The [host](../../crates/foveonic-gui/src/rendering/worker/host.rs) calls [reduced preparation](../../crates/foveonic-gui/src/rendering/worker/processing.rs) before returning the render job. It normally answers a preparation error itself. That bypasses the [scheduler's allocation retry](../../crates/foveonic/src/render/scheduler.rs). Changing the fourth graph's selection cannot recover an earlier failure.

### Reversed order and application targets

A second 3090 sweep reversed the four experimental policies for the constrained exposure, drag and multi-edit cases and added the current build as a control. At 3,072 MiB the first exposure again took 9 ms with Ranked and Refill and 34 ms with Restart and Levels. The current build failed on the first detail change. At 2,048 MiB the same two incremental policies failed loading the fourth photo. All five policies delivered 75 half-scale replies during a 600 ms drag. At native scale Restart delivered 75, both incremental rules delivered 49 and the current build failed before motion. Levels delivered 75 after a 125 ms priming edit. Restart took 32 ms to prime.

Separately set the app target on the 3090 without limiting Vulkan. All 30 edit and group cases completed. At 1 GiB the Levels rule cost 131 ms per repeated exposure change. The other three prototypes took about 11 ms. At 2 GiB the current build needed 10 ms for the first exposure, 12 ms for repeats and 30 ms for a repeated group edit. Restart took 28, 7 and 19 ms. Ranked took 37, 5 and 21 ms. Declining retention can slow one part of the workflow and speed up another. Keep both first and sustained work in the eventual comparison.

### Competing work

The first sweep submitted a new JPEG export of the second photo alongside a native drag on the first. The 3050 scheduler admitted no export before any drag ended. To exercise interruption on the 3090, begin the drag after observing an export step submit GPU work. Count later export steps that changed the job's last submission. An export is exclusive, so this checks interleaving. The four-photo case checks concurrent admission.

All 13 experimental cases completed both requests with matching final edited image and decoded JPEG hashes. In each case the count grew from one to between two and ten by the final accepted reply. The export was still running and subsequently finished. The four policies delivered 66–70 replies at 2,410 MiB. Ranked and Refill each recovered an allocation refusal. The current build failed its priming edit at this limit before export started. It completed at 3,072, 4,096 and 8,192 MiB. These timings include diagnostic logging and do not establish small performance differences.

### A retry for working-photo preparation

Route an allocation refusal during the lone demanded job's startup to the existing scheduler retry with no new photo key. Compare leaving startup alone, releasing reusable storage and waiting for retirement before retry, and using the scheduler's ordinary out-of-memory eviction and retirement before retry. The latter two also permit normal trimming between ticks. They share one retry with graph execution. Reuse the same four photos at half scale and request seven exposure updates after initial delivery.

The 3050 exposed a reversal. At 2,048 MiB Ranked retained four selections on the third photo and reached a later recoverable allocation refusal. At 2,200 MiB it could keep all ten selections, but the fourth source upload then failed. This was repeatable across the three startup treatments until recovery took effect. At both 1,940 and 2,200 MiB all three tested retention rules failed without a preparation retry and failed again when explicitly clearing only spare storage. The scheduler's normal eviction recovered every case with five source loads instead of four. The extra decode is a real cost.

On the 3090 at 2,048 MiB, the scheduler eviction recovered both fourth-photo failures with five total loads. At 2,200 MiB it recovered all three policies. Clearing spare storage and waiting failed each time the initial upload had been refused. At 1,940 MiB the device refused 96,509,952 bytes for packed sensor codes. Both retry strategies then reported [staging an upload failed](../../crates/foveonic/src/gpu.rs), which did not classify as a second allocation refusal. That result cannot establish the minimum working set. Trace the staging allocation and error after the first refusal before drawing that conclusion.

The recovery test covers a cold missing photo. A refresh of an existing reduced photo also consumes a refresh flag on startup. Before generalizing, test two failed refresh attempts, cancellation and a superseding request. Verify that the retry budget stays bounded, an old result cannot satisfy a changed request and earlier valid inputs remain available. The startup trial passes no photo key to the retry. It does not prove that omission safe for refresh.

### Evidence and direction for review

The two first sweeps completed 81 of 83 and 61 of 61 sequences. The second 3090 sweep completed 98 of 107. Stressing preparation recovery completed 9 of 28 on the 3090 and 16 of 28 on the 3050, including controls with recovery disabled. Failed cases returned errors. All 307 diagnostic sequences ran without a harness timeout. The requested final captures from completed cases agreed by workflow and photo across cards and policies, including all four final images for each successful recovery sequence. Capture followed the seven edits. It did not verify the initial recovered frame or every intermediate update. An independent review of the first trial identified the need to enforce active export work, separate application from device budgets, and distinguish processing reuse from source loads. Timing is exploratory. Repeat cleanly on the selected implementation before assessing regressions.

**Direction tested below.** Try the existing priority order with a restart floor for ordinary forecasts. Dropping optional entries one at a time paid for itself on the first edit. Adding them back individually showed no consistent advantage. Let an actual shortage trigger the scheduler's existing eviction order and bounded retry. The fourth-photo result shows why preparation must participate in memory management even before its editable graph exists. [The next trial](#making-room-for-reduced-preparation) compares making room before reduced preparation with recovery after refusal. Keep the [permanent comparisons](#what-a-maintained-comparison-should-catch) deferred. No production code or maintained cases changed in this trial.

## Making room for reduced preparation

Continue the [progressive trials](#progressive-checkpoint-trials) at 5c8787bb. Compare Ranked with one startup retry against the same policy with a memory check after decoding and before preparing a missing reduced photo. The scheduler can now see the size of the upload while the host still has the original. No photo is running alongside this work. Use the four visible Merrill photos at half scale with simulated Vulkan limits. Capture the first four delivered images in one run and the results after seven exposure changes in a separate run.

### What failed at 1,940 MiB

The [upload](../../crates/foveonic/src/gpu/context.rs) needs packed codes, a staging copy and widened samples. For these originals the three allocations are 96,509,952, 96,509,952 and 193,019,904 bytes. Their combined 368 MiB estimates that burst alone. It excludes subsequent sensor processing and the editable graph.

On both initial 3090 controls the fourth photo allocated the packed buffer. The simulated limit refused the staging copy inside `Queue::write_buffer_with`. The device-lost callback reported out of memory. After eviction the retry received no staging view, with no new Vulkan refusal or validation or internal error. The final error obscured the first failure. A lost device cannot benefit from retrying an allocation on that device. Preserve the first error in diagnostics and check device health before a retry.

### What the first check bought

Compare the 368 MiB burst against the scheduler's live GPU limit with its normal margin. Try counting spare storage toward the trigger as well. In both cases ask for the shortfall calculated without spare, then release spare and await retirement. Both rules triggered on the same starts in the initial 52 cases. At 1,940 MiB on the 3090 both avoided device loss. The widened buffer still failed to allocate, but that refusal allowed a retry. At 2,048 MiB on the 3050 the refusal came later in the color editor. All 24 constrained runs with a check at 1,940, 2,048 and 2,200 MiB still experienced a refusal. Twenty needed a fifth source load. The 50 completed sequences each returned matching hashes for all four images by phase, including the recovered first frames.

The [ordinary admission trim](../../crates/foveonic/src/render/memory.rs) protects an optional set of inputs to tone edits on each visible photo below the steady target. That makes sense when admitting another job would only improve concurrency. Here a single requested job needed room to start. Waiting for work to retire did not make that input eligible. The [shortage trim](../../crates/foveonic/src/render/scheduler.rs) can release it while still keeping the protected restart inputs and required sensor data.

### How much to release before the upload

Independent review identified a stale identity risk in putting the decoded source back on the queue. The follow-ups return immediately to the same start after making room. No queued job holds a decoded photo across ticks. Compare three rules with the same admission check and retry.

- **Ordinary** uses only the existing admission trim.
- **Escalate** checks the device again after that trim. If the burst still exceeds the limit, apply the normal shortage trim to everything eligible.
- **Targeted** sets the temporary GPU limit for eviction to the bytes currently held in the inventory minus the shortfall. This permits evicting optional inputs on visible photos in the same order, stopping once enough is released.

At 1,940, 2,048 and 2,200 MiB, Escalate and Targeted each completed both phases on both devices with four loads and no refusals. With Ordinary the initial group took 675–685 ms on the 3090 in the follow-up with edits, including a fifth load. It took 580–597 ms with Targeted. At 3,072 MiB neither alternative triggered. All four first exposure edits started at the tonal inputs on both devices.

At 2,410 MiB the ordinary path already worked. Early eviction carried a cost. Count the tonal input and guide only at actual admission, excluding repeated binds for deferred attempts. Timings are for the first exposure change across all four photos. Evictions count optional entries in the protected group during initial loading, including multiple entries per photo.

| Rule at 2,410 MiB | Entries evicted, 3090 / 3050 | Photos reading tonal inputs, both cards | First edit in ms, 3090 / 3050 |
|---|---:|---:|---:|
| Ordinary | 0 / 0 | 3 | 37 / 65 |
| Escalate | 18 / 18 | 1 | 64 / 115 |
| Targeted | 3 / 5 | 2 | 36 / 80 |

At 2,540 MiB on the 3090 counting spare triggered a trim that ignoring it avoided. Neither variant had a refusal. Both used the tonal inputs for three of four photos. There is no demonstrated benefit to changing the scheduler's accounting for spare here.

### How much margin matters?

A final variant still triggered ordinary admission at the engine limit. It allowed extra eviction of protected optional entries only for a shortfall against the raw device budget, and then only for that smaller amount. This leaves more reusable work at 2,410 MiB. It proved unreliable at tighter limits.

On the 3090 at 1,940 MiB the fourth upload appeared short by 55 MiB against the raw budget. Eviction removed 88 MiB from the inventory. The live non-spare reading fell by only 30 MiB after the wait. The widened buffer was refused. At 2,048 MiB the upload fit but a later guide allocation failed. These are distinct reasons to preserve headroom. An inventory reduction can exceed the change reported by the driver, and the upload estimate covers only part of the work.

On the 3050 the raw-budget rule failed at 1,940 and 2,200 MiB in both phases. The display could not allocate a 29 MiB floating image view. This is a host delivery failure after processing. A successful graph can still leave the user without a picture.

### Does the retry limit survive refresh?

Start one photo at one-eighth scale. Request a quarter-scale preview with a changed exposure. Fail the packed-code buffer creation before calling the driver, so device loss cannot confuse a retry count. Compare no startup recovery with routing the failure to the scheduler, then change when the host clears its refresh flag.

[The host](../../crates/foveonic-gui/src/rendering/worker/host.rs) takes the flag before calling [ready_reduced](../../crates/foveonic-gui/src/rendering/worker/processing.rs). When the source arrives after a wait, the existing photo looks ready again. Its graph asks for the original again. Even without a refusal this produced two resubmissions. With the new startup retry each resubmission also reset the retry count. Four forced failures produced ten resubmissions and six loads before success on the 3090. This repeated recovery is a defect in the prototype. The current path without startup recovery reported the first failure.

Keeping the flag through waits and errors until readiness reduced this to one resubmission. One refusal recovered with a matching quarter-scale capture. With two or four refusals armed, the second attempt returned an error. The test covers this refresh path. It does not prove a single retry across every transition between host and scheduler.

On the 3090, after two refusals, ask for a new exposure at the old one-eighth scale. With the flag kept until readiness, the worker read the saved detail inputs and stayed at three loads. With the flag consumed early, it had proceeded to the finer grid and needed a fifth load to return. Both captures matched a clean run that skipped the refresh. This tests keeping usable inputs after failure, independently of the displayed frame.

On both GPUs, force a refusal for the first allocation over 64 KiB after admission. It was the camera clipping flags. With no earlier fault the graph retried successfully. After a packed-code refusal had spent the retry, the scheduler reported the graph failure without another retry.

Separately pause the first packed-code refusal. Replace the exposure request immediately, or remove it and submit another after 200 ms. Record the request ID, outcome, whether the coordinator still wants that exact request and whether it accepted a frame. A failed reply alone cannot distinguish a current error from an obsolete one. With the refresh flag kept and startup recovery enabled, both sequences delivered the current replacement with matching pixels on both GPUs, even with a second refusal armed. Removal cancelled the original without retry. Immediate replacement could still schedule a retry of the old request before the new work took over. The new request had its own retry. The earlier controls that stopped at any failure could not establish the outcome of the replacement.

### What to carry into review

Across 232 four-photo sequences, 224 completed. Four retry-only runs lost the device and four raw-budget runs failed delivery. All completed sequences matched the four image hashes for their phase. Targeted completed all 44 of its runs with four loads and no refusal. Escalate did the same in 28 runs but discarded more useful work. Separately, 78 refresh and interruption trials included 22 error outcomes with injected faults. No harness timed out. These are instrumented headless worker trials on physical RTX 3090 and 3050 cards with simulated budget limits. They establish neither a minimum supported VRAM size nor release timings.

**Proposal for review.** Keep the ordinary trim for optional concurrency. When a demanded job runs alone, let the existing eviction order cover the measured shortfall including the normal safety margin. Keep decoded data in hand while making room. Preserve refresh intent through source waits, stop on device loss and share one recovery attempt across preparation and execution. The upload check was tested on cold reduced starts. Existing-photo refresh used separate injected faults. The [next trial](#delivery-and-interruption-at-the-memory-boundary) covers shared sources, interruption and delivery. Retain the [full-suite comparison plan](#what-a-maintained-comparison-should-catch) for implementation. This trial changed no production code or maintained tests.

## Delivery and interruption at the memory boundary

Continue the [reduced preparation trial](#making-room-for-reduced-preparation) on the same snapshot. Run the GUI worker headless on the RTX 3090 and 3050. Trace actual admissions, packed uploads, texture allocations and reply acceptance. Hash both final display textures for a comparison, excluding row padding, against fresh controls. Hashing follows delivery. For falling budgets restore headroom before readback. These trials exercise a simulated Vulkan limit on larger devices. They do not establish a hardware minimum, release timing or what a user saw on screen.

### The host knows which views it needs

[The graph](../../crates/foveonic/src/render/driver.rs) allows for one full-precision view. [The GUI](../../crates/foveonic-gui/src/rendering/worker/host.rs) chooses which textures to create. The first two requests on the same native 3,136 × 4,704 grid both had an allowance of 236,028,032 bytes. The actual textures and their two uniforms per view cost different amounts.

| Display | Textures created | Logical bytes with uniforms |
|---|---:|---:|
| Photograph alone | One half-precision view | 118,014,080 |
| Saturation and its input | Two full-precision views | 472,056,064 |
| Crop that pair to 2,508 × 3,764 from retained pixels | Two full-precision views | 302,083,840 |

The crop ran no photographic dispatches. The existing role assignment took only `tone.rgb` as the main image and delivered no comparison. Taking the baseline name from the retained pair restored both `saturation.rgb` and `tone.rgb`. Both final texture hashes matched a fresh cropped pair. The estimate alone would have missed this bug. It counted two textures even when delivery created one.

Independent review caught two setup issues. Exclude the first single-photo sweep with no active identity cache and an assertion that the alias `final` had to be an artifact name. Enable the identity cache and compare returned file identities directly. Separately, the first Speed probes set the request quality but left the settings at Quality. [The GUI](../../crates/foveonic-gui/src/rendering/view_images.rs) sets both. Processing uses the request, while [reuse](../../crates/foveonic-gui/src/rendering/matching.rs) also compares the settings. On the 3090 at 2,200 MiB the inconsistent crop dispatched one photographic operation. The matched crop dispatched zero and produced the same pixels. At 1,800 MiB the inconsistent crop failed in the graph. This demonstrates a conflicting pair of inputs in the harness. It does not show the normal GUI creates that disagreement.

### What changes when the budget falls

With a constant limit from 2,200 to 4,096 MiB the initial 64 paired single-photo sequences completed with no refusals or trims. Earlier choices had already reduced retention. Start instead at 4,096 MiB and lower the budget just before the next request. Keep the previous frame held. Use the existing eviction order and [Targeted](#how-much-to-release-before-the-upload) for the shortfall. Inventory reductions below describe ownership changes, not necessarily bytes already returned to the driver.

- **Shared original.** Render native, then one eighth, then one half with exposure changes. With headroom there was one decode and three packed uploads. On refresh [ready_reduced](../../crates/foveonic-gui/src/rendering/worker/processing.rs) could still discover the shared original after the earlier memory decision. At 1,800 and 2,048 MiB on both GPUs this led to a refused widened buffer and a second load. Obtaining the source before deciding how much space to request kept all four runs to one load without refusal. The half-scale textures matched the cold control.
- **Retained comparison.** At 1,800 MiB both cards refused the first cropped texture without a delivery check or retry. Checking before allocation reduced inventory by about 548 MiB and both images matched. At 2,048 and 2,200 MiB the same check released about 313 MiB even though the unchecked requests succeeded.
- **Lone frame.** With the GUI's matching quality fields on the 3090, the 1,800 and 2,048 MiB crop failed during delivery without either protection. Both completed with the check. The first Speed probes that reran the graph do not qualify as this control.

### Does the same retry cover display?

Inject a refusal before one texture creation. Test the single half-scale display, the cropped lone image, the second texture of the original comparison and the second texture of the cropped comparison. On the 3090 with matching quality fields every control without delivery recovery failed. With recovery each ended with one load and the expected final texture hashes. The retries used retained pixels with zero additional photographic dispatches. The first texture of the pair was created again if the second failed. Only the final cropped pair was hashed. A second texture refusal stopped the request, as did a packed-code refusal followed by a texture refusal. Keep one retry across the request.

Compare the lone crop and retained pair on the 3090 after dropping from 4,096 MiB to 2,410, 2,200, 2,048, 1,900, 1,800 or 1,670 MiB. Vary only delivery protection. Keep the source upload check in all runs. Exclude an earlier sweep where two labels did not activate the intended behavior. Verify the active options in each of the 48 corrected runs.

| Delivery protection | Correct final views out of 12 requests | Retries | Texture attempts after drop | Eviction events after drop |
|---|---:|---:|---:|---:|
| Neither | 5 | 0 | 16 | 18 |
| Retry on refusal | 12 | 7 | 26 | 40 |
| Check before allocation | 12 | 0 | 18 | 28 |
| Both | 12 | 0 | 18 | 28 |

All successful readbacks matched fresh renders. Count attempts including refusals and distinguish eviction events from bytes released. Retry alone worked for these recoverable texture refusals. A check avoided repeat work under pressure but sometimes discarded useful storage when the request would already fit. These counts do not establish which was faster. Keep the upload evidence separate since a lost device cannot take the same retry.

### Which work is still wanted?

Pause after releasing storage and before waiting for retirement. Repeat the interruption with a real trim in the simulated 4,096 to 2,200 MiB drop. Replace the original using a private copy and verify the new file identity in the cache. Distinguish the current request from acceptable interim feedback. A newer exposure can still accept an earlier image of the same file. Requiring an exact request match everywhere suppresses that feedback.

| Worker action when only the verified file changed | Observed result |
|---|---|
| Resume the old decoded source | The coordinator still accepted the old origin under the old request. |
| Cancel on mismatch | The current request settled without a new image. |
| Reload under the old request | The worker produced the new origin and the coordinator rejected it for that request. |

When both the file and exposure changed, the new publication reached the coordinator. Checking before resuming avoided uploading the obsolete original. The final image matched the replacement file. Removing the request and submitting a new exposure also delivered the expected final pixels.

With a new request ID and the same edits after verified replacement, the harness timed out waiting for the new ID in eight cases across both GPUs. [Runtime::plan](../../crates/foveonic-gui/src/rendering/runtime.rs) skips an unchanged publication before [the coordinator](../../crates/foveonic-gui/src/rendering/coordinator.rs) can compare origins. The old response either delivered the old origin or cancelled. The coordinator has a separate rule for accepting the expected origin. Preserve that rule.

Forwarding the otherwise suppressed publication let the coordinator compare origins. In all four 3090 trials with unchanged edits, including two with the drop to 2,200 MiB, the old request cancelled and the coordinator accepted the replacement. Its pixels matched a fresh render of the new file. The harness supplied a verified change. This tests routing after detection, not automatic file watching. The design needs a way for verified changes to reach the coordinator without teaching memory recovery about file identity.

These experiments covered ordinary whole views under simulated limits on larger cards. Grouped retries, recovery from device loss and behavior on a physical 4 GiB card remain unverified.

### Criteria for choosing a design

Aim for a substantial reduction in complexity across the whole path. The prototypes demonstrate behavior and deliberately duplicate decisions. Do not port the switches, error sentinels, shadow sizing formulas or separate retry callbacks as a design.

Compare the smallest ways of composing the work before choosing an interface. Start by listing what each caller uniquely knows. Trace a new use through the proposed design and count the independent places it would have to update. Each alternative should make the following changes straightforward.

- Change texture precision or add a second display. The host describes the views once. Check that both the byte calculation and the allocations follow, including reuse with no new texture.
- Change where a photo comes from. The source actually obtained determines upload needs, whether freshly decoded or shared. The scheduler owns how to make room. No node should know the machine budget.
- Change a request during a wait. Keep the coordinator responsible for acceptable results. Memory recovery should preserve that decision and one retry for the request. It should not decide which frames make good interim feedback.

Use the [contract discovery process](../../docs/architecture/principles.md#discover-a-contract-across-real-uses). Include the simplest approach that deletes a mechanism. Compare the surviving paths, duplicate facts, ownership transfers, correctness, peak use and interactive work. Reject a shorter interface that hides the same branching elsewhere. Try an existing host outside the GUI as a check on composition. Keep the permanent comparison suite deferred until the production design is agreed.

## Composing memory decisions

Design tick on snapshot `5c8787bb`. Keep [the scheduling requirements](../../docs/specs/render-scheduling.md#gpu-out-of-memory) and the [criteria for choosing a design](#criteria-for-choosing-a-design) in view. Production and the maintained suite stay unchanged. The physical 4 GiB run can follow later.

### What can we delete?

Compare three ways of recovering after the graph succeeded and the consumer could not allocate. Run a single photo and a comparison of saturation with its input at one eighth on Metal. Refuse the only texture or the second texture. Keep the same scheduler retry. The fixture used the checked Merrill original from [the driver tests](../../crates/foveonic/src/render/driver_test.rs). Exclude an initial pair that requested an inactive saturation output. Activate it in each arm.

| Recovery | Work on retry | What else must stay correct |
|---|---|---|
| Restart the request with no saved result | Two more photographic dispatches in these cases | Existing graph checks and retained inputs |
| Put the finished artifacts beside the job in the queue | No photographic dispatches | Replacement, cancellation, inventory, source checks and the lifetime of a second set of handles |
| Restart through the host's ordinary reuse check | No photographic dispatches on a hit. Same work as a restart on a miss | The host's existing rules for accepting retained pixels |

In the second arm [queue replacement](../../crates/foveonic/src/render/queue.rs) changed the job and reset the retry bit. The adjacent result survived. A new exposure of 1.25 received the 0.0 artifact. Adding the queued handles to the ordinary inventory also found 3,851,520 uncounted GPU bytes for one result and 7,272,960 for a pair. Device accounting still saw the allocations. Both failures are specific to this layout. There is little reason to add a second result owner to fix them.

In the third arm the test host kept one result and checked the photo key and exposure. The real [presentation](../../crates/foveonic-gui/src/rendering/worker/presentation.rs) already retains whole pixels before texture creation and checks more conditions. In the final 24-case matrix both replacements matched fresh 1.25 texture hashes, including both comparison roles. A longer edit on another photo was still running when the first texture failed. It completed before the retry and displaced the retained image. Both photos still matched their controls. Two refusals stopped the job, including one injected small startup allocation followed by a display refusal. The peer test used distinct edits of the same original under different keys. The harness does not establish GUI acceptance, actual sensor staging recovery or timing. See the separate [worker trials](#delivery-and-interruption-at-the-memory-boundary).

### Where should a retry end?

A trial callback that borrowed images and returned success could construct textures but had no way to hand them to the publisher. A second version let the host consume the artifacts and return its own typed product. The scheduler keeps the job through fallible work. Only a completed product goes to the terminal success handler. The host reports cancellation or failure once. Keep file publication outside the retry.

Test the split with [the actual exporter](../../crates/foveonic/src/export.rs) and a supplied original. Refuse the 118,013,952-byte GPU readback on the first native JPEG attempt. The retry and the clean control each called publication once, left one file and had equal decoded 3,136 × 4,704 RGB hashes. This exercised the exporter with profiling off. It does not establish identical file bytes, DNG behavior or a retry after a file write. The test host returned hashes with artifacts. The desktop host was not migrated.

### What does the scheduler need to know?

**Available memory.** One subtraction reproduced the recorded room for 10,743 graph forecasts, including 1,806 with other jobs reserved. Start with the effective limit and subtract non-spare use and other commitments. For the 392 startup and 546 delivery observations, count spare as resident when checking whether a fresh allocation can start. Credit releasable spare once when determining how much more to evict. In nine startup and 36 delivery observations spare alone explained the gap. These are arithmetic replays of the earlier progressive and boundary trials, including repeated observations. They do not measure actual compatibility, release or retirement. The application target and the live device limit still answer different questions.

**Demand.** Build a texture descriptor once from precision and extent. Use the same layout calculation to estimate and create the texture. The descriptor's logical bytes plus the two uniforms agreed with the recorded successful texture allocations. A previously created texture needs no new allocation. A retained photograph can still need new textures. Keep the comparison roles with the views. Keep checkpoint selection inside the graph, where changing the retained set can change intermediate reuse.

The delivery estimate can change checkpoint selection. Recalculate the first fit test for the 11 native ranked edit starts with device limits from the [progressive trials](#progressive-checkpoint-trials). Substituting the actual lone display allowance lowered the forecast from 2,775.2 to 2,662.7 MiB. All three 3,072 MiB trials changed from over to within available room. The other eight stayed on the same side. This changes the first decision about dropping an optional write in the replay. Recheck retained work and latency before selecting a policy.

**Counterexample.** A 391 × 588 packed RGB16 output plus readback and two uniforms can total exactly the old full display allowance. At 227 × 151 the [resize and encode operation](../../crates/foveonic/src/nodes/finish/resize.rs) needs 411,324 bytes of resized RGB and 274,216 of packed output together. Those two buffers alone exceed the 548,560-byte display allowance. Readback follows later. Physical allocation calls also vary with storage reuse. Neither a placeholder texture nor a sum of every allocation describes the consumer's peak.

### Proposed boundary for the next trial

1. The caller chooses what to make. The operation that will make it describes its resource needs from the actual source, selected graph outputs or destination. Reuse the same descriptors for estimation and execution. Leave checkpoint ranking with graph retention.
2. The scheduler compares that demand with room, applies existing priorities and decides whether to defer, reclaim or proceed. A forecast before admission and an observation before a large allocation can use the same calculation. Only the latter can see a changed budget or already available pixels.
3. Keep one retry with the request. Re-enter ordinary startup and let existing owners provide valid inputs. Return one finished product before publishing. Keep request relevance at the coordinator.

Independent review exposed two important gaps. In the trial the retained-image shortcut still bypasses admission, and a working-photo key was assumed even when composition may have only a snapshot. Drive fresh and retained results through the same room check with no required photo key. Test speculative work, an unfinished peer and a shrinking limit. Carry the same retry through a wait for the original and check that a superseding request gets its own attempt. Compare the simplest arrangements that also cover resized export and reduced preparation. Keep the ordinary fast path free of extra waits. No decision yet to adopt the prototype types or add a general operation framework.

## Rust interface trials

Isolated experiments on Metal against 5c8787bb. No production or maintained suite changes. The question was where a caller should describe its work and who should decide whether it can run.

| Arrangement | What it bought | What remained |
| --- | --- | --- |
| Plain function taking bytes and a closure | Small, works with borrowed inputs | The caller can pair the wrong cost with the work. |
| Execution context with methods for views, upload and encode | Regular callers can only ask for supported operations | Each new operation needs a forwarding method. The host still handles deferral. |
| Trait with a cost, a consuming method and an associated product type | Rust requires both methods and checks the result type | An image has several uses, so encoding needs a wrapper. The trait cannot check the cost. |
| Scheduler calls the existing host to size and then make a product | One place admits fresh and retained results and handles deferral. The host returns a product or error. | The trial still selects the representation twice. The first image alone cannot describe every result. |

The first three share one policy. All matched across 24 cases each, including pixel hashes, dispatch counts, peer activity, retries and publications. A JPEG adapter produced the same decoded image normally and after an injected readback failure. Separate upload probes for packed, floating-point and planar samples requested 44, 24 and 64 bytes. One byte short, speculative work made no allocation calls. With space it returned the expected samples. An upload failure followed by a wait and a texture failure exhausted one request's retry. A replacement got its own attempt. The wait exercised the queue, leaving actual source refresh to the earlier trials.

The fourth trial matched the same matrix and exercised the exporter's encode path. It replaced the graph's display allowance before admission and checked again before creating the result, even from retained pixels without a working photo. For two full views needing 7,357,312 bytes, room for just one deferred speculative work before allocating either. A shortage covered by spare buffers preserved a cached image. A larger shortage released it.

### What the counterexamples tell us

- A second trim discarded 2,872,800 bytes of preferred input while already within target. Reusing the scheduler's room calculation preserved it. Sharing the queue's memory deferral also preserved patch ordering and settled an already superseded request.
- The same 391 × 588 image cost 458,768 bytes to display with a rotated crop and 1,839,392 to frame without composition. With both views available, the host's selection matched logged logical allocation sizes on fresh and retained pixels.
- A 7° rotation with output dimensions unchanged needed affine sampling. The early encode allowance was 3,678,656 bytes and the later one was 6,470,432. Dimensions alone missed the resize work. These are conservative allowances, not measured peaks.
- An injected sizing error let speculative work start. Refusing just that candidate still let a later peer join an unpriced foreground render using the old display allowance.

Independent review led to reproducing both the fine rotation and unpriced first job failures. Sharing the whole-view mapping brought both encode estimates to 6,470,432 bytes. Propagating an unknown cost kept the peer out. All 18 focused tests passed on the final trial, including the 24-case comparison and matching decoded JPEG hashes with one publication each.

### Proposed direction

Use plain functions behind the existing host interface. Let the host select the required views and precision or encode destination once. Use the image geometry code for the selected view and sampling map. Let the operation that creates the product compute its cost from that description. The scheduler uses the cost before grouping jobs and checks current room again before allocating. Keep the retry with the request and publish only a complete product. No general operation trait or second policy in the host.

### Decision after review

The missing delivery cost was injected. We found no valid request that required a partial estimate. The trial let a lone job skip its room check and treated sizing errors as reasons to wait. The [admission rule](../../docs/specs/render-scheduling.md#admission-and-width) supersedes that behavior. Change the injected cases to expect a job error before admission and confirm that a valid peer proceeds. Keep separate checks for an actual device refusal and a complete estimate exceeding the limit.

The trial still logs an initial display estimate before replacing it and assumes matching geometry for paired views. Verify regional and sensor views, mixed sizes and existing textures that need no allocation. No desktop migration, physical 4 GB test, timing comparison or release suite in this tick.

### Policy checks to carry forward

Follow a comparison from fresh and retained pixels. Keep the requested views fixed and vary the available room. Trace the initial decision, any recheck after the budget changes and recovery after an injected allocation refusal. For each decision, identify the caller, the demand, what was already held, the limiting budget, what could be released, what actually changed and why the job ran, waited or failed. Check the displayed results too.

Use existing diagnostics first. Look for callers that independently recompute a shortfall, select another store to evict from or bypass the decision. Check that an idle trim can use the same policy without a render request. A change in texture precision should change demand without changes to scheduling or eviction code.

## Composing memory over time

Isolated Metal trial on the [host experiment](#rust-interface-trials). Test whether the graph and the consumer can use the same two quantities for sequential work. Each has a peak above its opening balance and a signed change in bytes after its last use of inputs. For A followed by B, the combined peak is `max(A.peak, A.change + B.peak)` and the combined change is `A.change + B.change`. Derive the lifetimes from dependencies, aliases, requested outputs and checkpoints. No extra timing or memory declarations from node authors. This arithmetic assumes the execution order and last readers are known.

Use the Merrill blue parking sign fixture. At native and one eighth, start each of six requests with fresh working photos and follow with two exposure edits. Request one half-precision view, a full-precision comparison, packed encoding, resized encoding, a rotated crop or the framing view. Repeat single and paired views at half size. These 42 observations share a device and its learning within each run. The window opens after graph preparation and ends at product creation, before verification readback. Measure the peak increase in held and in-flight charges excluding the spare and upload-cache categories. Also record all charges separately. Neither measures physical VRAM residency.

### Forecasts at graph start

Replay the same traced costs and consumer estimates. Keep the graph's 10% headroom. The first row uses the scheduler's additive calculation with the consumer allowance already corrected. Only the last row applies lifetimes within the graph as well as across delivery.

| Forecast | Mean absolute error in MiB | Underestimates out of 42 |
| --- | ---: | ---: |
| Graph peak plus delivery | 191.04 | 0 |
| Larger of graph peak and delivery | 156.94 | 7 |
| Larger of graph peak and surviving output capacity plus delivery | 143.50 | 0 |
| Combine node lifetimes, then delivery | 128.25 | 0 |

On the first native exposure change, the single view and comparison both peaked at 351.56 MiB during graph work. The single view kept 175.78 MiB of output and added 112.55 MiB of texture and uniforms. Its peak stayed at 351.56 MiB. The comparison kept 351.56 MiB and added 450.19 MiB, reaching 801.75 MiB. A second reader changed the overlap without any change to the rule.

[Planning](../../crates/foveonic/src/render/execute.rs) charges learned output capacity but credits the declared size at last read. In one reduced edit Tone added 3,421,440 bytes and the planner subtracted 2,872,800, leaving 548,640 bytes in the forecast after the output died. Charging and releasing the same estimated capacity reduced mean absolute handoff error from 57.68 to 35.25 MiB. Every executed node here had at most one individually charged output. Test sibling outputs with different last readers before generalizing.

### What changes during execution?

Open another measurement window at each remaining scheduler step. The 338 later windows overlap, with 310 from the 14 initial renders. The remaining graph was predicted to release more than it added in 26 windows. All 26 showed that drop, as did 99 more where the forecast missed it. Earlier GPU work can retire during the window. Taking the signed change into account reduced mean absolute error from 224.50 to 162.04 MiB. It missed twice, by 199,178 bytes each, on the two one-eighth encoding edits just before Saturation. The graph's change was within 32 bytes. The traced increase during encoding exceeded the allowance by 327,216 bytes with no new packed buffer allocation, consistent with reusing oversized storage. Releasing only the declared size of an earlier input hid both misses by carrying extra bytes. Independent review identified this cancellation of errors.

Four runs matched all 42 output hashes, including a run that released spare buffers and cached uploads just before delivery. That changed later reuse and learning. The forecasts were replayed offline and did not control admission. This comparison establishes neither safe device limits nor speed. No production or maintained test changes.

**Follow-up.** Use the actual capacity of already held inputs and trace which spare the encoder obtained. Compare the same reduction with separate logical sizes and allocation capacities. Confirm that a shared allocation is credited only once and only after its last reader. Check the handoff as well as the overall peak. Source preparation, competing jobs, pressure decisions and discrete hardware remain outside this trial.

## When buffer sizes become known

**Design direction.** Resolve each fact once where it becomes known and carry it forward. A typed port and grid determine the requested length. Until allocation, a forecast should charge and credit the same estimated capacity for that output's lifetime. After allocation, the existing guard exposes the actual capacity and the device ledger owns the charge. Releasing a logical input can transfer the storage to another output. Only the last guard can return it to the recycler. Submitted work can still delay physical release.

Repeated the [42 Metal cases](#composing-memory-over-time) on the isolated trial. Follow each graph output through its guard identity and generation, the device charge, returns to spare and subsequent reuse. Independent review found a verification readback entering the recycler and supplying the next edit. Use a separate, non-recyclable readback for the comparisons below. All hashes matched with and without this change.

### Which bytes are real?

- Of 324 outputs budgeted for storage, 203 had a last read inside the graph and 121 were expected to survive. In 40 of those 203, capacity exceeded the declared length. The only 14 differences between planned last read and guard drop were Calibration handing its buffer to Repair in place. Both used the same guard and charge. Their content generation changed. A last read alone does not prove that capacity is free.
- On the first one-eighth exposure edit, Tone requested 2,872,800 bytes. Its guard held 3,421,440 and returned all 3,421,440 when only Saturation was requested. When both were requested, Tone survived through delivery. The 548,640-byte discrepancy in the earlier calculation was in the forecast. The recycler already returned the right capacity.
- A different allocation first held bilateral tiles. Its 2,166,480-byte charge went to spare and later backed a 1,839,264-byte packed export. A new guard bound only the requested length. The extra 327,216 bytes exactly explain the earlier encoding discrepancy. No new packed allocation was made on that hit.

### How early can we know?

In the 338 overlapping later windows, 273 opportunities to credit a previously produced input included 36 where measured capacity differed from the forecast. Substituting the actual capacity for those credits left both 199,178-byte underestimates and changed mean absolute peak error from 161.88 to 162.13 MiB. Measuring existing inputs cannot predict future reuse. Compare identities and transitions alongside total error.

The isolated selector used the recycler's own fit rule. All 1,728 allocations in six randomized storage sequences matched an immediate lookup, including 410 hits and 156 oversized buffers. At the start of encoding all 12 packed lookups matched, including three hits. Earlier in execution, ten of 108 checks predicted the wrong capacity. Fifty-four checks were for small resized outputs below the recycling threshold. A competing-request test showed two lookups selecting the same spare. Once one took it the other needed fresh storage. A second reader prevented return until it dropped. A lookup does not reserve storage.

### Can planning and execution share a declaration?

The [traversal](../../crates/foveonic/src/render/execute.rs) calls the same size function separately during planning and execution. In the trial it resolved declarations once for running nodes after cache binding, kept all their output slots and fed the same slice to both paths. All 42 output hashes, output lifetime records and 380 scheduler estimates matched the isolated-readback control. Eleven plans differed in learned Banding scratch without changing the peak. Invalid output size now fails before the first dispatch. Aliases were excluded from the planned byte total in both paths. Forwarded runs already skip learning.

All 45 graph execution observation tests passed, including aliasing, partial cache hits, ownership, grid validation and cancellation. The two vectors reserved 1,896–2,040 bytes of CPU payload per tested main graph, even when only two output slots were needed. Try building the slices during the existing consumer count pass and avoid per-node offsets if the graph guarantees contiguous slots. The estimator still checks aliases separately. Keep the checks of actual input grids and lengths. The diagnostic code and traces remain outside production.

**Scope.** These are isolated correctness runs and forecast replays with single jobs. No change to admission or memory pressure policy, no timing comparison, no proof of a safe physical limit. The 42 cases had no simultaneous duplicate charge within a single live port snapshot. The next test should distinguish an in-place transfer from a release, shared readers from independent outputs and capacity usable in queue order from capacity the driver can reclaim.

## What the graph and the allocator can each know

Isolated lifetime trials on snapshot `5c8787bb`. The [traversal](../../crates/foveonic/src/render/execute.rs) knows who still needs each value. The guard knows which allocation backs it. The queue knows when submitted work retires. These answers change at different times.

### One charge and several readers

Use synthetic Metal inputs to exercise active and inactive repairs, branches, unselected cache hits, checkpoint readers, extra guards and two outputs with different last readers. Across 18 graph cases the last consumer index agreed with all 48 take-or-clone decisions examined after import. Score a step as correct only if it predicts both the new output guards and the guard drops by step end.

| Information used in the replay | Correct steps out of 48 |
| --- | ---: |
| Logical last read | 38 |
| Include aliases and allow a copy for every active rewrite | 45 |
| Infer exclusive rewrites from the graph | 46 |
| Inspect actual readers at binding | 47 |

One branch shared an allocation across two ports. The first repair needed a separate output. The second took the original in place. In two injected cases an extra guard prevented the take. In one it disappeared during dispatch. The same initial facts led to different drops. A live check got every new output decision right and missed that one release. The replay used recorded bindings and single-input steps. It does not prove a model for all kernels. A synthetic import that cloned an existing guard was excluded. Pricing it as a new image would overcount. The current bare encode graph does not run that estimator.

A stronger counterexample used identical pixels, graph, dimensions and total output capacity. Highlight restoration requested 12 MiB of RGB and 1 MiB of mask. Seed the recycler differently and the same 19 MiB of capacity splits across two allocations in different ways.

| Capacity | Released at ExtractBlue | Released later at PoolSignal | Left in forecast after both |
| --- | ---: | ---: | ---: |
| Planner using requested lengths | 12 MiB | 1 MiB | 6 MiB |
| First run | 18 MiB | 1 MiB | 0 |
| Second run | 17.5 MiB | 1.5 MiB | 0 |

An aggregate cannot supply both release schedules. Before allocation, balance the estimate and keep any unassigned excess until the last sibling. After allocation, use the guard's capacity once per distinct allocation. Never infer that storage disappeared because the last port was consumed.

### Reuse before retirement

On Metal a 3 MiB allocation was available for a 2 MiB request while the earlier submission was pending. A separate test reused a 2 MiB allocation for another 2 MiB write while both submissions were pending. Both patterns read back correctly in queue order with no new allocation for the second write. Without reuse, trimming the spare left 3 MiB in flight until retirement. Reuse, active charges, and physical release answer different questions.

On the RTX 3090, replay the [42 Merrill cases and 338 overlapping later windows](#composing-memory-over-time) using the separate device pool. Errors are mean absolute MiB above each opening balance, with counts of underestimates in parentheses. Keep the same scratch and consumer forecasts and graph headroom. These are predictions of increases in active charges, excluding spare and cached uploads.

| Calculation | Opening | Later |
| --- | ---: | ---: |
| Add graph and delivery | 191.04 (0) | 224.48 (0) |
| Take the larger of the two | 156.94 (7) | 166.25 (55) |
| Compose requested lengths and actual held credits | 78.59 (14) | 108.82 (40) |
| Compose learned capacities and actual held credits | 128.24 (0) | 162.25 (2) |

The last two misses were the same 199,178 bytes as on Metal. The packed encoder took an oversized spare. Trimming before every delivery avoided that miss and added 23 fresh allocations of at least 1 MiB. Changing the fit rule to exact size exposed a different problem. After StitchLayers offered a 246,497,280-byte allocation, Color needed 184,320,000 bytes. Ordinary reuse took it. Exact fit forced another allocation while the old charge was still in flight. The trace cannot say whether the recycler kept that allocation or trimmed it while in flight. With exact fit, learned and requested capacities agreed and ten later windows still underestimated by up to 31,526,491 bytes.

Four paired runs per rule matched all hashes and had the same maximum active charge of 1,793,196,288 bytes. Exact fit raised large creation calls from 499 to 554 and their median summed host creation time per run from 407.75 to 433.62 ms. These instrumented timings omit deferred work. Neither this test nor the single trim run establishes end-to-end latency or physical VRAM usage. Keep ordinary reuse. A forecast does not need its own allocator.

Independent review checked the traces, identified the import exception and prompted the second submitted write. Before replacing consumer counts, check simultaneous final reads through different aliases, scratch inputs and separate-source rewrites. No evidence here justifies new declarations from node authors.

## One request from decoded samples to delivery

Design trial on the same snapshot. Use isolated Rust copies of the scheduler and a test host on Metal. Keep the existing execution, queue, cache owners, priority rules and GPU allocator. Compare where decisions change and what work survives. The comparison starts with decoded Merrill samples. A preparation attempt in these measurements is a request to prepare those samples. It says nothing about how often a file was read.

### Where to start the estimate

For a first reduced view, compare executing the sensor graph separately with letting the first photographic graph start from the original samples. The latter binds the source to the pending reduced photo for the attempt. The ordinary graph has the input dependencies, the selected outputs and the consumer's demand, so the planner sees the entire request. A later edit can start from the retained sensor inputs. No extra graph or extra dispatch is needed to ask the question.

- Inject a missing delivery cost. Pricing each phase as it arrived allowed 19 preparation dispatches and left a working photo. The combined graph failed before the first dispatch and left no photo. The caller still has to supply a valid cost for retained pixels, even when no working photo is present.
- With a 300 MiB shared target and a roomy GPU, the separate preparation check treated transient demand as retained and deferred speculative work. The combined check could compare the result with the steady target and the peak with the device. With a simulated separate pool the same preference also capped the GPU at 300 MiB. Both deferred, as they should.
- The first combined experiment started a cold job beside an already running job. Independent review caught that violation of the [loading rule](../../docs/specs/render-scheduling.md#admission-and-width). After restoring the rule, a peer already running made the cold job wait. A cold job starting first could be joined by a ready peer in free room. Both orders matched the two output hashes for each photo.
- A single view, two comparison views and a resized packed export all matched the separate preparation path across a cold start and two exposure changes. A clean single view took 95 dispatches and each edit took three. An injected first allocation refusal and a later delivery refusal consumed the same retry. A second refusal ended the request with no product published.

### What should survive a failed attempt?

Inject an allocation refusal at Tone or cancel there and submit the same edit again. All successful outputs matched. Compare cumulative dispatches through the successful result.

| Treatment of sensor inputs | Preparation attempts | Dispatches |
| --- | ---: | ---: |
| Separate sensor graph | 1 | 95 |
| Combined graph, discard everything on error | 2 | 187 |
| Combined graph, keep the complete sensor set after retirement | 1 | 95 |

The missing boundary was successful storage of the dependencies, independent of successful delivery. The trial checked the planned sensor generations against surviving cache entries **after** the existing failed-write cleanup. A missing member means the original is still needed. The user may have cancelled the request even when its inputs remain valid. Cancellation itself used no shortage retry. A submitted command failing is a separate case because its writes may be invalid.

- Inject cancellation immediately before ReduceLayers. Neither path kept a partial sensor set. After cancellation settled, submitting exposure 1.25 took a second preparation. Both paths used 113 dispatches in total and returned matching changed pixels. Cancelling just before Tone retained the completed set and took 95 dispatches through that same replacement. This checked settlement of cancellation. The split preparation loop did not poll for asynchronous changes.
- Mark the next Metal submission at Tone as failed. The combined graph correctly invalidated its unconfirmed writes and repeated preparation. This took 189 dispatches. The separate path had already retired the sensor graph, so it needed 170. Both matched the clean output. That extra 19 is a recovery cost of combining the work. There is no evidence for adding a wait to every successful render to save it.
- In a real JPEG write the control and injected readback refusal each published one file. Both decoded to the same 3,136 by 4,704 pixel hash.

### Does the estimate change a decision?

Start a cold reduced job followed by a ready peer. Encode the two photos at one eighth. Use a warmed device and a simulated shared target. Set a separate allocation refusal threshold at the same number of bytes over the opening device count. The target includes CPU memory as well as GPU memory. The table shows the focused run. Width means the maximum number of simultaneous renders. The shared target decided the two intermediate cases.

| Remaining demand per job | 1,400 MiB | 1,430 MiB | 1,442 MiB | 1,500 MiB |
| --- | ---: | ---: | ---: | ---: |
| Add delivery, 650,436,240 bytes | 1 | 1 | 1 | 2 |
| Compose delivery after graph, 646,757,584 bytes | 1 | 1 | 2 | 2 |
| Compose node lifetimes too, 639,690,114 bytes | 1 | 2 | 2 | 2 |

Both composition variants also balance the release of excess estimated capacity. This left the first graph peak unchanged in the middle row. At 1,442 MiB the additive forecast lacked 4,273,774 bytes. At most 3,668,096 could be released. Waiting left the cache intact. The other two forecasts admitted both. Width two increased the peak counted GPU bytes from 406,860,816 to 776,829,224. All 16 runs matched both hashes without an extra reclamation wait. Wider execution uses more memory. Latency was not measured.

In the broader rerun, the same width changes and GPU peaks reproduced. The first two forecasts each rose by 1,024,469 bytes per job. The additive shortfall became 6,322,712 bytes. Dropping spares between cases does not clear learned costs. Match the warm-up history before comparing estimates.

At 620 MiB the additive calculation waited twice to reclaim memory and the fully composed one waited once. Both completed both jobs at 400 MiB after reclamation. At 360 MiB the simulated device refused the initial sensor allocation on both attempts for both jobs. Each stopped with an error. Removing optional checkpoints cannot solve that case. The controls used the engine's allocation counter, not a GPU with that much physical memory.

The broader sweep varied available room from zero to 2,048 MiB, compared fresh pairs and repeated resized exports, and tried removing lower ranked optional writes until the graph fit or no more could be removed. Fifty calls rebuilt 144 alternative plans without changing one peak or checkpoint choice. Sensor processing dominated those reduced renders. Leave this search out of the initial design. See [progressive checkpoint trials](#progressive-checkpoint-trials) for other workloads.

### Where the policy belongs

Use one calculation for the job's additional demand and one decision for what can run. Bind the requested outputs once. The callers supply the actual consumer geometry and precision, including when a retained image needs only delivery. The scheduler knows the job's priority, other admitted jobs, remaining demand, budget, and whether this request already tried recovery. The policy chooses which store goes first. Stores identify eligible entries and release them in local order. The allocator owns guard identity, fit and retirement.

1. **Admission.** Require a complete estimate. Combine sequential work by peak and signed change. Add the remaining peaks of different jobs conservatively. Count live allocations once in the opening balance. A completed input that survives into delivery is already there at the delivery check. Do not add the graph back in.
2. **Room.** Use the steady target and device limit for their separate purposes. Keep the fast lone path free of a cache walk when the estimate fits. For an additional Viewport job, check how much could go before evicting. In one run the group lacked 117,334,481 bytes. Dropping cold entries including one photo reduced inventory from 588,309,805 to 457,803,348 bytes. The next check admitted the peer without waiting. Another group lacked 891,370,898 bytes and could release less than 132 million. It waited with the cache intact.
3. **Delivery.** Check current room for the actual destination. A view texture cannot use a spare storage buffer. A retained comparison without a working photo still went through this check. After two admissions, raise reported usage and lower both the limit and the shared target. Foreground results completed in turn. Both speculative requests waited without evicting or making a reclamation wait. Raising the limit let both finish.
4. **Recovery.** A wanted request keeps one retry across preparation, rendering and delivery. A refused allocation can require reclamation. A failed submission invalidates its new writes. Replacements have their own retry. Idle trimming has no render demand and can still find excess spares. With the target just above retained use it released 22,288,800 spare bytes and left all 229,431,703 retained bytes in place.

The diagnostic versions replaced separate group and solo fit functions, but still embedded policy in an assortment of stage checks. The shared rule needs facts such as whether storage can be reused and whether this is an admission. It should not match on names like “delivery”. The trial treated all delivery like a fresh allocation, which is conservative for an encoder that may reuse packed storage. Preserve the current queue's ordering and the store's trim order. A distinct policy object per stage, a second owner for finished images, a simulated allocator and a checkpoint search are all avoidable here.

**Limits.** The scheduler prototype used planned capacity for future releases. Replacing those credits with live per-guard values was measured in the separate replays. The cold prototype used a temporary source on a reduced photo until attempt completion. Its inventory includes that CPU storage. It assumed a common geometry for the comparison pair and recomputed the cost at delivery. The one-eighth cases do not establish coverage of metadata-only refresh, regional requests, mixed output shapes, other camera preparations, helpers that submit work while building the graph or GUI publication. Do not generalize that a reduced photo can always be built this way. A pre-existing reduced photo with a valid input must survive a failed refresh.

### Review and stopping point for the design trial

Independent review found the cold-start ordering error, exposed the loss of valid sensor inputs on late failure, and separated budget effects from timing. A software allocation cap leaked between two early tests sharing a device. Both passed in a fresh process. Reset the cap at setup. The separate preparation trial also initially reported early cancellation as a job error. Route it through ordinary cancellation settlement. The final isolated Metal run passed all 43 selected tests, including the 24 delivery cases, queue ordering, changed exposure, pressure, failed submissions and a JPEG write. The diagnostics now record the selected admission total separately from the graph-only peak. The Linux comparisons tested lifetimes and recycling. They did not run the integrated policy.

**Proposed synthesis for owner review.** Carry one description of the work and its output demand, then use the current balance at each decision. A forecast may change as facts become known. A new owner of the same fact is a warning sign. Keep the retained sensor set valid independently of delivery. Prefer a single graph for a cold reduced render where the dependency set permits it. Keep separate preparation for callers that only need prepared inputs. Use the existing queue and release order, with one retry per request. Preserve the allocator and current checkpoint preferences.

Start the implementation with the complete request and the missing-cost failure. Use the existing [delivery and interruption cases](#delivery-and-interruption-at-the-memory-boundary) to verify it before changing admission arithmetic. Then compare sequential composition with the same workloads and warm-up, including whether extra concurrency hurts first results. Keep any changes to checkpoint selection separate. This trial changed no production code or maintained tests. The physical 4 GiB check, [matched performance runs](#what-a-maintained-comparison-should-catch), GUI checks and release gates remain for implementation.

## What a memory count can decide

**Owner direction, 2026-12-21.** A guard keeps storage alive. The store or consumer chooses when to let it go. Exclusive access depends on whether another reader exists. The scheduler needs to know what an eviction could release and what it actually recovered. No decision in this trial required a registry of readers.

- **Device limit.** [GPU usage](../../crates/foveonic/src/gpu.rs) includes other executors. Use the driver's reading when available and the allocation charges otherwise. Respect retirement and the existing treatment of reusable storage. The fast check for one job already avoids a working set inventory.
- **Retained target.** Count distinct storage reachable from the working set, host and relevant executions. An idle second executor raised the device's output charges from 19,280,352 to 38,560,704 bytes without changing the first scope. In a separate trim, 15,858,912 scoped bytes fit a target of 15,859,936 bytes. Substituting the global output total of 35,139,264 evicted the photo and still left 19,280,352 bytes elsewhere. A 2 MiB display texture also appeared in both the GPU charges and the simulated host report. Adding the two would count it twice.
- **Reading the count.** Borrowing live execution buffers matched [the current inventory](../../crates/foveonic/src/render/driver.rs) at all 46 scheduler samples from one and two native regional edits. Of these, 44 had work in flight. Omitting the executions changed 36 GPU subtotals. A borrowed count expires at the decision. A saved ID and size can go stale after release. Asynchronous [GUI snapshots](../../crates/foveonic-gui/src/memory.rs) still need their own lifetime check.

### Where the time went

In three release runs on Metal, count eight independently decoded copies of the same Merrill original at one eighth. Each run measured 12 batches of 24 calls per method, rotating the order after warm-up. The typical time across runs fell from 2.23 ms per idle inventory to 126 µs by walking [camera properties](../../crates/foveonic/src/source.rs) as pairs. Looking up each name again took 99,337 comparisons for 858 properties. Using the metadata size already recorded by each [reduced photo](../../crates/foveonic/src/render/reduced.rs) brought the same count to 106 µs. CPU and GPU totals matched within each run. These timings measure inventory alone. Removing GPU accounting in a separate shared-source run left the cost near 2.13 ms.

### What eviction actually recovered

Independent review identified two issues in [group admission](../../crates/foveonic/src/render/scheduler.rs). Use a cached image with 3,421,440 GPU bytes and 7,596,681 CPU bytes. Run two ready edits with a simulated separate GPU limit.

- Short by 1,710,720 GPU bytes, the scheduler evicted the image but its first accounting snapshot held the guard through the device recheck. Only one job started. Ending the snapshot before eviction let both start.
- Short by 5,132,160 GPU bytes, the scheduler credited CPU bytes toward the GPU shortage and dropped the image in vain. Keeping the two amounts separate preserved the image and still deferred the second job.
- When the host already reported the same image, excluding those shared allocations from possible recovery saved the cache entry. An unreported extra guard still prevented recovery. Checking usage after release caught it.

The GUI and export callers currently supply an empty [image cache](../../crates/foveonic/src/render/image_cache.rs). These are scheduler contract cases. The next trial uses the working set directly.

### Preserve the reason to release memory

With the image cache empty, start two ready native regional edits. Leave a reduced photo outside the selection, cold CPU preparation and 288 MiB of unrelated live GPU buffers. Vary the reported device budget and the application target independently. Hold them through delivery. Use the engine's charges for device usage. The combined calculation included 201,238 bytes of CPU execution state beyond the opening inventory.

On unified memory, the [scheduler](../../crates/foveonic/src/render/scheduler.rs) converts a GPU shortage into a smaller combined target. For a 512 KiB GPU shortage, it dropped 1,571,440 bytes of CPU preparation. This met the smaller total while device usage stayed at 305,411,328 bytes. The second job waited. Dropping the eligible photo instead recovered 3,421,440 GPU bytes and met both constraints.

Compare three ways to respond to the two deficits. The current code lowers one target by the larger deficit. A single pass can instead carry both requirements and credit the minimum GPU release toward the combined deficit. Or first seek the required GPU release, then apply the ordinary order to any combined shortage still present. Walks below count full inventories during admission.

| Short by combined bytes / GPU bytes | Current | Both in one pass | GPU first |
| --- | --- | --- | --- |
| 0 / 524,288 | 1 edit, 5 walks | 2 edits, 4 walks | 2 edits, 4 walks |
| 725,526 / 0 | 2 edits, 5 walks | Same | Same |
| 725,526 / 1,048,576 | 1 edit, 5 walks | 2 edits, 4 walks | 2 edits, 4 walks |
| 1,249,814 / 524,288 | 1 edit, 5 walks | 2 edits, 6 walks | 2 edits, 4 walks |
| 13,046,294 / 524,288 | 2 edits, 6 walks | Same | 2 edits, 8 walks |
| 725,526 / 4,194,304 | Wait with cache intact | Same | Same |

- In the fourth row the GPU release covered both deficits, so taking it first kept the CPU preparation. In the fifth row it left 639,242 bytes to find. Going back for those bytes cost two extra walks and released 45,200 more preparation bytes than the single pass.
- For a GPU shortage alone, add an older native photo with decoded samples and no GPU buffer. Use 480 MiB of unrelated GPU storage. Filtering the recency list to entries with GPU storage kept about 106 MB of CPU data and admitted both edits in four walks. Without that filter the GPU pass dropped both photos in five walks. This held with shared and separate accounting.
- Across seven matched pairs, three changed from 46 scheduler ticks to 23 and the other four stayed the same. All 14 outputs matched. An expanded comparison of the release rules covered 30 runs and 60 matching outputs. The tests used the same checked Merrill input twice with a requested 64 × 64 region. They establish decisions and pixel agreement under simulated budgets. They do not measure latency, actual memory refusal or frequency in the desktop workflow.

### When a reader survives eviction

**Scope correction.** A [returned image can share a checkpoint](../../crates/foveonic/src/render/memory_test.rs). The [GUI worker](../../crates/foveonic-gui/src/rendering/worker/mod.rs) includes presented images in its memory report. The trial deliberately omitted a reader. We have no evidence of that omission in a supported workflow. If a host misses an owner, [fix the report at its source](../../docs/architecture/principles.md#prevent-invalid-states-at-the-source). Leave repeated eviction out of the design unless a real case still needs it.

Keep an extra guard on the reduced photo. Omitting that guard from the host report let the scoped GPU inventory fall by 3,421,440 bytes while the device stayed 524,288 bytes short. Two responses gave different results.

- With no more GPU storage available to release, a device recheck avoided losing 2,021,684 bytes of CPU preparation. Both approaches deferred the second edit.
- With another eligible reduced photo, a device recheck led to releasing that photo too. The GPU shortage cleared and both edits ran together. With the extra guard included in the host report, the inventory itself already showed zero recovery from dropping the first photo. Both approaches still discarded that shared entry. Avoiding all unproductive evictions remains open.

Independent review caught an assumption in the first experimental recovery loop. It asked the release helper for a group estimate even on a lone request. The simpler trial returned to the existing fit check after each bounded release. It only inspected the remaining candidates if there was still a shortage. The fourth row above still took four inventory walks. The fifth took ten. Of the two extra walks, one counted the active executions again and one rebuilt the retained inventory before the next release.

- A lone request with the same extra reader and two eligible photos still started 512 KiB over the limit after releasing only the first photo. Rechecking and continuing to the second cleared the shortage. With only the shared photo both trials recorded an over-limit start. The second attempt repeated the wait for released storage. Whether another wait is necessary remains open.
- With separate CPU and GPU budgets, both idle trimming and a direct call to release all eligible GPU storage dropped an older CPU-only photo. Filtering by the requested pool kept it in both cases. The same 3,421,440 GPU bytes were recovered. This comparison called the recovery helper directly without injecting a refusal.

**Proposal for review.** Keep one [policy](../../docs/specs/render-scheduling.md#memory-decisions) and the [existing admission rules](../../docs/specs/render-scheduling.md#admission-and-width).

1. Finish counting before acting. Preserve the device shortage and retained shortage independently through selection, release and diagnostics.
2. When the device is short, consider entries with GPU storage in the existing order. Recheck actual usage after release. For a remaining target shortage, apply the normal trim order for that target.
3. For an additional Viewport edit, wait with the remaining cache intact when releasing it could not make room. A lone wanted request must still release what it can and retire work before running over the limit. Speculative work never evicts.

**Checks and limits.** The final isolated build passed 32 focused ordinary tests and 56 Metal tests, including two research probes. The 14 group cases matched all 28 output hashes and the four lone outputs agreed. The optional image cache estimates were tried separately. These are design trials. Production, maintained tests and the [implementation sequence](#review-and-stopping-point-for-the-design-trial) remain unchanged. The order under mixed pressure remains open. The [timing trial](#what-does-a-second-round-cost) measures the cost of extra rounds without establishing a need for them. The physical 4 GiB run and full change gate remain for implementation.

### What does a second round cost?

**Owner guidance.** Sub-millisecond overhead alone is little reason to complicate the policy.

Time the scheduler's decision for one ready native regional edit, or for the last edit joining a group of two or eight. Keep four reduced photos and three extra readers. Moving the one unshared buffer to first, second or fourth in eviction order changes how many rounds are needed. Time the initial check, then any rounds of selecting and releasing entries and checking fit again. Preparation, rendering and delivery fall outside the timer. The release build queried Metal on every device read and based decisions on engine charges under a simulated separate GPU limit. A successful release closed a 512 KiB shortage by reducing counted use, excluding reusable storage, by 3,421,440 bytes.

Median milliseconds with the queue idle in 24 repetitions per case, rotating and reversing the order. The last column compares two rounds with one within each repetition.

| Edits including candidate | Already fits | One round | Two rounds | Four rounds | Extra for the second |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 0.001 | 0.082 | 0.133 | 0.216 | 0.050 |
| 2 | 0.057 | 0.185 | 0.289 | 0.480 | 0.103 |
| 8 | 0.178 | 0.553 | 0.897 | 1.572 | 0.340 |

With one command buffer clearing GPU storage submitted just before the decision, a lone edit took 1.90 ms for one round and 1.95 ms for two. The first wait dominated the variation. The second wait took a median 1.35 µs with no intervening submission. Two edits made no explicit wait and took 0.186 and 0.289 ms. Other executors submitting between waits could change this.

Restoring just the earlier metadata count in this scheduler prototype raised the two-round decision to 2.63, 5.27 and 9.54 ms for one, two and eight edits. Repeating with the simpler count gave 0.13, 0.29 and 0.90 ms. Both controls ran 12 repetitions per case. Across all three runs the 768 decisions matched the expected releases, waits and outcome. After restoring room, 33 delivered images matched the earlier pixel hash. This checks the decision cost under controlled pressure. It does not measure user-visible render latency. The [simpler count](#where-the-time-went) helped independently of how many rounds ran. Further speed work is deferred.

### Who may evict

**Design trial, 2026-12-21.** A retry can change when a job runs. It must preserve [the job's right to evict](../../docs/specs/render-scheduling.md#admission-and-width). The current [scheduler](../../crates/foveonic/src/render/scheduler.rs) checks that right on first admission and when joining a group. On [allocation refusal](../../docs/specs/render-scheduling.md#gpu-out-of-memory) it puts the job back, then asks for everything releasable without passing along which job asked. This lets a speculative completion discard unrelated photos.

**Observed effect.** Open the hazy coast at one eighth, open the blue parking sign, zoom to a native patch and let the [viewport planner](../../crates/foveonic-gui/src/rendering/viewport_plan.rs) request the rest in the background. Keep the prior frame in history and include the retained frames in the worker's inventory. Return to the coast and add 0.25 exposure. These Metal worker trials used a 4 GiB application target. The test device refused allocations during the first or both background attempts. The numbers describe the edit on return.

| Refusals | Background result | Current scheduler | With eviction permission preserved |
| ---: | --- | --- | --- |
| 0 | Delivered | 0 new source loads, 1 dispatch | 0 new source loads, 1 dispatch |
| 1 | Delivered on retry | 1 new source load, 38 dispatches | 0 new source loads, 1 dispatch |
| 2 | Reported failure after one retry | 1 new source load, 38 dispatches | 0 new source loads, 1 dispatch |

Both the combined policy trial and a small change to the existing scheduler preserved reuse. The smaller trial kept the public image cache and changed no accounting. Both the current scheduler and that trial passed 32 focused ordinary checks, 54 focused Metal checks and eight GUI worker checks. This measures repeated work. Physical 4 GiB behaviour, pixel equivalence for this sequence, latency and the full change gate remain open.

**Which storage can go?** Skipping device cleanup while still retrying also passed the injection cases. In the one-refusal zoom case the test restored capacity for the retry. To see the effect of cleanup, render a third photo first. Leave that idle photo eligible for eviction in both variants. Hold the test device at one capacity through both attempts. Either skip cleanup or free spare buffers and cached uploads and wait for submitted work to retire. Compare runs only at identical starting usage and capacity.

| Idle storage | Test capacity in bytes | Skip cleanup | Reclaim reusable storage and wait |
| --- | ---: | --- | --- |
| 22,288,800 bytes left by a render | 406,598,672 | Failed twice | Delivered on retry |
| 64 MiB synthetic cached upload | 414,987,280 | Failed twice | Delivered on retry |

All three matched pairs per row agreed. The idle photo survived in every case. One preliminary warm control had a higher limit, 409,164,800 bytes, and never needed recovery. These limits came from sampled cold peaks and vary with retirement. The comparison tests the existing cleanup together and says nothing about the cost or individual necessity of each step. A useful implementation candidate passes priority to `make_room`, restricts the release of photo data there and keeps the existing device cleanup. With this variant the planned zoom still returned to a one-dispatch edit without reloading in all three cases.

**Finding the gap.** A temporary Clippy configuration used the same mechanism as the [node checks](../../crates/foveonic/src/nodes/clippy.toml). It reported 18 direct calls to selected trimming and release methods in the core library. Nine were in the scheduler, eight in [memory](../../crates/foveonic/src/render/memory.rs) and one in [the engine](../../crates/foveonic/src/render.rs) to release unused storage. This locates callers. Each caller can still make a wrong decision through an allowed method.

In a diagnostic build, record the priority and decision reached by each test. Count distinct tests, so repeatedly hitting the same path adds no coverage. Of the 54 focused Metal tests, seven retried a viewport job after allocation refusal. Two reached the first speculative admission check. One of those also tried to join another job. None retried a speculative allocation refusal. Forcing one refusal on a speculative job reproduced the eviction in the scheduler alone. The retry succeeded and the second photo was gone. Varying the purpose in the existing [retry test](../../crates/foveonic/src/render/scheduler_test.rs) exposed the same failure. Checking permission at the point of release passed the edit and speculative cases with both one and two refusals. With a peer already admitted, the retry ran alone for both purposes.

**Checking the signal.** The small permission check with device cleanup passed 32 ordinary, 54 focused Metal and eight worker tests. The two existing retry tests now varied the purpose in this copy. In a separate probe, prime a 1 MiB cached upload and inspect the first refusal before the next tick. Skipping cleanup left 1 MiB. Calling the existing final drain freed it but logged `admission`, which assigns the bytes to the wrong bucket in the [profile](../../scripts/profiling/scenario_memory.py). Deriving that reason from the release request freed the same amount, logged `out_of_memory` and delivered on retry. The negative controls stopped at the failing assertions before a retry. This probe avoids a hardware-specific threshold.

**Coverage proposal.** During migration, temporarily list direct calls to the restricted operations. For each policy that changes with a job’s purpose, check which tests reach each decision, including re-entry after an error. Prove missing cases by checking an observable consequence. Keep the behavioural assertions in the existing tests. The [worker test](../../crates/foveonic-gui/src/rendering/worker/mod.rs) that stops after the foreground reply establishes arrival order only for that pair of requests. To prove that background work waits for memory, observe its deferral and then restore room and check delivery.

**Other design checks.** Separate fit loops, a shared loop inferring permission from a missing target charge, and a shared loop with explicit permissions agreed on 14 group decisions and 28 delivered results. Tying permission to a missing estimate makes the two meanings hard to distinguish. Keep the release decision separate from how much memory a speculative delivery needs. A second trim could free preparation after a simulated host and an idle native photo shared a source. The foreground loader transfers that source to the working photo. Establish a real overlapping lifetime before adding handling for this case. On a shared target, releasing every eligible GPU entry can also discard CPU-only photos. The separate-pool result in [the earlier trial](#when-a-reader-survives-eviction) leaves the shared policy open.

**Scope.** The optional image cache had insertions in tests only. The GUI and export hosts constructed it empty. An earlier worker probe also reloaded the photo in a trial without the image cache. That trial changed admission too. Its public API and the [cached images requirement](../../docs/specs/render-scheduling.md#cached-images) are a separate decision. All trials used disposable copies. Production and maintained checks are unchanged.
