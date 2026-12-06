---
summary: "The desktop interface also builds for Chromium browsers, where one platform owner supplies cooperative threads, chosen files and downloads in place of the operating system."
kind: reference
status: draft
implementation: incomplete
---

# Web build

The browser build runs the desktop interface and the shared engine in a browser tab, so a photograph can be opened and processed without installing the app. It is a supported build and test target beside the native builds. It is not yet a published product: hosting, release and a public address are not decided.

## Browsers

- The build supports current desktop Chromium browsers, such as Chrome and Edge. It needs WebGPU and WebAssembly JavaScript Promise Integration (JSPI).
- On a browser without either feature, the page names what is missing and asks for a current desktop Chrome or Edge. It does not start the module.
- WebGL is not a fallback. The engine needs WebGPU compute.

## One platform owner

`foveonic::platform` owns everything that differs between native targets and a browser.

- `platform::CAPABILITIES` is one constant per target that states what the build supports. Shared code reads it instead of checking the target.
- `platform::thread`, `platform::sync`, `platform::files` and `platform::storage` are the only paths to threads, locks, channels, original files, exports and small records. Native targets re-export or wrap the standard library unchanged.
- A Clippy configuration in `platform`, applied to the browser build by the change gate, rejects direct use of standard threads, locks, channels, clocks, crossbeam channels and file opens elsewhere. Work that runs only natively, such as the disk cache and support logs, allows file opens where it is declared.
- Conditional compilation on the target stays inside `platform` and inside modules that exist only for one target. Such a module is selected where it is declared, such as the Perfetto trace backend, the JPEG XL encoder, the system inventory and the interface's `host` module.
- The interface's `host` module owns the entry point, dialogs and the storage location for each target.

Code that differs between native operating systems still checks `target_os` where it did before. Moving it into `platform` is a follow-up, not part of this specification.

### Capabilities

| Capability | Native | Browser |
|---|---|---|
| Threads | Operating-system threads | Cooperative tasks on the page's one thread. The build has no worker threads. |
| GPU memory limit where the device reports none | none | 2 GiB |
| System-memory target | Automatic default | 3 GiB at most: the 4 GiB module heap less 1 GiB for what the ledger does not count, such as code, stacks, the interface and decoded originals |
| Disk cache | yes | no |
| JPEG XL export | yes | no |
| Exports | Staged in the destination folder and renamed into place | Offered as downloads. DNG export is unavailable. |

`gpu::instance_descriptor` chooses the GPU backends for every target, WebGPU in a browser.

The browser's stand-in types claim `Send` and `Sync` because the build has no worker threads. Adding a worker thread to the browser build requires replacing them first.

## Scheduling

- Each spawned thread runs as a cooperative task with its own stack. A task suspends through JSPI, so no engine function is asynchronous.
- A task gives way at a priority checkpoint once it has run for 8 ms, half a 60 Hz frame, so the page can draw.
- Blocking waits park the task until a send, receive, unlock, notification or timeout wakes it. Locks, condition variables and channels do not poll.
- GPU completion waits still wake on a short timeout as well as on the callback, because they also watch for a lost device and cancellation.
- The time slice counts from the task's last turn back to the page. Wakes resume tasks without giving the page a turn, so they do not restart it.
- A task never suspends while it holds a lock. Time-slice yields are skipped while a lock is held. A blocking wait under a lock writes an error with its location to the page's console, and the headless check fails on console errors. The page's own calls, such as drawing a frame, therefore never find a lock held by a suspended task.
- CPU pool work runs inline on the calling task. A pool adds no capacity on one thread, and pool jobs from different tasks must not interleave on one deque.
- Every task shares the thread that draws the interface, so the web build runs less in the background rather than packing more into each frame. Work that only fills the disk cache, such as reading neighbours ahead and storing selections and previews, does not run there.
- Graphics programs build one at a time on the startup task, which reports each one, so the startup progress advances.

## Files and records

- The person chooses a folder or files. The page registers each chosen X3F file under a path, and the engine reads byte ranges of it through `platform::files`. A chosen folder includes its subfolders, so a memory card's root opens with the photos in `DCIM`. A chosen folder opens even when it holds no photos.
- Editing recipes, ratings, settings and import history are kept in the page's local storage under their native paths, through `json_file`.
- Process offers each export as a download. The destination reads "downloads".
- The disk cache is off. Previews and decoded originals are not kept between sessions.

