---
summary: "Make the browser build a supported build and test target with one platform owner, cooperative scheduling and a scripted check against native exports."
status: archived
---

# Web build

The browser build shipped. The second owner trial remains open. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

Implements [the web build specification](../../docs/specs/web-build.md). It follows [the web build spike](./web-build-spike.md), whose findings it keeps. The owner approved the design on 2026-12-05.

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
- [x] Run the full check. Quattro holds the pinned level. Classic and Merrill exceed it; see the check measurements below.
- [x] Native output unchanged: `render_fingerprints.py` against main found 104 of 104 renders identical. The change gate passed on every reachable host. gaming-box was offline.
- [x] Measure again. Module 22.6 MiB. Opening a Merrill: longest frame gap about 385 ms, about 32 over 50 ms. Slider drags: longest 17 to 33 ms. Idle: 17 ms.
- [x] Merge the memory ledger branch (1934a87). Capabilities give the browser a 3 GiB CPU ceiling and a fixed 2 GiB GPU limit, and Automatic follows from them. Behavioural tests cover both. Eight large photos in a row peaked the heap at 740 MiB.
- [x] Owner trial, first round: the interface stuttered for seconds after a photo rendered, a memory card's root would not open, and startup progress stayed at 0.
- [x] Trace each task's time between yields. Cache preparation for neighbours held the thread for up to 393 ms at a time, though the browser keeps no cache. A cache without disk storage now prepares nothing.
- [x] Open a chosen folder's subfolders, and a chosen folder with no photos. The check opens a card's root.
- [x] Report each graphics program as it builds, so startup progress advances where spawned work runs inline.
- [x] Record frame pacing per interaction in the check. See the check measurements below. The heap now peaks at 610 MiB over the eight large photos.
- [x] Slim `Capabilities` to threads and memory limits. Export staging, the disk cache's temporary directory and JPEG XL availability belong to `platform::files`, the cache and the encoder. DNG export now works in the browser: a Classic DNG matched the native file's size and differed in 1297 of 29.7 million bytes.
- [x] Harden the scheduler: stack region and canary checks, asserts that only tasks wait, sleep or block on a future, per-channel wakeups in the interface's crossbeam wrapper, dropped task-locals of finished tasks and pruned waiter entries after a timeout. GPU submission waits now park until a submission retires instead of sleeping between polls. Measured with the reworked check's open timing, a Merrill opened in 541 and 545 ms, against 956 and 973 ms with the old sleep. Skipping the per-allocation error-scope wait as an experiment gave 609 and 707 ms, so that wait is not a cost worth removing.
- [x] Tidy: native-only interface items are gated instead of a crate-wide dead-code allowance, single-path `platform` imports are grouped again, `json_file` re-exports the storage functions it wrapped, and the memory preference describes the browser's Automatic.
- [x] Owner decisions, 2026-12-06: pin the Classic and Merrill levels as measured, and start browser exports in JPEG as `output::Format`'s browser default, so the check exports without changing stored settings.
- [x] Safari 26.6, without JSPI, showed a blank page: the page imported the event loop, which builds JSPI wrappers on import, before its feature check. `main.js` now checks first and only then imports `app.js`, and the web check covers a browser without JSPI.
- [x] Recipes and ratings beside the photos, approved 2026-12-06. `records.js` keeps them in a writable folder's files, or reads picked copies and keeps edits in page storage. Shared code is unchanged. To try in the owner trial: the folder picker asks for edit permission when the folder is chosen. Whether declining it in Chrome opens the folder read-only or cancels the choice is untested, since headless Chrome cannot answer the picker.
- [x] No build surprises: the browser link flags live in `.cargo/config.toml`, and the page modules are wasm-bindgen snippets, so nothing rewrites the generated glue.
- [x] Build chain: Trunk 0.22.2 was tried and dropped, since it always imports the glue and starts the module ahead of the feature check (the spec records why). `web_build.py` installs the matching `wasm-bindgen` CLI itself and puts everything but the fixed-address pages in a content-hashed folder, so nothing rewrites generated files.
- [x] Instant reload: a service worker keeps the hashed build, fetches the page first from the network and prunes old builds. A web app manifest lets an iPad add the page to the home screen.
- [x] Reopen the last folder on start, in browsers with a folder picker. To try in the owner trial: the "Reopen" button and the permission prompt, which the checks cannot reach.
- [x] The web check runs in the change gate, on the macOS host (owner decision, 2026-12-06).
- [x] Publish at `foveonic.app/try/` through the site workflow (owner decision, 2026-12-06). A build served under `/try/` passed the card export and folder reopen checks locally, with the service worker scoped to `/try/`. The workflow itself first runs on `main`. The owner decided on 2026-12-06 that `/try/` follows the latest published release rather than `main`.
- [x] Canary at `foveonic.app/canary/`, built from `main` (owner decision, 2026-12-06). Builds at different paths keep separate page storage, and the title shows the version and commit.
- [ ] Owner trial, second round.

