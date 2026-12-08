---
summary: "Two wgpu defects for the owner to file upstream: dropped work-done callbacks during surface configuration, which wgpu 31 appears to fix, and Metal command-buffer aborts counted as completed."
---

# Upstream wgpu issues

The owner files these on gfx-rs/wgpu. Neither is filed yet. The app works around both: the [render scheduling](../docs/specs/render-scheduling.md) specification states the configure drain and the failed-work rule, and the vendored wgpu-hal patch (`vendor/wgpu-hal/FOVEONIC.md`) reports failed command buffers. When upstream fixes land, drop the matching workaround.

wgpu 31 reworked surface configuration. `Surface::configure` now waits through the same path as unconfiguring, fires the work-done callbacks it collected, has no `GpuWaitTimeout` path and holds the device's queue-operation lock while it configures ([#10675](https://github.com/gfx-rs/wgpu/pull/10675), [#10686](https://github.com/gfx-rs/wgpu/pull/10686)). That reads as a fix for the first issue, but it has only been read in source, not tested without the app's configure drain. The Metal abort issue still applies to wgpu-hal 31.0.1.

- [ ] Confirm on wgpu 31 that the race no longer drops callbacks without the configure drain, then drop the configure-surface issue.
- [ ] File the Metal abort issue.
- [ ] Link both from here and from the vendored patch notes.

The text under each heading below is ready to paste.

## Dropped work-done callbacks during surface configuration

**Title:** `Device::configure_surface` drops `on_submitted_work_done` callbacks when the idle wait races a submission (`GpuWaitTimeout`)

**wgpu version:** 30.0.2 (wgpu-core 30.0.2), Metal, macOS 26, Apple M1 Pro. Read in source; the same code path exists on every backend.

### Description

`Queue::on_submitted_work_done` documents that the closure "is guaranteed to be called". `Device::configure_surface` (wgpu-core `device/resource.rs`) waits for the device to go idle with `self.maintain(PollType::wait_indefinitely(), ..)`, which triages finished submissions and returns their work-done closures as `user_callbacks`. If another thread submits during that wait, `maintain` returns `Ok(PollStatus::WaitSucceeded)` with work still queued and `configure_surface` takes `break 'error E::GpuWaitTimeout`. On that path (and every other error path after `maintain`) `user_callbacks` is dropped without `fire()`; only the success path fires it. Every work-done closure for submissions that finished during the wait is dropped unrun, so a waiter holding the receiving end of a channel sees it disconnected.

In wgpu 25, `surface_configure` held `device.fence.read()` across the wait and `Queue::submit` needed `fence.write()`, so no submission could land during the wait and the error path was effectively unreachable. Since the fence is no longer behind that lock, a submission from another thread can race any surface configuration (window resize, display change, `Suboptimal`/`Outdated` handling).

### Reproduction (windowless)

1. Create a device and a surface from a bare `CAMetalLayer` (`Instance::create_surface_unsafe(SurfaceTargetUnsafe::CoreAnimationLayer(..))`).
2. On a second thread, loop: encode `clear_buffer` on a 1 MiB buffer, `queue.submit`, then `queue.on_submitted_work_done(move || sender.send(()))`, keeping each receiver.
3. On the first thread, configure the surface 400 times, alternating its width, each inside a validation error scope.
4. Stop the second thread, `device.poll(PollType::wait_indefinitely())`, and count receivers whose `try_recv()` is `Disconnected`.

Observed on an M1 Pro: 327-400 of 400 configurations fail with `GpuWaitTimeout`, and 155-247 work-done callbacks per run are dropped without being called. Expected: no callback is dropped (failed configurations aside).

### Suggested fix

Fire `user_callbacks` on the error paths of `configure_surface` too (they belong to submissions that genuinely finished), e.g. by firing before `break 'error` or by moving `user_callbacks` out of the labelled block so it is fired unconditionally.

### Workaround we use

Serialise surface configuration against every queue operation that can create a submission (submits and `on_submitted_work_done`, which flushes pending writes) in the application.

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
