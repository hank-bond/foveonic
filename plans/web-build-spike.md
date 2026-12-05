---
summary: "Spike a static browser build of the shared engine to learn what a web target needs before deciding on a refactor."
---

# Web build spike

The [web build plan](./web-build.md) carries this work forward. Its platform owner replaced the spike's `cfg` sites, `diagnostics_disabled.rs`, the first-pass page crate and the browser export buffer described below.

Requested by the owner on 2026-12-01. The goal is a statically hosted page, such as `try.foveonic.app`, that renders an X3F without an app download. This spike gets the engine running in a browser by the shortest route and records what stood in the way. It decides nothing about the product. A limited build is assumed: no disk cache, settings in browser storage, one export at a time, different folder opening and possibly no multi-edit.

## Result

The shared engine runs in a Chromium browser tab. It decodes, renders, re-renders after edits and exports a full-resolution JPEG for every camera family in the example collection.

- [x] Compile `foveonic` for `wasm32-unknown-unknown`.
- [x] Render one Merrill photograph to a canvas and export a JPEG.
- [x] Sweep 15 example originals across Merrill, Quattro, Quattro H and Classic.
- [x] Compare browser exports with native exports of the same files and settings.
- [x] Render 15 non-default setting groups on one Merrill, one Quattro and one Classic file. The 35 combinations the engine supports rendered. The other 10 returned the engine's own unsupported-camera message, as they do natively.
- [x] Confirm native JPEG exports of the 15 originals are byte-identical before and after the shader edits. This used default settings and did not establish which files reach each ordered repair phase or the Classic highlight sweep.
- [x] Owner tried the first page. Dragging a slider was slow because every edit rendered the whole graph at full size.
- [x] Second pass: run the engine in a worker, browse a chosen folder by embedded thumbnails, and render at the displayed size with reused checkpoints.
- [x] Owner tried the second page in a Chromium browser. The native folder picker, thumbnail selection and slider edits worked, and the canvas no longer stretched between renders.
- [x] Third pass: run the desktop interface itself in the browser, taking shortcuts, to learn whether its thread and path architecture can stay. See [the desktop interface in a browser](#the-desktop-interface-in-a-browser).
- [x] Owner tried the browser desktop interface. It behaved about like the desktop app. Each opened photograph raised an "operation not supported" notice, and fast clicks on sliders felt uneven.
- [x] Trace and fix both. See the two follow-up findings under the desktop interface section.
- [ ] Owner retrial of the browser desktop interface.
- [ ] Owner review of the findings below.
- [ ] Decide whether to plan a supported web target.

## Catch-up with main, 2026-12-05

The spike branch merged main about 500 commits later, including wgpu 30 and the owner-tagged GPU context. Conflicts went to main's structure, and the spike's intent was applied again on top.

- The browser desktop interface builds again and, in headless Chromium, starts, opens a Merrill, a Quattro and a Classic file and renders each.
- Every `std::sync` lock, condition variable and channel and every `std::thread` call in the core and interface now names the `platform` module, as the spike did for 45 files. Clock reads use `web_time` throughout. Native behavior is unchanged because both re-export the standard library there.
- Main's `json_file` now owns browser storage, so sidecars, settings and import history reach it through one path.
- Engine preparation in a browser starts at once. eframe's browser painter reports no paint stages for the first-present gate.
- Scoped threads run inline in a browser, because main now compiles kernels across scoped threads.
- The first-pass page, `crates/foveonic-web`, is out of date with main's engine API and is excluded from the workspace. Its `event_loop.js` is still used by the interface build.

## What the spike changed

Browser behavior sits behind `cfg(target_arch = "wasm32")`. The items marked shared also changed native source. Other native edits are behavior-neutral plumbing: the byte-based source entry, a public `block_on`, a process-identifier helper and the completion marker's device argument.

- **Native-only dependencies.** `jxl-sys`, `perfetto-sdk`, `sysinfo`, `fs2` and `pollster` are native-target dependencies. The browser build has no JPEG XL export, no Perfetto capture and no system inventory. `diagnostics_disabled.rs` supplies the diagnostics API with recording off.
- **Clock (shared).** `std::time::Instant` panics in a browser. Core code now imports `web_time`, which re-exports `std::time` on native targets.
- **GPU waits.** A browser delivers GPU callbacks only from its event loop, so a thread cannot park until work finishes. `gpu/completion.rs` owns the only two waits. On the browser they suspend the WebAssembly call stack for one event-loop turn through an imported function. The page wraps that import in `WebAssembly.Suspending` and enters the engine through `WebAssembly.promising` (JavaScript Promise Integration, JSPI). No engine function became `async`.
- **Completion marker.** wgpu 25's browser backend does not implement `on_submitted_work_done`. The browser marker queues a four-byte copy and maps its destination, which resolves after the same queued work.
- **CPU pool.** The processing pool is built with `use_current_thread` on the browser, so decode and CPU preparation run on the calling thread.
- **Input and output (shared).** `Source::from_bytes` decodes an original held in memory. Browser export writes the encoded file into a buffer the page takes, because the export operation is addressed by path.
- **Two shaders (shared).** Chromium's shader compiler rejected `ordered_blue_repair.wgsl` and `highlight_stream.wgsl`. Both placed a barrier after an early return that depended on the invocation. The bounds checks now wrap their branch bodies, and the Classic sweep shares its row bounds through `workgroupUniformLoad`. The arithmetic is unchanged.
- **Front end.** `crates/foveonic-web` holds a small `wasm-bindgen` crate, a WGSL presenter and a static page with white balance, color mode, exposure, saturation and JPEG export.

The second pass added these.

- **Worker.** The engine, the canvas and the chosen files live in one module worker. The page only draws controls and sends requests, so decoding no longer freezes it. Workers have no import maps, so the build script rewrites the event-loop import in the generated glue to a relative path.
- **Folder browsing.** The page lists a folder through the native folder picker where the browser has one, and through a folder or multi-file input elsewhere. Nothing is read until a thumbnail is needed.
- **Thumbnails by byte range (shared).** `preview::read_from` exposes the existing preview reader for any seekable reader. The worker supplies one that fetches 64 KiB ranges of the browser file synchronously. The parser itself did not change.
- **Display-sized rendering.** The worker keeps one `NativePhoto` and renders through `render_native_photo`, the same checkpointed entry the desktop render worker uses. The working scale follows the displayed size by the desktop app's rule. That rule lives in the GUI crate, so the spike repeats it. Export renders at full size through the same session.

## Measurements

Apple M1 Pro, headless Chromium 151 with its Metal WebGPU backend, release build. Times are single runs and vary by tens of percent between runs. They show scale, not a benchmark.

| Step, Merrill 4928×3264 | Browser | Native CLI |
|---|---|---|
| X3F decode | about 410 ms | 182 ms |
| First render | 240 to 550 ms | about 300 ms |
| Re-render after an exposure change | 200 to 1000 ms | not measured |
| JPEG export | 670 to 850 ms | about 420 ms |

- Engine start, which compiles 307 compute pipelines, took 0.6 to 1.1 s in Chromium and 9.2 s on a first run in Brave.
- A dp Quattro file decodes in about 470 ms and renders in 0.6 to 1.3 s. A Quattro H file renders in 1.7 to 3.2 s. Classic files render in about 0.1 s.
- The WebAssembly heap peaked at 456 MiB for one Merrill file and 914 MiB after a Quattro H file. The heap never shrinks, so this is a high-water mark under the 4 GiB limit. The page's process peaked near 1.6 GiB resident and the browser's GPU process near 0.8 GiB. Resident sizes are approximate and can miss GPU allocations.
- The module is 7.7 MiB, or 2.4 MiB with Brotli compression, before any size optimization.
- The adapter granted 4 GiB storage bindings and 10 storage buffers per shader stage. Every kernel fits, including Color Field, because each entry point uses at most 10.

The table and the render figures above are from the first pass, which rendered the whole graph at full size for every edit. The second pass measured these on the same machine, with a 984 by 656 pixel view unless noted.

| Step | Merrill 4928×3264 | Quattro H 6656×4480 | Classic 2688×1792 |
|---|---|---|---|
| Working scale chosen | quarter | quarter | half |
| First render | 120 to 580 ms | 235 to 560 ms | 60 to 120 ms |
| Re-render after an exposure change | 4 to 28 ms | 14 to 160 ms | 6 to 31 ms |
| Full-size JPEG export | 0.8 to 0.9 s | about 2.0 s | about 0.3 s |

- Thumbnails for the 15 originals, about 1.1 GiB of files, took about 150 ms in total and fetched 8.3 MiB in 210 range reads. The files came from the local disk through a file input.
- The first exposure change after loading is the slow end of each range, because it fills checkpoints. Later changes reuse them. The ranges combine two 15-file runs and one 3-file run. One sd Quattro exposure change took 778 ms in one run and 119 ms in the other, which was not investigated.
- On a view twice as dense, 1968 by 1312 pixels, the Merrill and Quattro H files rendered at half scale and the Classic file at full size. Exposure changes took 7 to 56 ms, 18 to 164 ms and 16 to 31 ms.
- All 15 full-size exports are byte-identical to the first pass's whole-graph exports.
- The WebAssembly heap peaked at 869 MiB across the 15 files, about the same as before.
- The module grew to 8.3 MiB.

## Output agreement

Browser and native JPEG exports used the camera's recorded white balance and color mode with default settings.

- Six Classic files are byte-identical.
- Four Merrill files differ in at most 0.02% of sampled bytes, with a largest difference of 14 of 255.
- Five Quattro files differ in at most 0.25% of sampled bytes, with a largest difference of 9 of 255.

The comparison decoded both JPEGs and sampled every fifth pixel byte. Different rounding in the two shader compilers is the likely cause. That was not investigated.

## What this says about a supported target

- **The synchronous engine can stay.** The feared rewrite to asynchronous GPU waits was not needed, because the waits already had one owner. The cost is a dependency on JSPI, which Safari did not offer when this was written. Supporting browsers without JSPI means making the wait path asynchronous or running a stack-switching transform at build time. Neither was tried.
- **Checkpoints and working scales need no threads.** The first pass assumed the desktop app's responsiveness depended on threads. The second pass showed the core's checkpointed photo session and its working scales run unchanged on one thread. What stays desktop-only is the GUI's coordinator, scheduler host and working set across many photographs, which a one-photograph page does not need.
- **The scale rule belongs in the core.** Choosing a working scale from displayed size is a GUI-crate function today. A second front end has to repeat it.
- **The browser front end is still most of the remaining work.** The spike page has four controls, no zoom, no crop or rotate tools, no saved settings and no sidecars.
- **Threads are optional and separable.** On one thread, decode took about 2.3 times as long as native, sensor upload about 5 times and export repacking about 6.5 times. The build also marks browser GPU handles as thread-safe, which holds only while there are no worker threads. WebAssembly threads would recover that but need cross-origin isolation headers from the host, and a GPU device stays usable only on the thread that made it.
- **Paths are the main coupling.** Source opening, export, sidecars, the decoded cache and support logs all address files by path. The spike added one byte-based source entry, a reader-based preview entry and a buffer sink for export. The preview reader already separated opening a file from parsing it, so its entry was one function. A supported target wants the others as explicit seams. The full decode still takes the whole file in memory. The worker reads it into the engine in 8 MiB ranges, so the browser holds no second whole copy.
- **Silent failure needs a guard.** With two kernels rejected, Quattro and Classic renders completed and produced black images. The browser reports validation failures later, from its event loop. The spike page fails the current or next operation when one has arrived. Kernel compilation failures now stop engine start.

## The desktop interface in a browser

The owner asked whether the browser build could be the desktop interface itself, drawn in immediate mode as it is now, and asked for a shortcut probe to remove risk before any proper design. The probe keeps the application's threads, channels and file paths and puts a browser stand-in beneath each.

Result: the unmodified workspace starts in headless Chromium. It lists three chosen files, shows their embedded thumbnails, renders the selected photograph through the application's own coordinator, scheduler and render worker, draws the navigator and histogram, applies a Warmth slider drag and switches photographs. A slider edit on the low-resolution Merrill file reported 14 ms. Opening the 4704 by 3136 Merrill file reported about 1.7 s.

What the probe added.

- **Cooperative tasks.** Every spawned thread becomes a task: a separate suspendable call into the module with its own stack region. The page switches the module's stack pointer when a task starts, waits or resumes, which needs the stack pointer exported at link time. A task gives way only where it would block.
- **One platform module (shared).** `platform` names threads, locks, condition variables and standard channels. On native targets these are the standard library's own types. In a browser they are cooperative versions whose blocking calls give way. 45 core and interface files now import those names. A small interface module does the same for the three blocking crossbeam calls.
- **Per-task state.** Two thread-local values, the priority context and the GPU stage marker, are kept per task in the browser.
- **Chosen files as paths.** The page keeps the chosen file handles and registers each under a made-up path. The core's four file-opening points read byte ranges through the page, and folder listing and file identity come from the same registry. Photo identity stays a path everywhere else.
- **Entry and stubs.** The interface starts through the browser runner on one canvas. Native file dialogs, diagnostics capture, the calibration profile directory and support logging are stubbed or skipped. Disk-cache prefetch and admission are switched off.

What it showed.

- **The thread and channel architecture can stay.** No coordinator, worker or loader was restructured. The feared restructuring of the interface around a single-threaded runtime was not needed to reach a working editor.
- **The interface was 34 compile errors from the browser target.** They were clocks, native dialogs, the window entry point, diagnostics capture and thread-safety bounds.
- **No lock conflict appeared between a frame and a waiting task** in the flows tried. A conflict panics with the lock's location, so it would have been visible. Flows not tried remain unknown.
- **The engine and the interface share one thread and one GPU device.** Decoding therefore pauses drawing. This was not measured.
- **The module is 20 MiB** before any size work, against 8.3 MiB for the first page.

Follow-up after the owner's trial.

- **The notice came from the import-status scan.** It reads each photograph's size and time from the file system to match import history. It now reads them from the chosen-file registry. No notice appeared afterwards in the flows checked.
- **The uneven sliders were one background job, not missing cancellation.** Gaps between animation frames were recorded while scripted clicks and drags edited the 4704 by 3136 Merrill file. Each burst of edits had one gap of about 420 ms and no other gap over 50 ms. The job that prepares a rendered preview for the disk cache reads the image back and reduces it on the processor, and in a browser that runs on the page's only thread. With that job skipped, 36 clicks and 12 drags produced no gap over 50 ms. Opening a Classic photograph still produced one gap of about 120 ms, which is its decode.
- **Edits now persist.** The browser build keeps each recipe in the page's local storage under the sidecar's path, using the existing recipe encoding. A Warmth edit survived a page reload. The record is tied to the made-up folder path, so the same photograph chosen through a differently named folder does not find it.
- **Cancellation works at waits only.** A task can be superseded where it waits for the GPU or a channel, as the desktop workers are. Processor work between waits cannot be interrupted, so any long processor job on this thread shows up as a frozen page.

Not working or not tried in this probe.

- Export, import, batches, multi-edit, calibration, diagnostics capture and ratings.
- The native folder picker, which only a manual trial can exercise. The check supplies files through a file input.
- Quattro and Quattro H files, zoom, crop and rotate tools, the loupe and scopes other than the histogram.
- Any measurement of responsiveness, memory or idle processor use. Waiting tasks poll in places.
- An independent review. The owner asked for shortcuts, and this code is meant to be redone.

## Not covered

- Safari and Firefox. The page refuses to start without WebGPU and JSPI.
- Windows, Linux, integrated graphics and low-memory devices. All runs used one Apple Silicon machine.
- Device loss, tab backgrounding and memory pressure. After a panic the worker reports the panic message for every later request and the page must be reloaded. The check's `--panic-check` covers that. Recovery without a reload was not attempted.
- The native cost of the extra barrier per row in the Classic highlight sweep.
- Zoom, native-detail regions, scopes, pickers, multi-edit and DNG export.
- Settings persistence, sidecars and saving exports into the chosen folder.
- Large folders. The largest set was 15 files. The automated check supplies files through a file input, so only the owner's manual trial used the native folder picker.
- Interruption of a running render by a newer edit. The page waits for the current render and then renders the latest settings.
- JPEG XL export and diagnostics capture, which are compiled out.
- Module size reduction and startup caching.

## Reproduce

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.129 --locked --root .local/tools
python3 scripts/web_spike.py --serve 8000
python3 scripts/web_spike.py --build gui --serve 8001
node scripts/web_spike_check.mjs BROWSER_BINARY .local/web-spike .local/web-spike-evidence .local/example-photographs/merrill-hazy-coast.x3f
```

The check accepts several photographs, `--patches=FILE` with a JSON list of named partial settings to render for each one, `--device-scale=2` to imitate a high-density display, and `--panic-check` to confirm a stopped engine is reported.
