---
summary: "Keep discrete GPUs inside their memory: catch and retry out-of-memory, give GPU memory its own limit, and let the owner choose the GPU."
status: archived
---

# GPU memory limits

The memory ledger took over admission and recovery. Choosing an adapter remains separate. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

Owner direction, 2026-12-02: three layers, each simple and each necessary. A backstop so running out of GPU memory never crashes, a GPU memory limit so the backstop rarely fires, and a GPU selector in settings. On a discrete GPU the default limit uses nearly all of its memory. The render estimates are rough and get better later, separately.

## Why now

wgpu 28 replaced the Vulkan allocator. wgpu 25 ranked every compatible memory type and, when device memory was full, placed a GPU buffer in system memory instead (gpu-alloc 0.6 tries the next type on `OutOfDeviceMemory`). wgpu 30 places GPU-only buffers in device memory only (gpu-allocator 0.28 has no fallback for `GpuOnly`), so a full card fails `create_buffer`. Nothing caught that failure: it reached the device's uncaptured-error handler, which panics in the app. On the 6 GB RTX 3050, `every_family_renders_identically_at_every_width` (four families, up to eight jobs together, an 8 GiB target) passed on wgpu 25 with the test process at about 4.3 GB and failed within 3 s on wgpu 30.

## What the code does today

These were checked in the source on 2026-12-02 before any change.

- The memory target is the "memory cache" preference (2 GiB by default) and nothing scales it. It sums CPU memory, GPU memory and the frontend's textures into one number, so it cannot keep GPU memory inside a card.
- Admission is peak-aware: a job joins others only when retained memory plus every admitted job's estimated remaining peak fit the target. The first job always runs and its transient peak is not counted. A job without an estimate runs alone.
- Estimates cover logical buffer sizes only. About ten operations have audited contracts. The rest assume temporaries of three times their output.
- Trimming needs the working set, which only the scheduler holds between steps. Code inside `Gpu::storage` cannot free cache. Freed buffers return only after the GPU finishes the work that used them.
- wgpu 30 reports a failed `create_buffer` or `create_texture` to an error scope synchronously, without losing the device. `create_buffer_init` panics inside wgpu when its buffer fails. A failed `write_buffer` staging allocation loses the device, but staging falls back to system memory.
- wgpu reports no VRAM size. `MemoryBudgetThresholds` compares this process's heap usage with the driver's per-process budget, which accounts for other programs. It needs `VK_EXT_memory_budget` on Vulkan, which wgpu disables on RADV.
- No adapter selection exists. The engine shares egui's device.

## Steps

- [x] **Backstop.** `Gpu::allocate` wraps resource creation in an out-of-memory error scope and returns `OutOfGpuMemory`. Storage, uploads, the packed sensor upload and the floating view texture use it. Uploads create their buffer mapped instead of calling `create_buffer_init`. Uniforms (small, made constantly), readback staging (system memory) and GUI textures are unchanged and would still panic. `report_failure` passes the error through unwrapped, like the other errors that drive scheduling, and the GUI still reports a final failure. The scheduler retries a target once when it runs out at admission or in a step. It frees every cache that running jobs and eviction-protected photos do not hold, while the failed execution still guards its photo, then queues the job again. The scheduler keeps the retried target, so a job resubmitted after its photo is reloaded cannot retry again, and the target runs only alone. A second shortage fails that job. Checked with `a_job_out_of_gpu_memory_retries_once_and_then_fails`, which simulates one and two shortages on a photo that is not eviction-protected (it fails if cache is freed after the job lets go of its photo), and `a_job_retried_after_a_gpu_memory_shortage_runs_alone`.
  - Not used: wgpu's `MemoryBudgetThresholds`. Refusing resources at a share of the driver's budget also applies to uniforms and GUI textures, which are not caught, so it would make them fail sooner. Reconsider it with the GPU memory limit.
  - [x] On the RTX 3050, `every_family_renders_identically_at_every_width` with its 8 GiB target passed twice in 38 s at 5.7 of 6 GB on the card, where it had panicked within 3 s (2026-12-02). All 27 GUI smoke jobs passed on the same build.
- **GPU memory limit.** Moved to the [memory ledger](../one-memory-ledger.md) (owner, 2026-12-04): GPU and CPU memory counted separately, the GPU limit following the driver's live budget, and memory learned per node. Admission against the live limit landed on 2026-12-05; learning per node is next.
- [ ] **GPU selector.** A setting with Automatic as the default, applied through egui-wgpu's adapter selector, since the engine shares egui's device. The selected adapter decides whether the GPU limit applies.

## Open

- GUI textures created by egui-wgpu and the display path still reach the uncaptured-error handler. Display uploads already recover from out-of-memory there. Others would panic.
- Per-operation estimates are replaced by memory learned per node ([render nodes](../../docs/specs/render-nodes.md)).
