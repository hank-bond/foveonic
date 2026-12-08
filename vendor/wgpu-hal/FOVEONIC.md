---
summary: "A pinned wgpu-hal patch reports GPU work that did not run instead of counting it complete."
kind: reference
---

# wgpu-hal failed-work patch

Imported from the published wgpu-hal 31.0.1 crate by the wgpu authors. Upstream is [wgpu v31.0.1](https://github.com/gfx-rs/wgpu/tree/v31.0.1/wgpu-hal), licensed under MIT OR Apache-2.0. Preserve upstream notices and the accompanying license files. The first commit that adds this directory holds the published sources unchanged.

Metal: macOS aborts command buffers under GPU contention ("Execution of the command buffer was aborted ... kIOGPUCommandBufferCallbackErrorImpactingInteractivity", also Hang and InnocentVictim). Upstream's fence counts a buffer with `MTLCommandBufferStatus::Error` as completed, so waits and readbacks succeed and deliver whatever the storage held before. Now every command buffer of a submission reports to one completion. When the last of them finishes, it counts those whose status is Error, then advances the fence value, so whoever reads the fence also sees the count. Metal can run a queue's command buffers concurrently, so this also stops the fence advancing while an earlier buffer of the submission still runs. Since wgpu 31, upstream's `Fence::get_latest` reads only the fence value, as the 30.0.2 patch made it do, so a failed submission is not retired before it is counted. `Queue::failed_command_buffers` shares the count. `Queue::fail_submission` lets the application's tests mark a later submission failed through the same completion. The engine's submission ledger reads the count to fail work that did not run. Nothing waits forever on an aborted buffer. The completion holds its command buffers and each buffer's completed handler holds the completion, but Metal releases a handler once it has run, so this is no cycle: across 200 submissions every completion was released once its work finished (counted on an M1 Pro, 2026-12-03).

DX12: a removed device reports every fence value as reached (`UINT64_MAX`), so wgpu-core would retire every pending submission and run its callbacks before anything reports the loss. `get_fence_value` now returns `DeviceError::Lost` for that value, so wgpu-core loses the device instead. Vulkan already reports `VK_ERROR_DEVICE_LOST` from the fence query.

Each change is marked with a `Foveonic:` comment. Drop this patch once upstream reports failed command buffers. The draft issue, for the owner to file, is in [upstream wgpu issues](../../plans/upstream-wgpu-issues.md).
