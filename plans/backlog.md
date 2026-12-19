---
summary: "Deferred work has a reason to resume and a link to the evidence that should inform that decision."
---

# Backlog

Start with the [roadmap](./roadmap.md). When a condition below is met, check current behaviour and agree the scope. Move the work into its owning plan when it starts. Historical checklists describe what was known at the time.

## Correctness and coverage

| Revisit when | Work and evidence |
| --- | --- |
| Expanding coverage for [render nodes](../docs/specs/render-nodes.md) | Try stateful property tests that vary regions, scales, edits, requested outputs and cache history. Start on the CPU with graph planning, cache identity and isolation of learned memory between unrelated workloads. Use a smaller GPU sample to compare crops with whole renders, cached with fresh results and shared outputs across request sets. Save the seed and shrink reproducible failures to a minimal sequence. |
| A regression or solver test needs a value that later dispatches overwrite | Revisit [dispatch observation](./self-contained-nodes.md#rawcolorblend-diagnostic-trials). First try checking the node result. If that cannot isolate the problem, select a kernel invocation by label or occurrence within one node run and a binding by shader name. Log the actual region and invocation, compare hashes to locate the first divergence or capture a snapshot before the next write. Keep test access independent of graph outputs. Check that disabled capture adds no copies, waits or retained buffers. |
| Any exact comparison fails | Preserve the failing revision, inputs and both executions. Locate the first divergence. Keep strict equality and report the failure even if a later run passes. The [intermittent GPU discrepancy](./archived/gpu-output-mismatch.md) remains unresolved, separately from the deterministic Color Field fix. |
| Extending original-file coverage | Test [SD1 Merrill LOW and damaged samples](./archived/damaged-originals.md), including named errors, logs and continuing a batch after decode failure. Evaluate embedded JPEG rescue separately. Complete the [Classic model and ISO matrix](./archived/classic-coverage.md) for orientation, crop, TIFF and DNG. |
| Reviewing photographic fidelity | Check the historical [processing inventory](./archived/complete-reference-algorithms.md) against current stages before assuming an algorithm is missing. Check [DNG appearance and latitude](./archived/dng-export.md) in downstream editors before assessing compression. |
| Revisiting node storage or input | Review [flags and masks](../docs/architecture/flags-and-masks.md) against the [defect inventory](./archived/defect-sets.md). Check CAMF reads, thumbnail reuse and read versus render progress against the [original reader decisions](./archived/one-original-reader.md#decisions). |
| A suitable display or driver is available | Check [profile changes, compositor fallbacks and redundant passes](./archived/display-color-management.md). Recheck the [Metal failure report](./archived/upstream-wgpu-issues.md) against the pinned backend before the owner files it or changes vendor guidance. |

## Work that needs a measurement

| Revisit when | Work and evidence |
| --- | --- |
| Next review of the typed node interface | Trial [shared input grid validation](./self-contained-nodes.md#shared-input-grid-validation) on representative nodes. Equal byte counts have hidden transposed image and mask inputs in several nodes. |
| Reviewing learned scratch estimates | Replay [inactive to active banding and Speed to Quality dehaze](./self-contained-nodes.md#exact-lengths-for-the-remaining-outputs) with constrained budgets. Compare admission and retries across the transition before changing the learning rule. |
| Extending memory profiling during node migration | Automate the [node authoring checks](../docs/architecture/node-memory.md#check-a-new-or-changed-node) across all operation kinds. Compare the inventory with execution traces and measured runs. Distinguish unexercised kinds, pass-through runs, missing estimates or observations and missing first-run or learned coverage. Mark execution unknown without evidence. Give authors a focused view for a changed node. Compare matched request sequences before and after a change, separating first-run and learned misses. Rank repeated shortfalls and excesses by bytes, link to the reproducing test and request order, and report observed deferrals or retries separately. Include generated sequences when available. Keep estimation errors diagnostic until thresholds are validated. See the [learning trials](./self-contained-nodes.md#learning-peak-memory-across-output-choices). |
| After node migration | Revisit GPU buffer pooling behind the existing node API. Use [declared sizes and ownership](../docs/architecture/node-memory.md#before-marking-a-node-migrated) to measure unused capacity and reuse across nonoverlapping lifetimes. Compare the current whole-buffer recycler with suballocation for temporary storage. Check peak memory, concurrency under pressure and edit latency across mixed cameras and scales. Consider moving live allocations only if fragmentation still limits reuse. |
| Revisiting idle footprint on unified memory | Compare the current [192 MiB idle reserve](../docs/optimization-log.md#count-the-cost-of-creating-large-gpu-buffers) with releasing spare buffers after inactivity and with recycling disabled. Measure active reuse separately from the cost of keeping spare between edits. Measure process footprint while idle, first edit after a pause and sustained slider latency on the same half-scale Merrill and Quattro cases. Separate reclaimable spare from live storage and retained images. |
| Interaction stalls recur | Separate acquisition, presentation and rendering with [loupe traces](./archived/loupe-motion-diagnostics.md). Recheck [regional rendering](./archived/sectional-rendering.md) by camera and scale. The [interactive inventory](./archived/interactive-rendering-follow-ups.md) covers patch builds, staging, cancellation, preparation keys, workgroups and frame gaps. |
| Rebuilding intermediates dominates | Check [reuse across scales](./archived/cross-scale-reuse.md) per output against a fresh render. Consider [disk checkpoints](./archived/disk-warm-cache.md) only after measuring evictions, rebuilds and I/O. |
| A remaining GPU limit or cost is reproduced | Revisit [adapter choice](./archived/gpu-memory-limits.md), or the [earlier measurements](./archived/coherence-cleanup.md#found-later) on steps in flight, warm edits, noise margins and preparation. Keep admission and accounting in the [ledger](./one-memory-ledger.md). |
| Extending the test harness | Check [baseline provenance](./archived/behavioral-testing.md), [one through eight editing targets across families and recipes](./archived/multi-edit.md#memory-work-after-interaction-review) and [manual capture, settling and memory gaps](./archived/performance-diagnostics.md) against the [current inventory](../docs/testing-coverage.md). Preserve cold acquisition when measuring it. |
| Launch overhead matters again | Revisit [shared test sessions](./archived/slider-session-reuse.md) with [startup measurements](./archived/startup-watch.md). Separate cold-start checks and confirm the display stays available throughout a run. |

## Owner decisions

- When the owner schedules undo, revisit the [recorded direction for a shared stream of edits and observations](./app-event-stream.md). Keep history out of the current controls review.
- After the conversion path settles, check which parts of [Finder preview and conversion](./archived/coherence-cleanup.md#features-for-0100) still need work, including the Quick Action.
- At the next [browser trial](./archived/web-build.md#follow-ups), check long tasks during open and compare browsers.
- For [Linux distribution](./archived/linux-packaging.md#slices), the owner decides when to enable Cachix, request the AppImage catalog retest and submit to Flathub.
