---
summary: "A wgpu defect for the owner to file upstream: Metal command-buffer aborts counted as completed."
status: archived
---

# Upstream wgpu issues

The Metal report is a draft for the owner. Check the current backend before filing. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

The owner files this on gfx-rs/wgpu. It is not filed yet. The app works around it: the [render scheduling](../../docs/specs/render-scheduling.md) specification states the failed-work rule, and the vendored wgpu-hal patch (`vendor/wgpu-hal/FOVEONIC.md`) reports failed command buffers. When an upstream fix lands, drop the workaround. The issue still applies to wgpu-hal 31.0.1.

wgpu 30 also dropped work-done callbacks when a surface configuration raced a submission. wgpu 31 fixed it ([#10675](https://github.com/gfx-rs/wgpu/pull/10675), [#10686](https://github.com/gfx-rs/wgpu/pull/10686)): the race test passed 15 of 15 runs on wgpu 31 without the app's configure drain and failed on wgpu 30, so the drain is gone and the test guards against a regression.

- [ ] File the Metal abort issue.
- [ ] Link it from here and from the vendored patch notes.

The text under the heading below is ready to paste.

## Metal command buffers that fail count as completed

**Title:** Metal: command buffers that finish with `MTLCommandBufferStatus::Error` are treated as completed, so waits and buffer maps succeed on work that never ran

**Repository:** gfx-rs/wgpu (wgpu-hal, Metal backend)

### Description

On macOS the system can abort a command buffer during execution. Under GPU contention the unified log shows, for the process:

```
Execution of the command buffer was aborted due to an error during execution.
Caused GPU Timeout Error (00000004:kIOGPUCommandBufferCallbackErrorImpactingInteractivity)
```

and also `kIOGPUCommandBufferCallbackErrorHang` and `kIOGPUCommandBufferCallbackErrorInnocentVictim` for other command buffers running at the time.

wgpu-hal's Metal backend treats such a command buffer as completed:

- The completed handler added in `Queue::submit` (wgpu-hal 31.0.1, `src/metal/mod.rs`) ignores its command-buffer argument and advances the fence value unconditionally.
- In wgpu-hal 30.0.2, `Fence::get_latest` also matched `MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error` as reached. wgpu-hal 31 reads only the fence value there.

So `Device::poll`, `Queue::on_submitted_work_done` callbacks and `Buffer::map_async` all report success. The application reads whatever the destination storage held before (stale or uninitialized contents) and has no way to know. Nothing reaches the device-lost callback or an error scope.

Only the last command buffer of a submission gets a completion handler, so a failure of an earlier command buffer in the same submission is not observed at all.

### Impact

Silent wrong output. In our image editor (compute only, wgpu 30.0.2 on an M1 Pro, macOS 26) intermittent test failures traced to this: cached GPU results that differed from a fresh render by millions of components, and regional renders that disagreed with overlapping ones. The failures appeared only when several GPU-heavy processes ran at once, and the log showed the aborts above at those times.

### Expected

An execution error is reported. WebGPU has no per-submission error, so the closest is probably to lose the device (`DeviceLostReason::Unknown` with the Metal error description), as Vulkan does with `VK_ERROR_DEVICE_LOST` from the fence query. An application that can retry a job would also benefit from a way to learn which submissions failed without losing the device, for example a hal-level count or a per-submission status, since these aborts are transient and the device keeps working.

### Related: DX12 device removal

`wgpu-hal` DX12 `get_fence_value` returns `ID3D12Fence::GetCompletedValue()` as is. After device removal that call returns `UINT64_MAX`, so wgpu-core retires every pending submission and runs its callbacks before any later call (the next `Signal` or present) reports `DXGI_ERROR_DEVICE_REMOVED`. Returning `DeviceError::Lost` for `UINT64_MAX` would lose the device first.

### Workaround we use

A patched wgpu-hal, first 30.0.2 and now 31.0.1:

- Metal: every command buffer of a submission reports to one shared completion. Whichever buffer finishes last, which need not be the last one committed, counts those whose status is `MTLCommandBufferStatus::Error` and then advances the fence value, so a work-done callback always sees its submission's failure. `metal::Queue::failed_command_buffers()` exposes the count. The fence still advances, so nothing waits forever.
- DX12: `get_fence_value` returns `DeviceError::Lost` for `UINT64_MAX`.

### Reproduction

Not deterministic: it needs the system to abort a command buffer. A long-running compute dispatch (hundreds of milliseconds or more) on a GPU that is also driving the display, with other GPU-heavy processes running, produces `kIOGPUCommandBufferCallbackErrorImpactingInteractivity`. Check `MTLCommandBuffer.status` in a completed handler of the same buffer (for example through `CommandEncoder::as_hal_mut` on a raw-encoded command buffer) and compare with what `on_submitted_work_done` and `map_async` report.

### Versions

First seen on wgpu 30.0.2 and wgpu-hal 30.0.2. wgpu-hal 31.0.1 has the same behavior, read in source on 2026-12-07. macOS on Apple M1 Pro.
