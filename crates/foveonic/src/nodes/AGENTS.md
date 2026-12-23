---
summary: "Processing nodes group sensor corrections, color and monochrome reconstruction, and finishing with their shaders and tests."
---

# Processing nodes

Keep algorithm preparation and GPU operations together. Leave [camera metadata interpretation](../../../../docs/specs/render-nodes.md#camera-metadata) to family code. Pixel arithmetic belongs in the adjacent WGSL files. Recipes choose operation order in [render/recipes](../render/recipes/AGENTS.md), while [graph operations](../graph/AGENTS.md) define typed connections and output identities.

Share operations where sample meanings and algorithms match. The monochrome group owns dedicated sensor-layer mixing and filtering. It must not reuse color reconstruction merely to desaturate its result.

List each shader module once in the domain’s `shaders.rs`. The [registry](../gpu/registry.rs) imports the domain. In [color](./color/shaders.rs), `shader!(code_gain)` reads `code_gain.wgsl`. The build discovers its compute function `main`. [CodeGain](./color/code_gain.rs) expands `crate::gpu::bindings!(color::code_gain)` inside a local `shader` module with its Rust uniform types in scope, then dispatches `shader::Main`. [RootDetail](./finish/root_detail.rs) uses the same pattern for the joint `RootMap` entry, the single-output entries `RootRgb` and `RootMono`, and both filter passes. Adding a pass to that module takes a WGSL function and a Rust call.

List shared helpers in order after the module name. Keep compute entries out of helpers. An unused generated handle can indicate that an entry leaked into another module. Check the assembly before removing the warning. Append a private file with entries using `.part(...)` as in [Color Editor](./finish/shaders.rs). Functions use snake case and need distinct names only within their module. Choose a module name distinct from its domain. Separate modules when compilation or binding policies differ.

Generated calls check scalar and vector fields, nested records and tightly packed fixed arrays against the Rust uniform. [RGB despeckle](./sensor/rgb_despeckle.rs) keeps named fields of different scalar types in their original order. [Advanced Color](./finish/advanced_color.rs) passes an array of range records without repacking their fields. Match field names, lengths and stride. [Ratio](./color/reconstruction.rs) uses one generated call per pass. The GPU context records actual launches, including repeated calls and batches. Leave timestamp allocation, grouping and collection to the engine. Column passes each band’s cell dimensions and a separate block grid to generated calls.

Use `.dispatch(ctx)` when one invocation covers each cell of the inherited input grid. When the kernel covers a different grid, pass its dimensions in cells to `.dispatch_over(ctx.gpu, extent)` as in [CodeCrop](./finish/code_crop.rs). The generated call uses the shader's workgroup size. A quarter turn of a wide image can leave rows unwritten if launched over the input. [Pooling](./sensor/pool.rs) dispatches over the logical cells because the edge cells fill the padding. When excess invocations would simply return, check the launch size as well as the pixels.

Use `.dispatch_groups(gpu, groups)` only when the algorithm specifies workgroups directly, as in [one group per ordered repair](./sensor/ordered_blue_repair.rs). For explicit cell grids outside a graph invocation, use `.dispatch_over(gpu, extent)` with the same generated call. The [calibration passes](./sensor/calibration.rs) serve both cap training and the photographic graph.

The build generates calls for ordinary modules automatically. ColorField batches hold one exclusive resource borrow until submission. The build supplies slot access and group widths for these lazy kernels. Modules using storage textures or training’s special storage layout request just the kernel handles. Derive expected GPU stage names from the handle’s `.label()`. Renaming a module or entry changes its diagnostic name and cost key.

The [node lint](./clippy.toml) rejects direct calls to the GPU context’s `dispatch`, `storage` and `output_storage` methods in production nodes. The change gate runs it separately from the browser platform lint. To run it from the repository root, use the command below. The command sets the default level outside nodes. [This module](./mod.rs) raises it to an error inside nodes. After renaming an underlying method, verify the matching rule with a temporary direct call.

```sh
CLIPPY_CONF_DIR=crates/foveonic/src/nodes cargo clippy --locked -p foveonic --lib -- -A clippy::disallowed_methods
```

For mixed parameters that affect every output, derive [`NodeParameters`](../recipe.rs) on the effective inputs as in [Tone](./finish/tone.rs). Keep dispatch-only values outside that struct. Build variable-length tables in local vectors and convert them to `Shared<T>` after the last adjustment. The derive accepts shared tables and rejects vectors. Keep fixed-length data in arrays where practical. Check [cache identity](../../../../docs/specs/render-nodes.md#cache-identity) separately for outputs that depend on different fields.

Use `ctx.read(port)` for the input and its image description when the algorithm needs information such as nominal white. Declare an input that becomes an output with `rewrite`. If an input becomes private working storage, use `scratch_input` and `ctx.scratch_from` as in [general blue repair](./sensor/ordered_blue_repair.rs). Check each input with and without another reader.

When migrating scratch, follow the [node memory guide](../../../../docs/architecture/node-memory.md). Use the same typed slots for sizing and binding. Check the requested subsets against actual allocation activity before marking the declaration complete.

For private data that starts with CPU values and changes on the GPU, use `upload_scratch` as in [chroma clusters](./sensor/chroma_clusters.rs). Shared uploads must stay immutable. Declare temporary planes with `b.plane` on the inherited or explicit grid and request each with `ctx.acquire`, as in [recursive chroma smoothing](./color/chroma.rs). Choose the required initial contents for each plane. Use `InitialContents::Zeroed` when the algorithm relies on zeros. Use `InitialContents::Unspecified` only when every value is written before use. Exercise actual reuse with dirty planes as in the [photographic tests](./finish/photographic_test.rs). Compare submissions as well as dispatches because a clear adds a submission.

Pass private planes by value into their last consumer. When a helper accepts flattened elements, check the expected dimensions with `ReadBinding::check_size` before dispatch. A [scalar plane](./finish/resample_test.rs) and RGB samples both bind as floats. A byte count cannot detect swapped axes. Keep logical grids at the graph boundary.

Inputs inherit the invocation grid. If the algorithm was prepared for fixed dimensions, call `builder.require_extent` once in `describe_ports`. Use `builder.input_grid` when one input has different dimensions, as in [BlueRefresh](./sensor/blue_refresh.rs). Binding checks dimensions and logical bytes before execution. Keep algorithm-specific checks such as the even dimensions needed to double a mask.

For a node returning an unchanged input alongside a filtered output, [ChannelNoise](./color/channel_noise.rs) shows how to forward the source and skip filtering when only that source is needed. Declare its storage alias for the planner.

For architecture migration batches, use the [kernel migration checklist](../../../../plans/self-contained-nodes.md#kernel-migration-checklist) to find shared fixes and record exceptions.

Follow the [node memory guide](../../../../docs/architecture/node-memory.md) when adding a node or changing its allocations. Consult the [optimization log](../../../../docs/optimization-log.md) when reviewing node allocations or writing multi-pass shaders.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[color/](./color/AGENTS.md)** Color nodes own camera modes, noise preparation, tiled reconstruction, pattern conditioning, and ColorDQ.
- **[finish/](./finish/AGENTS.md)** Finishing nodes prepare tone and resampling beside sharpening and encoding shaders.
- **[monochrome/](./monochrome/AGENTS.md)** Monochrome nodes mix sensor layers before dedicated filtering, column correction, signed detail, and neutral gain replication.
- **[sensor/](./sensor/AGENTS.md)** Sensor nodes prepare calibration and original-layer corrections before reconstruction.

### Source files

- **[mod.rs](./mod.rs)** Groups photographic operations by sensor correction, color or monochrome reconstruction, and finishing.

<!-- INDEX:END -->
