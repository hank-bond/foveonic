---
summary: "Hold derived products in memory stores that share one ledger, so one budget and one trim order replace the fixed splits and per-cache trim rules."
---

# One memory ledger

Owner direction, 2026-12-03. To be specified and approved before implementation. This plan does not authorize implementation. It changes requirements in [render scheduling](../docs/specs/render-scheduling.md), [browser previews](../docs/specs/browser-previews.md) and the [disk cache](../docs/specs/disk-cache.md). Related plans: [GPU memory limits](./gpu-memory-limits.md) and [one reader of an original](./one-original-reader.md), which owns the disk side.

## Goal

The memory setting is one number, but today several caches divide it by fixed rules and trim by their own. A photo's stages, a browser thumbnail and a displayed image cannot be weighed against each other, so one cache can drop what is expensive to rebuild while another keeps what is cheap.

## Decisions

- **Two caches overall.** The disk cache is read-through and holds parts of originals. Memory is get-or-compute and holds derived products. Both hold immutable products keyed by what they came from.
- **Memory has several stores but one ledger, so one budget and one trim order.** Today's stores are the working set (graph stages, preparations, uploads), the browser thumbnail textures (a fixed quarter of the memory setting), up to eight larger previews, and the displayed-image cache.
- **Each store keeps its own entries on its own thread.** It reports their bytes and offers its evictable entries to the ledger, each with a recreate cost and a likelihood of use. The ledger decides, and the owning thread drops entries on its next turn. This removes the fixed splits and the per-cache trim rules.
- **The ledger counts in-flight render memory and upload staging.** Today a render's own storage and each upload's staging copy are not counted: a native edit peaked 0.5–0.7 GiB above the count at a 3 GiB target.
- **The GPU limit belongs to this ledger (owner, 2026-12-04).** GPU and CPU memory are counted separately, as [view planning](./archived/view-planning.md) requires. On a discrete GPU the GPU limit follows the driver's live budget where one is reported (`VK_EXT_memory_budget` on Vulkan, DXGI on DX12). On unified memory one limit covers both, as now. This replaces the GPU limit step in [GPU memory limits](./gpu-memory-limits.md). A 6 GB card is expected to work: jobs that do not fit wait in line instead of running out of memory and retrying.
- **Each node's memory is learned while the app runs (owner, 2026-12-04).** Every GPU resource a render creates is attributed to the node and output that asked for it. The ledger keeps the largest seen per node, since the same node at the same size allocates the same bytes. A node may give a starting estimate for its first run, and a gap closes after a render or two. This replaces hand-written per-operation estimates. The node side is in [render nodes](../docs/specs/render-nodes.md).
- **Memory waits belong to the ledger.** Memory released by finished nodes is counted until its GPU work retires, and work waits only when its planned allocation would not fit. This replaces ResidualRgb's wait for reconstruction to retire.
- **Three numbers per device (owner, 2026-12-04).** The technical limit, what other processes occupy, and the limit we set ourselves. Vulkan reports heap sizes and, through `VK_EXT_memory_budget`, a per-heap budget that already excludes other processes and the display. DX12 reports a budget through `QueryVideoMemoryInfo`. Metal reports `recommendedMaxWorkingSetSize` and this process's allocation. Other processes show only as system memory pressure. Our limit is the smaller of the owner's setting and the live budget less a margin for the display, GUI textures and staging. Where a driver reports no budget (wgpu disables the extension on RADV), heap size less a conservative margin is used.
- **One adapter per backend reads them (owner, 2026-12-04).** wgpu does not expose these numbers through its public API, so each backend gets its own small reader behind one interface, through wgpu's backend access. Nothing else in the application knows which backend it is on.
- **The memory setting differs by hardware.** On a discrete GPU the GPU limit follows the live budget, and the setting can lower it but never raise it, since wgpu does not spill to system memory and anything over the budget fails. The setting then governs system-memory caches. On unified memory the setting stays the one limit, under the system's working-set ceiling.
- **Defaults on a discrete GPU (owner, 2026-12-04).** The GPU limit defaults to the whole card less the margin, which is the live budget less the margin, so the cache may fill the card. The budget is read at every admission, and a smaller budget trims caches. System memory gets its own limit, 4 GB by default.
- The [eviction protection](../docs/specs/render-scheduling.md) rule stays: only the editing photo's restart inputs are protected, and other optional stages are releasable (owner, 2026-12-03).