## Follow-ups

- Restoring the stack pointer from Rust after a suspension relies on `resumed` being inlined with no frame of its own. `#[inline(always)]` asks for that, and the stack region check in `event_loop.js` would report a violation.
- The combination from the browser capabilities through `Gpu::memory_now` to the scheduler is tested in two halves; `Gpu::report_memory` bypasses the build step.
- Remaining long frame gaps: the shown photo's first render runs 70 to 90 ms before its first checkpoint, and each capture summary decodes camera metadata in one 20 to 26 ms piece. A card of several hundred photos gives one such gap per photo while its summaries load.
- Measure in Chrome as well as Chrome for Testing; this Mac has only Chrome for Testing.
- Startup progress now reaches native builds in small bursts, since the caller reports helpers' kernels between its own builds. Each kernel is still counted once.
- Frame pacing shows the old stalls only with the whole example folder; the fourteen owner photographs or a dozen mixed ones did not. Why the folder size matters is not investigated.

- Browser CPU threads, through Web Workers and SharedArrayBuffer with the cross-origin isolation headers they need, were dropped as too complex for now (owner decision). The browser build stays single-threaded with cooperative tasks.
- Thread urgency and the boot identity moved into `platform`. The owner decided on 2026-12-06 that subsystems keep their own per-target code, and that every check uses the shared names `macos`, `windows`, `linux` and `browser` from `platform/targets.rs`.
- The browser stand-ins, including `OnceLock` parking and `RwLock`, have no automated test; the repository has no WebAssembly test harness. The web check exercises them only indirectly.
- `std::sync::LazyLock` has the same hazard as `OnceLock` if its initializer ever suspends. No current initializer does, so it is not yet on the browser lint's list.
- DNG export now stages through `importing::write_output` everywhere. Natively the temporary moved from `name.dng.<pid>.<n>.tmp` beside the destination to a temporary folder beside it, a replaced DNG keeps its permissions, and `dng::write_source` refuses an existing destination. The output bytes are unchanged.
- The automation snapshot records whether the view is busy at the start of a frame. Not yet confirmed: whether a newly selected photo can read as shown before its work is published, which would let the check's screenshot and heap readings run early. Exports are unaffected.
- A browser task that re-enters its own `OnceLock` initializer parks forever instead of panicking.
- Add the check to the test coordinator once hosts have a browser capability, Node, Chrome for Testing and the `wasm32-unknown-unknown` target.

## Where a photo open spends its time

Measured on 2026-12-05 on an Apple M1 Pro in headless Chrome for Testing 1248, with the build at 089c9f7.

Method. A temporary patch, not committed, logged marks to the console with `performance.now()`: selection, the start and end of the original's read, the end of decoding and the arrival of the shown image. The cooperative scheduler summed, per task, its running time and its time suspended by kind: time-slice yields, reads, GPU allocation turns and parks by call site. `web_browser.mjs` opened a folder of `dp3-quattro.x3f` and `merrill-hazy-coast.x3f`, waited 15 s, stepped to the Merrill and waited again. The first open is the Quattro at preview scale 8; the second is the Merrill at scale 4, as the interface chose for its 1500 by 1000 window. Native numbers come from `profile_pipeline --working-scale 4` and `--working-scale 8` with one warm render, which read, decode and render the same photographs without the interface.