## Reduced on the web

- No disk cache, JPEG XL export, DNG export, import copies, Perfetto trace capture, system inventory or support-log files.
- Noise calibration cannot choose files.
- Memory follows the one ledger with separate CPU and GPU totals, whatever the hardware shares, because the module heap does not hold GPU memory. Automatic means 3 GiB of system memory and 2 GiB of GPU memory. A memory preference can lower either total but not raise them. The 2 GiB GPU limit is a fixed default, and the out-of-memory retry remains the backstop.

## Checks

`scripts/web_check.py` builds the browser interface, runs it in headless Chrome for Testing, opens one Merrill, one Quattro and one Classic file, processes them to JPEG downloads and compares each with a native CLI export of the same file. It also opens a memory card's folder tree and measures frame pacing and the heap, described below.

The comparison decodes both JPEGs without color conversion and compares every fifth pixel byte, skipping alpha. Browser and native shader compilers round differently, so the check allows these levels. They are measured baselines for the owner to confirm.

| Photo | Family | Bytes that differ, at most | Largest difference |
|---|---|---|---|
| `merrill-hazy-coast.x3f` | Merrill | 0.02% | 14 of 255 |
| `dp3-quattro.x3f` | Quattro | 0.25% | 9 of 255 |
| `dp1.x3f` | Classic | none | 0 |

Settings: each photo's defaults with As Shot white balance and color mode, JPEG at the default quality. The levels were measured on an Apple M1 Pro across four Merrill, five Quattro and six Classic examples in the spike.

The check fails on any page error, a missing download, a different image size or a difference above these levels.

After the catch-up with main, the same check measured these on 2026-12-05, so it fails for the Classic and Merrill files until the owner decides whether the levels or the engine should change.

| Photo | Bytes that differ | Largest difference |
|---|---|---|
| `merrill-hazy-coast.x3f` | 0.030% | 7 of 255 |
| `dp3-quattro.x3f` | 0.20% | 7 of 255 |
| `dp1.x3f` | 0.010% | 3 of 255 |

The check builds a card as a camera writes it, `Untitled/DCIM/100SIGMA/SDIM0001.X3F`, in the page's private storage, because nothing can answer the folder picker in a headless browser. It opens the card's root and fails unless the photo's export arrives.

The check records frame pacing while the example folder opens and during later interactions, with the pointer moving throughout, since headless Chrome slows the frames of a page left without input. These are latency evidence, not a pass or fail. On 2026-12-05 on an Apple M1 Pro:

| Interaction | Before: frames per second, longest gap | After |
|---|---|---|
| Opening a folder, first ten seconds | 39 to 40, 383 ms | 59, 50 to 67 ms |
| Opening the next photo | 31 to 32, 367 to 383 ms | 59, 83 ms |
| Scrolling the browser | 60, 17 ms | 60, 17 ms |
| Hovering the panels | 60, 17 ms | 60, 17 ms |
| Folding a panel | 60, 17 ms | 60, 17 ms |

Before, cache preparation for neighbouring photos held the thread for up to 393 ms at a time. The remaining gaps come from the shown photo's first render, about 70 to 90 ms in one piece, and from reading each photo's camera metadata for its capture summary, 20 to 26 ms in one piece. Chrome for Testing may pace frames differently from Chrome; the owner saw less stutter in Chrome.

Opening eight large photos in a row, Quattro H, Quattro and Merrill, must not crash. On 2026-12-05 the heap reached 266 MiB on the first photo and peaked at 610 MiB. Before cache preparation was left out it peaked at 740 MiB.

## Open questions

- Confirm the comparison tolerances above. Classic exports are no longer byte-identical after the catch-up with main, and Merrill differs in slightly more bytes. The cause is not investigated.
- Revisit the 2 GiB GPU memory default with measurements.
- Confirm the 1 GiB heap margin with measurements of what the ledger does not count.
- Add the check to the test coordinator. Hosts need a browser capability, Node, Chrome for Testing, the `wasm32-unknown-unknown` target and the pinned `wasm-bindgen` CLI.
- Decide hosting and how the page is published.
