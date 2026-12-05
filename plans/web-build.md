---
summary: "Make the browser build a supported build and test target with one platform owner, cooperative scheduling and a scripted check against native exports."
---

# Web build

Implements [the web build specification](../docs/specs/web-build.md). It follows [the web build spike](./web-build-spike.md), whose findings it keeps. The owner approved the design on 2026-12-05.

## Steps

- [x] Merge main into the spike and get the browser interface running again.
- [x] One `platform` owner with a `Capabilities` constant per target. Shared code no longer checks the target.
- [x] One files seam for originals, folder listings and exports, with a download sink for exports.
- [x] Settings, recipes and ratings reach storage through `json_file`.
- [x] Task-local values through `task_local!`, used for the priority context.
- [x] Time-slice yields at priority checkpoints, 8 ms per slice.
- [x] Waits that park until woken, for locks, condition variables and both channel kinds. No polling remains.
- [x] No task suspends holding a lock. Time-slice yields skip held locks, and a blocking wait under a lock reports to the console.
- [x] CPU pool work runs inline in the browser.
- [x] The interface's `host` module owns the entry point, dialogs and storage location.
- [x] Only the Perfetto backend is target-specific. `diagnostics_disabled.rs` is gone.
- [x] Only formats the build can write are offered.
- [x] Remove the first-pass page crate, the in-memory source entry, the browser export buffer, the spike's check script and WebGL.
- [x] `scripts/web_build.py` builds and `scripts/web_check.py` checks, with `scripts/web_browser.mjs` as the browser driver.
- [x] The page names missing browser features.
- [x] Run the full check. Quattro holds the pinned level. Classic and Merrill exceed it; see the specification's measurements.
- [x] Native output unchanged: `render_fingerprints.py` against main found 104 of 104 renders identical. The change gate passed on every reachable host. gaming-box was offline.
- [x] Measure again. Module 22.6 MiB. Opening a Merrill: longest frame gap about 385 ms, about 32 over 50 ms. Slider drags: longest 17 to 33 ms. Idle: 17 ms.
- [x] Merge the memory ledger branch (1934a87). Capabilities give the browser a 3 GiB CPU ceiling and a fixed 2 GiB GPU limit, and Automatic follows from them. Behavioural tests cover both. Eight large photos in a row peaked the heap at 740 MiB.
- [ ] Owner trial.

## Follow-ups

- Decide the Classic and Merrill tolerance or find why they differ.
- Review findings left open: a suspending `OnceLock` initializer, such as the Color Field compile, would panic if a second task reached it; restoring the stack pointer from Rust after a suspension relies on `resumed` not touching the stack; ratings files now take the owner-only permissions of `json_file` on Unix; `files::metadata` needs a readable modification time.
- The memory preference's hover text describes native Automatic only; in a browser Automatic is 3 GB of system memory and 2 GB of GPU memory.
- The combination from the browser capabilities through `Gpu::memory_now` to the scheduler is tested in two halves; `Gpu::report_memory` bypasses the build step.
- Remaining long frame gaps come from decode and preparation work without checkpoints.

- Move code that differs between native operating systems, now about 80 `target_os` checks and the per-backend device-memory readers, into `platform` where it reads better there.
- Add the check to the test coordinator once hosts have a browser capability, Node, Chrome for Testing, the `wasm32-unknown-unknown` target and the pinned `wasm-bindgen` CLI.
- Clippy `disallowed_methods` and `disallowed_types` lists that send `std::thread`, `std::sync` locks and channels, and file opens to `platform`.
- The interface crate allows dead code in the browser build for its native window, icon, support-log and paint-timing helpers.

## Discoveries

- Rayon's pool deque assumes its workers do not interleave. A cooperative task that gave way inside pool work left its jobs for the next task, which then waited on a condition variable that a single-threaded browser cannot provide.
- eframe's browser painter reports no paint stages, so startup cannot wait for the first present there.
- WebGL came from the default features of `egui-wgpu`. Leaving it out cut the module from 24.9 to 22.6 MiB.
