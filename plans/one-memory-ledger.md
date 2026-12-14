---
summary: "Hold derived products in memory stores that share one ledger, so one budget and one trim order replace the fixed splits and per-cache trim rules."
---

# One memory ledger

**Next** — Review the [6 GB mixed-camera run](#recheck-after-reducing-quattro-working-memory-2026-12-12). The retry recovered the allocations. Decide with the owner whether to release spare buffers that admission counted as free but the next upload could not reuse.

**Review goal** — The review identifies what is counted, any uncharged storage, and the recovery and comparison evidence for each affected backend.

Owner direction, 2026-12-03. The original goals below predate the implementation. See [the combined work](#the-memory-chain-combined-2026-12-11) and later checks for progress. Requirements live in [render scheduling](../docs/specs/render-scheduling.md), [browser previews](../docs/specs/browser-previews.md) and the [disk cache](../docs/specs/disk-cache.md). Related plans: [GPU memory limits](./archived/gpu-memory-limits.md) and [one reader of an original](./archived/one-original-reader.md) for the earlier disk work.

## Goal

The memory setting is one number, but today several caches divide it by fixed rules and trim by their own. A photo's stages, a browser thumbnail and a displayed image cannot be weighed against each other, so one cache can drop what is expensive to rebuild while another keeps what is cheap.

## Decisions

- **Two caches overall.** The disk cache is read-through and holds parts of originals. Memory is get-or-compute and holds derived products. Both hold immutable products keyed by what they came from.
- **Memory has several stores but one ledger, so one budget and one trim order.** Today's stores are the working set (graph stages, preparations, uploads), the browser thumbnail textures (a fixed quarter of the memory setting), up to eight larger previews, and the displayed-image cache.
- **Each store keeps its own entries on its own thread.** It reports their bytes and offers its evictable entries to the ledger, each with a recreate cost and a likelihood of use. The ledger decides, and the owning thread drops entries on its next turn. This removes the fixed splits and the per-cache trim rules.
- **The ledger counts in-flight render memory and upload staging.** Today a render's own storage and each upload's staging copy are not counted: a native edit peaked 0.5–0.7 GiB above the count at a 3 GiB target.
- **The GPU limit belongs to this ledger (owner, 2026-12-04).** GPU and CPU memory are counted separately, as [view planning](./archived/view-planning.md) requires. On a discrete GPU the GPU limit follows the driver's live budget where one is reported (`VK_EXT_memory_budget` on Vulkan, DXGI on DX12). On unified memory one limit covers both, as now. This replaces the GPU limit step in [GPU memory limits](./archived/gpu-memory-limits.md). A 6 GB card is expected to work: jobs that do not fit wait in line instead of running out of memory and retrying.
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
- [x] The unified-memory default: one combined target of 4 GiB, raised from 2 GiB (owner, 2026-12-10, [below](#the-unified-default-2026-12-10)).
- [x] The first job in a tick releases cache until its estimated peak fits the limits before it runs, and runs anyway, alone, only if releasing cannot make room, so progress is still guaranteed (2026-12-05, below). It still runs beyond the target, which describes the steady state. Since 2026-12-10 it releases spare storage too and waits for released memory before running over the limit ([GPU out of memory](#gpu-out-of-memory-2026-12-10)).
- [x] Whether learned memory is kept between launches. Not for now: learned estimates stay in memory, since they converge within a render or two (owner, 2026-12-10, [below](#owner-decisions-2026-12-09-and-2026-12-10)). Revisit if a fresh launch measurably loses time to retries or cautious estimates.
- [ ] When one job's peak cannot fit even alone. First lower the peak without changing output: release buffers at their last read and reuse them in place, or recompute cheap stages instead of keeping them. Rendering in smaller regions is the general fallback. Half-float intermediates would halve memory but change output. Goal (owner, 2026-12-04): one full native render fits in 2 GB of GPU memory, as a measurement compared before release, not a gate. Today a native sd Quattro peaks at about 2.0 GB and a DP3 at about 1.9 GB.
- [x] The `memory.target_bytes` trace counter reported each trim's limit, not the target. It now reports the target, split by side beside a discrete GPU (2026-12-05).

## Steps

- Baseline before per-node learning. We compared admission estimates with attributed peaks in bytes per megapixel for each node and checked waits, releases, churn and out-of-memory retries ([memory per step](../docs/profiling.md#memory-per-step)). The scenario ran on an M1 Pro with two Merrill photos (2026-12-09): generic estimates were 1.2 to 7 times the attributed node peaks, and Sharpen, ColorDq and Tone showed almost no allocation of their own against estimates of 44 to 176 MiB, perhaps because their outputs reuse spare storage. Both sides count a node's scratch with its outputs until it returns them. A graph added up to 0.93 of its estimate, often under a tenth, since it reuses spare storage that admission leaves out. Only a 128 MiB target made jobs wait, five times for 29 ms in all, with no cache released to admit them and no out-of-memory retry. The process peak was about 1.2 GiB, during setup. Later [Linux and Mac measurements](#learned-per-node-estimates-2026-12-10) cover a different workload.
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

Replayed the Automatic cache workflow from the temporary stress harness on an RTX 3050 with 6 GB. This workload uses five Merrill and three Quattro originals (DP0, sd and sd H), eight native photos, import in the background and no disk cache. A temporary diagnostic recorded the failing allocation before the retry. Main (`fdb323a6`) and the [Quattro changes](./width-and-host-performance.md#quattro-working-memory-and-sparse-repair-2026-12-12) each passed five of five trials, with one recovered shortage every time.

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
- [x] **Outputs scale by their planned size, not the input's pixels** (owner-confirmed 2026-12-10). An output's planned size is its declared size: the extent the node's call parameters give it, times its image description's bytes per pixel. In the memory logs of the earlier stress runs, output bytes per input megapixel varied within one kind by up to 38 times: ImageRegion 0.28 to 10.6 MiB/MP, StitchLayers 0.1 to 11.4, Texture 0.2 to 15.3, Banding 1.7 to 11.4, CodeCrop 0.7 to 6.9. Crops, regions, resampling and optional outputs make the ratio vary. A first run on a small crop would then teach too little for a whole photo, and a learned largest ratio would overestimate every crop after it. The plan already sizes each output exactly from its declaration, which [render nodes](../docs/specs/render-nodes.md) makes the one source for memory planning. So the learned output figure is what a run returned per planned byte: 1 for a fresh output or an input rewritten in place, up to 1.5 for a spare buffer larger than asked. A pass-through such as ImageAlias is not learned (below), so it keeps the zero its audited contract gives.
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

- [x] **The unified-memory default is 4 GiB** (`DEFAULT_COMBINED_TARGET_BYTES`). The discrete default (4 GiB of system memory and the GPU limit) and the browser build's fixed limits are unchanged. The [interactive-rendering goal](../docs/specs/interactive-rendering.md) becomes about 4 GB steady and 6 GB peak on a 16 GB machine.
- [x] **A memory cache size the user chose keeps loading as that number, 2 GiB included.** Main's [saved-file migrations](../docs/specs/saved-file-migrations.md) already give this: settings live in `settings.v1.json`, and only the step from the unversioned `settings.json` of 0.10 and 0.11 reads a saved 2 GiB as Automatic. The branch's own `format_version` field, written before that landed, was dropped when the memory chain was combined (2026-12-11). Test: `a_saved_2_gib_memory_cache_stays_a_choice`.
- [x] **Thumbnails keep 512 MiB under Automatic** (`DEFAULT_THUMBNAIL_BYTES`, its own constant rather than a quarter of the combined default), natively and in the browser.
- [x] **One memory description per device.** `DeviceMemory::pool` (`MemoryPool::Shared` or `MemoryPool::Separate`) is decided once in `device_memory::with_build` and replaces the `unified` flag. The target, the GPU limit and the recycler's idle limit read only that ([render scheduling](../docs/specs/render-scheduling.md#goals)). A bandwidth distinction, if it ever matters, is measured and added to the same description.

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
- [x] **Resolved by [defect sets](./archived/defect-sets.md): Directional's mask had no image description,** so the plan sized it at the widest layout, 16 bytes a pixel, and overstated the memory released after General by about 230 MiB on a Quattro. The mask is now a packed two-bit map, and the plan sizes `DefectMap` outputs at their own byte length, `defect_set::map_bytes`: ceil(width / 16) × height × 4 bytes.
- [ ] **Open: General's in-place mask is learned as scratch.** `own_or_copy` transfers the mask to the running node, so its run counts the mask in its peak, while the plan also counts it as held until General releases it. General is therefore estimated about one mask (78 MiB on a Quattro) above what it adds, where before it really allocated that copy. The error is a safe overestimate, and only when General owns the mask outright. When something else holds the mask, General copies it and the estimate is right.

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
