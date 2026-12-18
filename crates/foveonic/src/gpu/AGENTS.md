---
summary: "GPU internals register node shaders and protect storage ownership and recycling."
---

# GPU resources

The [device facade](../gpu.rs) owns submissions, transfers, tracing, and readback. The [registry](./registry.rs) collects shader modules from their owners. The [build](../../bindings.rs) discovers compute functions in the assembled WGSL. Use qualified names for diagnostics and keep pipeline indices inside the GPU layer. Shared presentation sampling shaders and the precise arithmetic prepended to kernels that call it live in `shaders/`.

Keep raw buffers inside the GPU/storage layer. Reads borrow tracked ownership and writes require exclusive guards through submission. Released storage is recycled only after its last owner drops it, and only while a render job runs.

The device keeps work-done, mapping and device-lost callbacks until a poll runs them. A callback must not own anything that owns the device, or the device outlives its engine. Refer to such owners weakly.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[attribution.rs](./attribution.rs)** Charges every GPU resource the engine creates to the owner that asked for it. Bytes an owner lets go stay counted to it until the GPU work that used them retires. Each node run is an owner of its own, so the books also keep the most each node kind took: outputs per planned byte, scratch per pixel of its input.
- **[completion.rs](./completion.rs)** Paces polling for GPU completions and waits for buffer mappings while parking the caller outside wgpu's device locks.
- **[context.rs](./context.rs)** What one owner's work may do on the GPU. Every resource created through a context is charged to its owner. The executor gives each node run a context of its own, so node code never names an owner and the device learns what each node kind takes without the node's help. Code outside the nodes takes a context with its fixed owner.
- **[device_memory.rs](./device_memory.rs)** Reads what the device reports about its memory. wgpu does not expose these numbers, so each backend has a small reader through wgpu's backend access, and nothing outside this module knows which backend it is on. The engine's GPU limit is derived here from what the device reports.
- **[diagnostics.rs](./diagnostics.rs)** Resolves bounded capture-only GPU timestamps asynchronously on the device's normal polling path.
- **[field.rs](./field.rs)** Compiles optional color-field kernels lazily and reflects their exact guarded resource access.
- **[kernels.rs](./kernels.rs)** Provides the kernel identities and shader sources assembled by the build.
- **[ledger.rs](./ledger.rs)** Tracks every engine submission on one device from admission to retirement, admits each against its tier's allowance and learns what work costs.
- **[pipelines.rs](./pipelines.rs)** Builds device pipelines from the registered kernel sources and entry points.
- **[reflection.rs](./reflection.rs)** Reads the resources used by a single compute entry point for build and test checks.
- **[registry.rs](./registry.rs)** Combines explicit shader modules owned by each processing domain for the build.
- **[scheduling.rs](./scheduling.rs)** Groups submitted graph steps into ticks. Each tick waits for the tick before it, so one tick of work stays in flight and the GPU does not idle while the next step is prepared.
- **[storage.rs](./storage.rs)** Prevents a later GPU write from changing an image that still has readers, and recycles released storage within active renders and across consecutive renders.

<!-- INDEX:END -->