| Stage | Merrill, browser | Merrill, native | Quattro, browser | Quattro, native |
|---|---|---|---|---|
| Selection to read start | 15 ms | | 120 ms | |
| File read | 155 ms, 416 page reads; 64 ms, 53 reads after one read per piece | 9 ms | 183 ms; 77 ms after | 14 ms |
| Decode | 202 ms | 38 ms on 3 threads | 301 ms | 66 ms |
| Render, first | 728 ms | 178 ms | 790 to 822 ms | 185 ms |
| Of which running on the task | 132 to 146 ms | | 172 ms | |
| Of which GPU ledger sleeps | 570 ms, about 500 sleeps | | 567 ms | |
| Of which allocation waits | 55 ms, 114 allocations, 10 000 turns | | 50 ms, 207 allocations | |
| Of which time-slice yields | 4 ms | | 13 ms | |
| Selection to shown image | 1.10 s | about 0.23 s | 1.29 s | about 0.27 s |

The GPU ledger dominates. Between polls it sleeps for 0.1 to 1 ms, and a browser timer cannot wake sooner than about a millisecond, or 4 ms once timers nest, so each of about 500 sleeps waits past the work it polls for. With the sleep replaced by one event-loop turn, as an experiment, the Merrill render took 295 ms and the open 662 ms; the Quattro render took 353 ms. Reading the 54 MB Merrill through the page took 416 reads of about 130 KB, about 0.4 ms each, because the standard library's `read_to_end` grows its reads from 8 KiB again for every 1 MiB piece. Filling each piece with one read cut that to 53 reads. Single-threaded WebAssembly decodes about five times slower than three native threads. GPU allocation waits are about 7% of a render.

## Check measurements

Apple M1 Pro, headless Chrome for Testing.

After the catch-up with main, the check measured these on 2026-12-05. Disabling stages one at a time with matched settings showed that only noise reduction causes the Classic and Merrill differences.

| Photo | Bytes that differ | Largest difference |
|---|---|---|
| `merrill-hazy-coast.x3f` | 0.030% | 7 of 255 |
| `dp3-quattro.x3f` | 0.20% | 7 of 255 |
| `dp1.x3f` | 0.010% | 3 of 255 |

Frame pacing on 2026-12-05:

| Interaction | Before: frames per second, longest gap | After |
|---|---|---|
| Opening a folder, first ten seconds | 39 to 40, 383 ms | 59, 50 to 67 ms |
| Opening the next photo | 31 to 32, 367 to 383 ms | 59, 83 ms |
| Scrolling the browser | 60, 17 ms | 60, 17 ms |
| Hovering the panels | 60, 17 ms | 60, 17 ms |
| Folding a panel | 60, 17 ms | 60, 17 ms |

Before, cache preparation for neighbouring photos held the thread for up to 393 ms at a time. The remaining gaps come from the shown photo's first render, about 70 to 90 ms in one piece, and from reading each photo's camera metadata for its capture summary, 20 to 26 ms in one piece. Chrome for Testing may pace frames differently from Chrome; the owner saw less stutter in Chrome.

Opening the eight large photos, the heap reached 266 MiB on the first and peaked at 610 MiB; it was 740 MiB before cache preparation was left out. On 2026-12-06 the reworked check measured 266 to 620 MiB against the 3 GiB limit.

## Discoveries

- Rayon's pool deque assumes its workers do not interleave. A cooperative task that gave way inside pool work left its jobs for the next task, which then waited on a condition variable that a single-threaded browser cannot provide.
- eframe's browser painter reports no paint stages, so startup cannot wait for the first present there.
- Headless Chrome slows a page's frames to 30 and then 15 per second after about six seconds without input, even for a blank page, so frame measurements keep the pointer moving.
- WebGL came from the default features of `egui-wgpu`. Leaving it out cut the module from 24.9 to 22.6 MiB.
