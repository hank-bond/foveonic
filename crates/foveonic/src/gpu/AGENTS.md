---
summary: "GPU internals register node shaders and protect storage ownership and recycling."
---

# GPU resources

The [device facade](../gpu.rs) owns submissions, transfers, tracing, and readback. Kernel registration loads shaders from their owning node groups. Shared presentation sampling shaders live in `shaders/`.

Keep raw buffers inside the GPU/storage layer. Reads borrow tracked ownership and writes require exclusive guards through submission. Released storage is recycled only after its last owner drops it, and only while a render job runs.

The device keeps work-done, mapping and device-lost callbacks until a poll runs them. A callback must not own anything that owns the device, or the device outlives its engine. Refer to such owners weakly.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[completion.rs](./completion.rs)** Paces polling for GPU completions and waits for buffer mappings while parking the caller outside wgpu's device locks.
- **[diagnostics.rs](./diagnostics.rs)** Resolves bounded capture-only GPU timestamps asynchronously on the device's normal polling path.
- **[field.rs](./field.rs)** Compiles optional color-field kernels lazily and reflects their exact guarded resource access.
- **[kernels.rs](./kernels.rs)** Registers compute kernels and builds pipelines from the owning node shaders.
- **[ledger.rs](./ledger.rs)** Tracks every engine submission on one device from admission to retirement, admits each against its tier's allowance and learns what work costs.
- **[scheduling.rs](./scheduling.rs)** Groups submitted graph steps into ticks. Each tick waits for the tick before it, so one tick of work stays in flight and the GPU does not idle while the next step is prepared.
- **[storage.rs](./storage.rs)** Prevents a later GPU write from changing an image that still has readers, and recycles released storage within active renders and across consecutive renders.

<!-- INDEX:END -->
