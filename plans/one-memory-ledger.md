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
- **The GPU limit belongs to this ledger (owner, 2026-12-04).** GPU and CPU memory are counted separately, as [view planning](./view-planning.md) requires. On a discrete GPU the GPU limit follows the driver's live budget where one is reported (`VK_EXT_memory_budget` on Vulkan, DXGI on DX12). On unified memory one limit covers both, as now. This replaces the GPU limit step in [GPU memory limits](./gpu-memory-limits.md). A 6 GB card is expected to work: jobs that do not fit wait in line instead of running out of memory and retrying.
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
- [ ] Proposed: the first job in a tick trims caches until its learned peak fits before it runs, and runs anyway only if trimming cannot make room, so progress is still guaranteed. Today it always runs uncounted, as [render scheduling](../docs/specs/render-scheduling.md) requires.
- [ ] Whether learned memory is kept between launches. Decided by measurement: compare a fresh launch with remembered values by retries after running out of memory and time lost to cautious estimates (owner, 2026-12-04).
- [ ] When one job's peak cannot fit even alone. First lower the peak without changing output: release buffers at their last read and reuse them in place, or recompute cheap stages instead of keeping them. Rendering in smaller regions is the general fallback. Half-float intermediates would halve memory but change output. Goal (owner, 2026-12-04): one full native render fits in 2 GB of GPU memory, as a measurement compared before release, not a gate. Today a native sd Quattro peaks at about 2.0 GB and a DP3 at about 1.9 GB.
- [ ] The `memory.target_bytes` trace counter reports each trim's limit, not the target. Rename it with this work.

## Steps

- [ ] Measure first, on the 6 GB Linux card, a Mac and Windows: log the three numbers beside per-node attributed bytes while the failing render-worker tests run. Find how much the display and other processes take, whether the budget moves during a run, which nodes set the peak, and how far over the budget runs go.
- [ ] Every GPU allocation the app makes is counted and caught through the one owner-tagged allocator, so running out of GPU memory never panics. This covers storage, outputs, uploads, uniforms, readback staging, the display path and egui-wgpu's GUI textures in the vendored copy. Upload staging moves from `queue.write_buffer` to the app's own staging buffers. Allocations inside wgpu and the driver, such as pipelines and bind groups, stay inside the margin.

## Progress

Measurement only, with no change to admission, scheduling or pixels.

- [x] Each node the executor runs gets an execution context bound to its owner, and node modules allocate only through it (`ctx.storage`, `ctx.output`, `ctx.upload`, `ctx.uniform`). They cannot reach the device or the creation functions. Inline arms that produce a fixed-size output create it from the declared size. Every other output is retagged to its declared name when it returns. A pass-through keeps its producer's owner.
- [x] Code outside nodes charges fixed owners: spare storage, cached uploads, upload staging, readback, profiling queries, the floating view textures and uniforms, picks, scopes, export, preparation and calibration.
- [x] Bytes an owner lets go stay counted to it until the submission that last used them retires, read from the submission ledger. Storage handed to spare counts to its last user until then. An upload's staging counts as held until a submission carries its copy, then in flight until that retires. A wait carries any staged copy that nothing else submitted.
- [x] Every resource the engine creates goes through the one allocator inside the out-of-memory scope, including uniforms, readback staging and timestamp queries. Full memory fails the work with `OutOfGpuMemory` instead of panicking. Timing is diagnostic, so it is skipped instead. On an M1 Pro the scope costs about 1.5 to 2 µs per uniform, against about 9 to 18 µs to create one.
- [x] One device-memory reader per backend: Metal (`recommendedMaxWorkingSetSize`, `currentAllocatedSize`), Vulkan (device-local heap sizes, and `VK_EXT_memory_budget` where wgpu enabled it) and DX12 (`QueryVideoMemoryInfo` and dedicated video memory). Each reports this process's usage. The Metal reader ran on an M1 Pro. The Vulkan reader passed its check on the Linux RTX 3050 (media-box) at bb0f9ed, without printing its values. The DX12 reader compiled on the Windows RTX 3090 (gaming-box-win) at bb0f9ed, but its check ran in a shard assigned to a Mac, so it has not run on Windows. The check now prints what it reads.
- [x] Output: `gpu_memory.*` trace counters after each node, per-owner held, in-flight, peak and at-peak bytes in the profile's `gpu_memory`, an untracked figure (device usage less what the engine counts), and one JSON line per graph run to the file named by `FOVEONIC_GPU_MEMORY_LOG`.
- [x] Not counted: the GUI's thumbnail, browser and preview textures, its own uniforms and egui-wgpu's textures. The owner treats them as other, inside the untracked figure, with no egui hook (owner, 2026-12-04). The next slice routes our GUI code through the engine and removes `Engine::device()`.
- [ ] The display texture's charge ends with its `ImageTexture`, but views and bind groups the GUI made from it can keep the texture alive longer. This belongs with the GUI work above.
- [ ] The DX12 reader creates a DXGI factory on each read, which runs after every node while tracing. Keep the adapter once it can be measured on Windows.
- [ ] The Vulkan reader checks the instance's API version, not the physical device's, before the memory-budget query. `VK_EXT_memory_budget` requires the properties-2 query, so this is safe in practice. On an integrated GPU the device-local heap can be system memory shared with the CPU, so its size overstates what the GPU alone may use.
- [ ] Compare latency against the base before release. Each release and report takes the ledger's lock and the books' lock. Charging takes only the books' lock.
- [ ] Run the measurement on the three hosts.
