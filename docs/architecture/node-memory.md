---
summary: "Choose how to estimate a render node’s GPU memory, starting with its declared outputs and input support."
kind: how-to
read_when: "Read when adding a node, changing its allocations or investigating a memory estimate."
---

# Estimating memory for a render node

The node describes its work. The engine measures allocations, learns from completed runs and decides which jobs fit together. Start with what the graph already knows. Stop when the estimate works across the requests the node serves.

For example, Dehaze returns a fixed 32-byte analysis. Its first-run scratch estimate includes buffers for the selected analysis resolution and method. A small result can still require an image-sized working set.

The [current engine](../specs/render-nodes.md#memory) learns by node kind. It scales returned capacity by declared output bytes and scratch by input pixels. The order below guides design decisions. Alternative working sizes, allocation tags and learning peak memory directly are still experimental.

## Before marking a node migrated

Start from a [typed node](../../crates/foveonic/src/nodes/finish/root_detail.rs). Declare each output once, then request storage with its handle. The same declaration supplies the size to the planner and allocator. The exhaustive [storage layout](../../crates/foveonic/src/graph.rs) gives each data type an exact logical length at the resolved grid. Only overflow prevents sizing it. The layout cannot tell whether the declared grid matches the algorithm. If the node has to repeat the byte calculation or modify a shared check to get an ordinary output through, investigate the [interface](./principles.md#justify-each-design-choice) before adding a workaround.

For a same-grid rewrite, declare the input and output together with `builder.rewrite`. Connect the pair through `.input()` and `.output()` in the recipe. Call `ctx.rewrite` before changing pixels, or `ctx.forward` to return an unchanged input. See [blue cluster repair](../../crates/foveonic/src/nodes/sensor/luma_cluster.rs).

When both kernels already exist and every sample is written, [Residual RGB](../../crates/foveonic/src/nodes/color/residual_finish.rs) shows how to use `ctx.rewrite_or_output`. A separate source binding means the original must survive. Write the entire destination directly from that source. With no separate source, use the in-place kernel. Check device copy bytes and the profiler’s forced copies with both requested and cached originals.

When a rewrite changes the meaning of the stored values, declare both ends with `builder.rewrite_as`. [Packed Lab](../../crates/foveonic/src/nodes/color/packed_lab.rs) uses one kind with RGB and Lab variants. The graph checks the variant at each connection. Both grids and logical byte counts must agree. Exercise both directions with retained inputs and with the last read available. Use a fresh engine to test cold estimates because test executors share learned costs.

Use `builder.transform` for an input and output of the same kind when preparation decides between forwarding and allocating a separate result. For a single pair, place the result in `Unary { image }`. When a node needs another input, declare it beside the pair as [sharpening](../../crates/foveonic/src/nodes/finish/sharpen.rs) does for detail. [SpatialColorGain](../../crates/foveonic/src/nodes/color/spatial_color_gain.rs) forwards identity gains and computes active ones. Use the same predicate in [`Operation::storage_alias`](../../crates/foveonic/src/graph/operation.rs). Report the input and output slots that share storage. Test a cached input before and after learning an active run. The forward should reserve no additional storage and release no cached bytes.

Declare a prepared input grid once with `builder.require_extent` when the algorithm assumes one. Ordinary inputs inherit the invocation grid. Use `builder.input_grid` for exceptions such as [doubled blue samples](../../crates/foveonic/src/nodes/sensor/blue_refresh.rs). Binding checks the planned and stored grids and the logical length of every input, including a rewrite, before transferring ownership. Include a transposed grid with the same byte count in the test. [NoiseBase](../../crates/foveonic/src/nodes/color/reconstruction.rs) uses the reduced sensor grid for both context inputs and the stored rectangle for local filtering.

The last reader of a graph value may still share the GPU allocation with a cache entry or another value. The engine checks the allocation guard before granting write access. Budget for a possible copy of the logical bytes. A successful transfer owns the allocation’s full capacity, while an unchanged input keeps its previous owner.

Check the [node contract](../specs/render-nodes.md#conformance) for every output. Use shared checks for recurring rules. Record the following evidence with the slice.

| Check | Evidence |
| --- | --- |
| Logical size | Resolve each port at a known extent. Compare its byte length with an independently calculated example. Include packing boundaries, odd sizes, fixed tables or alternate grids where applicable. No output can rely on a planning estimate. |
| Geometry and support | Check whole and regional results across the supported scales. A compact output can need a larger input region. A tiled output uses its packed dimensions. |
| Allocation | Obtain new storage from the typed output handle. For example, use `ctx.output(ports.detail)` or `ctx.zeroed(ports.mask, label)`. Use the node context for private temporaries. Compare requested lengths separately from buffer capacity. |
| Ownership | Identify pass-through and rewrite paths. Check the last reader and a retained input. A shared buffer counts once. For private scratch, [trace the last use and release](../profiling.md#trace-gpu-buffer-lifetimes) across dispatches. |
| Requests | Exercise optional inputs, each distinct output layout, joint requests and partial cache hits where applicable. Verify the results against separate renders. |
| Per-output demand | Use `ctx.needed(&ports.image)` or the corresponding handle before work that serves only that output. Compare allocations and dispatches for separate requests, joint requests and partial cache hits. Verify that unrequested results are released and cached siblings stay unchanged. Record any extra work that remains and why. |
| Profiling | Match measured runs to planned nodes as described below. Record missing observations, including pass-throughs, separately from prediction errors. Check whole-job latency and memory. |

When one output forwards an input, reserve only the other requested allocations and extend the original storage through the last reader. Check the empty workload with and without the other output. On an active workload, caching a large output may turn that whole allocation into scratch while the node computes a small companion output. Measure each partial hit separately.

Choose trace cases from the control flow. Find conditions that skip a later use of scratch. Include a request on each side, including partial cache hits when they change which work runs. For example, joint Merrill tile and edge requests reuse raw tiles as prefix storage. Requesting only `noise.edges` skips the local mean that uses that storage. Varying scale alone never tests that difference. Record branches the traces did not exercise.

For example, Phase Extraction on a 5 × 3 cell grid produces 180 bytes of RGB and a 10 × 6 blue plane of 240 bytes. Triplet input keeps the 180-byte RGB result and produces a 5 × 3 blue plane of 60 bytes. Either choice can have a valid scalar layout. The example checks which grid the node actually needs.

## What explains the allocation?

Start with declarations. Steps 2 to 4 guide engine experiments after those declarations are verified. A node author need not provide a prediction formula or tag.

1. **Check output sizes and input support.** Give each output its actual layout and extent. If an output shares the first input’s storage, [identify that alias](../../crates/foveonic/src/graph/operation.rs) so the planner can follow its readers. Check the other outputs separately. Declare the [support region](../specs/view-planning.md#rendering-a-rectangle) each input needs to produce it. Banding returns one four-float entry per working-grid row when asked for its table. Fitting that small table still reads the whole working image. For a cropped image, fitting needs full-width rows around the crop. Reuse that support calculation when evaluating the estimate.
2. **Look for a better measure of work.** If input pixels predict scratch poorly, look for dimensions the algorithm already computes. A filter that packs reduced tiles into an atlas can use the reduced tile area times the tile count. Check that this improves predictions across scales and regions before proposing an override.
3. **Separate genuinely different allocation patterns.** If one algorithm still needs very different amounts of memory at the same working size, try a small typed tag derived from the decision that selects the work. Keep it local to memory learning. A tag for every slider value or output combination leaves too few comparable runs to learn from.
4. **Revisit the node boundary.** If the modes select different algorithms, or the graph could independently request, reuse or skip one stage, apply the [node boundary test](../specs/render-nodes.md#what-is-a-node). A conditional dispatch within one algorithm can stay local. Banding can skip applying the offsets when only the table is requested.

## Check a new or changed node

Choose a maintained test that records an estimate for the node. For example, with the [tracked originals](../specs/performance-diagnostics.md#reproducible-test-inputs) in `FOVEONIC_FIXTURE_DIR`, this checks Banding after a crop. It runs the recipe directly, so it can check estimation but cannot show whether the scheduler would admit a second job.

```sh
log=$(mktemp)
FOVEONIC_GPU_MEMORY_LOG="$log" cargo test --offline --release -p foveonic --lib row_table_after_a_patch_matches_a_fresh_whole_render -- --ignored --test-threads=1
```

For a regression check, run the same requests on the previous and changed builds on the same device. Use a fresh log and engine for each order. Keep the engine alive within a sequence so later requests can use what it learned. Cover whole and regional renders, different scales, and separate and joint outputs where applicable. Reverse the order and include a partial cache hit.

Use [the per-run memory log](../profiling.md#gpu-memory-by-owner). Within each graph, match `estimate.nodes` to `runs` by `node` index and check that `kind` agrees. Compare predicted `output_bytes + temporary_bytes` with measured `output_bytes + scratch_bytes`. Record missing estimates or observations as coverage gaps. A cache hit supplies no new measurement, and the engine omits runs that pass an input through as an output. Check execution traces before concluding that a node never ran.

- **First run** (`generic` or `audited`). Check the output declarations and starting estimate. Banding needs image-sized fitting work even when it returns only the small table.
- **Later runs** (`learned`). Check which earlier requests taught the engine that rate. Changing the starting estimate alone cannot correct a learned miss.

Record the request order and the largest shortfall and excess in bytes. Use [a scheduler scenario](../profiling.md#memory-per-step) to check for deferrals or retries. Keep an estimate miss separate from an observed failure to admit or complete a job.

If scratch changes sharply when a different output is returned, compare total peak bytes before adding a tag. Banding releases fitting buffers before allocating the corrected image. Returning the table alone changes how much of the peak counts as scratch even when the peak barely changes. See the [Banding comparison](../../plans/self-contained-nodes.md#learning-peak-memory-across-output-choices) and [tile trials](../../plans/self-contained-nodes.md#learning-from-comparable-work).