## Open questions

- [ ] A cost scale that compares thumbnails with GPU stages fairly.
- [ ] Memory-pressure sensitivity. Deferred by the owner on 2026-12-03, to revisit only if swapping still hurts now that uploads no longer zero mapped buffers under the device lock ([optimization log](../docs/optimization-log.md#never-map-an-upload-buffer-while-the-display-presents)).
- [ ] Caps that remain beside the working-set target: the preparation store's eight photographs, the source preparation's 32 entries and the twelve cached uploads. The store's 64 MiB byte cap made six Quattro photographs evict each other's constant tables on every slider value (MacBook q6 drag: mean update gap 260 → 22 ms, and 72 → 18 ordered blue repair builds in a traced drag), so it was removed. The ledger should make the others unnecessary.
- [ ] The unified-memory default: one combined limit raised from 2 GB (for example 6 GB), or a share of system memory under the working-set ceiling.
- [x] The first job in a tick releases cache until its estimated peak fits the limits before it runs, and runs anyway, alone, only if releasing cannot make room, so progress is still guaranteed (2026-12-05, below). It still runs beyond the target, which describes the steady state. Since 2026-12-10 it releases spare storage too and waits for released memory before running over the limit ([GPU out of memory](#gpu-out-of-memory-2026-12-10)).
- [x] Whether learned memory is kept between launches. Not for now: learned estimates stay in memory, since they converge within a render or two (owner, 2026-12-10, [below](#owner-decisions-2026-12-09-and-2026-12-10)). Revisit if a fresh launch measurably loses time to retries or cautious estimates.
- [ ] When one job's peak cannot fit even alone. First lower the peak without changing output: release buffers at their last read and reuse them in place, or recompute cheap stages instead of keeping them. Rendering in smaller regions is the general fallback. Half-float intermediates would halve memory but change output. Goal (owner, 2026-12-04): one full native render fits in 2 GB of GPU memory, as a measurement compared before release, not a gate. Today a native sd Quattro peaks at about 2.0 GB and a DP3 at about 1.9 GB.
- [x] The `memory.target_bytes` trace counter reported each trim's limit, not the target. It now reports the target, split by side beside a discrete GPU (2026-12-05).

## Steps

- [ ] Before per-node learning, measure how far admission's estimates are from the attributed peaks, per node in bytes per megapixel, and what waits, releases, churn and out-of-memory retries the gap causes ([memory per step](../docs/profiling.md#memory-per-step)). This changes no estimate or admission rule. The scenario report exists and ran on an M1 Pro with two Merrill photos (2026-12-09): generic estimates were 1.2 to 7 times the attributed node peaks, and Sharpen, ColorDq and Tone showed almost no allocation of their own against estimates of 44 to 176 MiB, perhaps because their outputs reuse spare storage. Both sides count a node's scratch with its outputs until it returns them. A graph added up to 0.93 of its estimate, often under a tenth, since it reuses spare storage that admission leaves out. Only a 128 MiB target made jobs wait, five times for 29 ms in all, with no cache released to admit them and no out-of-memory retry. The process peak was about 1.2 GiB, during setup. Still to run on Windows and the Linux card.
- [ ] Measure first, on the 6 GB Linux card, a Mac and Windows: log the three numbers beside per-node attributed bytes while the failing render-worker tests run. Find how much the display and other processes take, whether the budget moves during a run, which nodes set the peak, and how far over the budget runs go.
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
- [ ] The DX12 reader creates a DXGI factory on each read, which runs after every node while tracing. Keep the adapter once it can be measured on Windows.
- [ ] The Vulkan reader checks the instance's API version, not the physical device's, before the memory-budget query. `VK_EXT_memory_budget` requires the properties-2 query, so this is safe in practice. On an integrated GPU the device-local heap can be system memory shared with the CPU, so its size overstates what the GPU alone may use.
- [ ] Compare latency against the base before release. Each release and report takes the ledger's lock and the books' lock. Charging takes only the books' lock.
- [ ] Run the measurement on the three hosts.

### Live GPU limit and two totals (2026-12-05)

Admission and trimming now use the limits. Estimates are unchanged: generic three times the output, plus the audited contracts.

- [x] `DeviceMemory::limit_bytes` is the live budget where the device reports one, otherwise the device size, less a margin of a tenth and at least 256 MiB. On Apple silicon the budget is `recommendedMaxWorkingSetSize`, which is fixed. `others_bytes` is the size less the budget, unknown on Metal. Both are traced as `gpu_memory.limit_bytes` and `gpu_memory.others_bytes`, beside the three device numbers. `DeviceMemory::unified` is true unless wgpu reports a discrete GPU.
- [x] `Gpu::memory_now` reads the device once per decision. What the device reports this process using counts as used, so other devices, the GUI's textures and driver memory are counted. Spare storage and cached uploads are left out, as the target leaves them out. Where the device reports no usage, what the engine holds and has in flight stands in. Tests report device memory through `Gpu::report_memory`.
- [x] One ledger, two totals. `MemoryResources` counts the host's exclusive pools on their side (`exclusive_cpu_bytes`, `exclusive_gpu_bytes`). `MemoryTarget::for_device` turns the memory cache preference into the target: one combined total on unified memory (2 GiB by default, under the GPU limit), and beside a discrete GPU a system-memory target (the preference, 4 GiB by default) and a GPU target (the GPU limit, lowered by a preference below it). The preference is now optional, and Automatic is the default in settings.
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
  - **A saved 2 GiB loads as Automatic** (coordinator for the owner, 2026-12-05). It was the default of earlier versions, so keeping it as a number would bring a GPU cap nobody chose. Any other saved number was chosen and stays. A 2048 MB chosen now loads as Automatic too, which is the same on unified memory.
  - **Switching Automatic off starts from what Automatic stands for on the device** (coordinator for the owner, 2026-12-05): the combined target on unified memory, 4 GiB of system memory beside a discrete GPU. The render thread reports it with its memory status. Beside a discrete GPU whose limit is above 4 GiB, that number also lowers the GPU limit to 4 GiB, since one number sets both, so the switch does change the GPU side there.
  - **Usage, not the engine's count, is what the GPU has used.** It includes free space inside allocator blocks on Vulkan and DX12 (up to one 256 MiB block on DX12), so admission is cautious there by about that much.
  - **Running jobs are not checked against the GPU limit between ticks.** Their usage grows into estimates already counted. A budget that shrinks under running jobs is met by the shortage retry.
  - **System memory has a target and no separate ceiling at admission.** Estimates cover only GPU allocations, so a job adds no system memory to check.
  - **Spare storage and cached uploads do not count against the GPU limit**, as they do not count against the target (accepted by the coordinator for the owner, 2026-12-05). The engine reuses them: the next render allocates out of them. Counting them, as first built, made admission near the limit drop spare and evict cache it did not need, then reallocate the same storage on the next frame (independent review, 2026-12-05).
  - **The first job's wait is for all of the engine's submitted work**, exports included, not only its own.
- [ ] **Known gap for per-node learning:** system memory has a target but no ceiling at admission, because estimates cover only GPU allocations. Learned per-node estimates should include system memory so admission can check it.
- [ ] ResidualRgb still waits for reconstruction to retire inside the node. Moving that wait to the ledger needs per-node admission between steps, the next step.
- [ ] The DX12 reader still creates a DXGI factory on each read, now on every trim and one to three times per admission. Measure it on Windows and cache the adapter if it shows.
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
- **The recycler's active cap becomes a fitting function:** spare for the largest running job's learned peak, capped by the room under the GPU limit. First confirm with a cap sweep that larger caps pay off.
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

- [ ] **Freeing spare for a lone job over the limit.** Today's estimates never fit at full resolution, so this frees spare before every such job, though spare does not count as used and freeing it never changes the decision. No test needs it: the second independent review removed it and every test still passed. Measured on media-box above. For the owner: keep it, drop it until learned estimates land, or free spare only when the device's usage including spare nears its budget.
- [ ] **The error reports the driver's budget, not the engine's limit** that decision 2 named. The engine's limit is the budget less a margin, lowered by the preference to 1 or 2 GiB in the field runs, which says less about why the device refused. For the owner to confirm.
- [ ] Eviction-protected editing photos alone held about 3.3 GiB on the 6 GB card, over a 1 or 2 GiB GPU limit set by the preference. Nothing can be released for a lone job then, so it still runs over the limit. Whether protection should give way when protected photos alone exceed the GPU limit, rather than only the target, is for the owner.
- [ ] The engine limit's margin is a tenth of the budget, at least 256 MiB. The driver refused allocations up to 400 MiB under its budget. Whether the margin should grow on Vulkan, or follow the learned peaks, can be decided once lone jobs no longer run over the limit.
