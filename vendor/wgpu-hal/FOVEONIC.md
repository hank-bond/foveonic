---
summary: "A pinned wgpu-hal patch reports GPU work that did not run instead of counting it complete."
kind: reference
---

# wgpu-hal failed-work patch

Imported from the published wgpu-hal 30.0.2 crate by the wgpu authors. Upstream is [wgpu v30.0.2](https://github.com/gfx-rs/wgpu/tree/v30.0.2/wgpu-hal), licensed under MIT OR Apache-2.0. Preserve upstream notices and the accompanying license files. The first commit that adds this directory holds the published sources unchanged.

Metal: macOS aborts command buffers under GPU contention ("Execution of the command buffer was aborted ... kIOGPUCommandBufferCallbackErrorImpactingInteractivity", also Hang and InnocentVictim). Upstream's fence counts a buffer with `MTLCommandBufferStatus::Error` as completed, so waits and readbacks succeed and deliver whatever the storage held before. The queue now counts such buffers in each one's completion handler, before the fence advances for the last buffer of a submission, and `Queue::failed_command_buffers` shares the count. The engine's submission ledger reads it to fail work that did not run. Fence behavior is unchanged, so nothing waits forever on an aborted buffer.

DX12: a removed device reports every fence value as reached (`UINT64_MAX`), so wgpu-core would retire every pending submission and run its callbacks before anything reports the loss. `get_fence_value` now returns `DeviceError::Lost` for that value, so wgpu-core loses the device instead. Vulkan already reports `VK_ERROR_DEVICE_LOST` from the fence query.

Each change is marked with a `Foveonic:` comment. Drop this patch once upstream reports failed command buffers; the draft issue is kept with the owner's notes.
