---
summary: "Closed spike that ran the shared engine and then the desktop interface in a browser; its findings led to the web build plan."
status: archived
---

# Web build spike

Closed. The [web build plan](../web-build.md) carries this work forward and replaced the spike's code: its `cfg` sites, `diagnostics_disabled.rs`, the first-pass page crate, the browser export buffer and its scripts. [The web build specification](../../docs/specs/web-build.md) describes the build now. This page keeps only the findings.

Requested by the owner on 2026-12-01. The goal was a statically hosted page that renders an X3F without an app download. The spike got the engine running in a browser by the shortest route and recorded what stood in the way.

## What it showed

- **The synchronous engine can stay.** GPU waits already had one owner, `gpu/completion.rs`. In a browser they suspend the WebAssembly call stack for one event-loop turn through JavaScript Promise Integration (JSPI), so no engine function became `async`. The cost is a dependency on JSPI. Supporting browsers without it means making the wait path asynchronous or running a stack-switching transform at build time. Neither was tried.
- **The desktop interface's thread and channel architecture can stay.** With each spawned thread run as a cooperative task on its own stack region, and the standard library's locks, condition variables and channels replaced by cooperative versions beneath one `platform` module, the unmodified coordinator, scheduler and workers ran in headless Chromium. No coordinator, worker or loader was restructured. The interface was 34 compile errors from the browser target: clocks, native dialogs, the window entry point, diagnostics capture and thread-safety bounds.
- **Checkpoints and working scales need no threads.** The core's checkpointed photo session and its working scales ran unchanged on one thread.
- **Threads are optional and separable.** On one thread, decode took about 2.3 times as long as native, sensor upload about 5 times and export repacking about 6.5 times. WebAssembly threads would need cross-origin isolation headers from the host, and a GPU device stays usable only on the thread that made it.
- **Paths were the main coupling.** Source opening, export, sidecars, the decoded cache and support logs address files by path. Registering each chosen browser file under a made-up path kept photo identity a path everywhere else.
- **Silent failure needs a guard.** Chromium's shader compiler rejected two kernels that placed a barrier after an invocation-dependent early return, and the renders that used them completed as black images. Kernel compilation failures now stop engine start.
- **One thread runs everything.** The engine and the interface share the page's thread and one GPU device, so processor work between waits shows as a frozen page. The uneven sliders in the owner's trial came from one background job, the disk cache's rendered-preview preparation, which read the image back and reduced it on the processor. Cancellation works only where a task waits.
- **Browser and native exports agree closely.** Six Classic files were byte-identical. Four Merrill files differed in at most 0.02% of sampled bytes by at most 14 of 255, and five Quattro files in at most 0.25% by at most 9.

## Measurements kept for scale

Apple M1 Pro, headless Chromium 151 with its Metal WebGPU backend, single runs.

- Engine start, which compiled 307 compute pipelines, took 0.6 to 1.1 s in Chromium and 9.2 s on a first run in Brave.
- Rendering at the displayed size, a Merrill's first render took 120 to 580 ms and later exposure changes 4 to 28 ms. A full-size Merrill JPEG export took 0.8 to 0.9 s.
- The WebAssembly heap peaked at 869 MiB across 15 files. It never shrinks.
- The adapter granted 4 GiB storage bindings and 10 storage buffers per shader stage. Every kernel fits.

## Not covered by the spike

Safari and Firefox, Windows, Linux, integrated graphics, low-memory devices, device loss, tab backgrounding and memory pressure. The web build plan lists what it has since covered.
