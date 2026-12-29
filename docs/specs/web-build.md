---
summary: "The desktop interface also builds for Chromium browsers, where one platform owner supplies cooperative threads, chosen files and downloads in place of the operating system."
kind: reference
status: draft
implementation: incomplete
---

# Web build

The browser build runs the desktop interface and the shared engine in a browser tab, so a photograph can be opened and processed without installing the app. It is a supported build and test target beside the native builds. It is published at `foveonic.app/try/`, built from the latest published release, and at `foveonic.app/canary/`, built from `main`, as [the build](#build) describes.

## Browsers

- The build needs WebGPU and WebAssembly JavaScript Promise Integration (JSPI). Current desktop Chrome and Edge have both, as does Safari 27 on macOS and iPadOS. The checks run in Chrome; Safari is untested so far.
- The page checks both features before it loads the interface, whose event loop needs JSPI as soon as it is imported. On a browser without either, the page names what is missing and asks for a browser that has them, without naming one. The web check removes JSPI before the page loads and confirms the message shows and the interface is not loaded.
- WebGL is not a fallback. The engine needs WebGPU compute.

## One platform owner

`foveonic::platform` owns everything that differs between native targets and a browser.

- `platform::CAPABILITIES` is one constant per target that states what the build supports. Shared code reads it instead of checking the target where it answers the question.
- `platform::thread`, `platform::sync`, `platform::files` and `platform::storage` are the only paths to threads, locks, channels, original files, exports and small records. Native targets re-export or wrap the standard library unchanged.
- A Clippy configuration in `platform`, applied to the browser build by the change gate, rejects direct use of standard threads, locks, channels, clocks, crossbeam channels and file opens elsewhere. Work that runs only natively, such as the disk cache and support logs, allows file opens where it is declared.
- Code checks the target only through the names `macos`, `windows`, `linux` and `browser`, so one search finds all target-specific code. `platform/targets.rs` defines them once and each crate's build script declares them. `windows` is Rust's own name. Cargo manifests cannot see these names and keep raw target checks. Checking the processor, such as Apple silicon against Intel, is not a target check.
- A module that exists only for one target is selected where it is declared, such as the Perfetto trace backend, the JPEG XL encoder, the system inventory and the interface's `host` module.
- The interface's `host` module owns the entry point, dialogs and the storage location for each target.

`platform` also owns operating-system services that shared code asks for: a thread's scheduling urgency and the machine's boot identity. Other subsystems keep their own per-target code where it serves them: the `gpu` module's device-memory readers and Metal's failed-command count, and the interface's window, display, startup watch, support log, icon and Finder-preview code.

### Capabilities

| Capability | Native | Browser |
|---|---|---|
| Threads | Operating-system threads | Cooperative tasks on the page's one thread. The build has no worker threads. |
| GPU memory limit where the device reports none | none | 2 GiB |
| System-memory target | Automatic default | 3 GiB at most: the 4 GiB module heap less 1 GiB for what the ledger does not count, such as code, stacks, the interface and decoded originals |

Other differences belong to the module they concern:

- `gpu::instance_descriptor` chooses the GPU backends for every target, WebGPU in a browser.
- `files::write_output` stages each export through `platform::files::stage`, beside its destination, and publishes it whole. In a browser the stage is the destination itself, since a download arrives whole.
- The disk cache needs `platform::files::temporary_directory`. Without one, as in a browser, the cache starts disabled and the settings offer no control for it.
- The JPEG XL encoder says whether the build has it. libjxl does not build for browsers.

The browser's stand-in types claim `Send` and `Sync` because the build has no worker threads. Adding a worker thread to the browser build requires replacing them first.

## Scheduling

- Each spawned thread runs as a cooperative task with its own stack. A task suspends through JSPI, so no engine function is asynchronous.
- A task gives way at a priority checkpoint once it has run for 8 ms, half a 60 Hz frame, so the page can draw.
- Blocking waits park the task until a send, receive, unlock, notification or timeout wakes it. Locks, condition variables and channels do not poll. Each crossbeam channel in the interface wakes only the tasks waiting on it.
- GPU submission waits park until a submission retires, with the short poll interval as a fallback, because they also watch for a lost device and cancellation.
- Only a task can wait, sleep or block on a future; the page's own calls assert they do not.
- The page checks, whenever a task gives way and when it finishes, that its stack pointer is inside its stack region and that a word written at the region's lowest address is intact. This catches most overruns, not all. A task caught when it gives way stops with an error on the console; one caught when it finishes is reported there.
- A finished task's task-local values are dropped.
- The time slice counts from the task's last turn back to the page. Wakes resume tasks without giving the page a turn, so they do not restart it.
- A task never suspends while it holds a lock. Time-slice yields are skipped while a lock is held. A blocking wait under a lock writes an error with its location to the page's console, and the headless check fails on console errors. The page's own calls, such as drawing a frame, therefore never find a lock held by a suspended task.
- CPU pool work runs inline on the calling task. A pool adds no capacity on one thread, and pool jobs from different tasks must not interleave on one deque.
- Every task shares the thread that draws the interface, so the web build runs less in the background rather than packing more into each frame. Work that only fills the disk cache, such as reading neighbours ahead and storing selections and previews, does not run there.
- A `platform::sync::OnceLock` whose initializer suspends parks other tasks that ask for its value until it finishes. The page's own calls must not wait on one.
- Graphics programs build one at a time on the startup task, which reports each one, so the startup progress advances.

## Files and records

- The person chooses a folder or files. The page registers each chosen X3F file under a path, and the engine reads byte ranges of it through `platform::files`. A chosen folder includes its subfolders, so a memory card's root opens with the photos in `DCIM`. A chosen folder opens even when it holds no photos.
- Shared code reads and writes every record through `json_file`, under its native path, as natively. The page decides where each one lives, in `records.js`:
  - Editing recipes and ratings sit in the `foveonic` subfolder beside the photos, as natively. When the person chooses a folder, the page asks to write it. If the browser grants that, the folder's files are the only copy: the page reads them when the folder is chosen and writes each edit back, creating the file when missing. A write replaces the whole file when it closes, and writes to one file finish in order. The engine does not wait for the write, so a failure cannot reach it: the page reports it in the console, stops writing that folder, and keeps that edit and later ones in page storage. Changes made to the files from outside the page after the choice are not seen.
  - When the folder cannot be written, such as photos picked one by one on Safari or an iPad, or a folder whose write permission was declined, the page reads the picked recipe and ratings files with the photos. A picked `name.x3f.json` belongs to `foveonic/v3`. A version 2 file with that name belongs to `foveonic/v2`. An earlier `name.x3f.foveonic.json` or `ratings.json` belongs to `foveonic`. A failed read or incomplete listing must protect the affected record from fallback and replacement. An edit is kept in page storage under the photo's identity, its name, size and modification time, and that copy is read from then on in place of the picked recipe. Picked photos all appear in one folder and cameras reuse names, so a photo with the same name from another card neither sees this edit nor loses its own picked recipe. For ratings, page storage keeps only each photo whose rating the person changed, including to unrated. Reading rebuilds the ratings file from the picked one with those ratings in place, or from the last kept file's format when none was picked. Edits kept by path before this rule are ignored.
  - Records outside the chosen folders, such as settings, stay in page storage.
  - Builds served at different paths of one site, such as `/try/` and `/canary/`, share its page storage, so each keeps its records and remembered folder under names that start with its path. A build at the site's root keeps the plain record names. Each service worker is scoped to its build's path and removes only files under it.
- In browsers with a folder picker, the page remembers the last folder it opened, in IndexedDB, and reopens it on the next visit. If the browser still lets the page write it, as Chrome's "Allow on every visit" keeps, it opens at once. Otherwise a "Reopen" button above the interface asks again, since asking needs a click. Declining write access opens the folder read-only; declining reading too, or a browser that refuses without asking, leaves the normal empty start. A folder that has moved or been deleted is forgotten once the page may read it. Opening another folder replaces the remembered one.
- Process offers each export as a download, in any format but JPEG XL. Exports start in JPEG, which any device opens, where native exports start in DNG. The destination reads "downloads".
- The disk cache is off. Previews and decoded originals are not kept between sessions.

## Build

`scripts/web_build.py` builds the page into `.local/web`, and `--serve PORT` serves it locally. It installs the `wasm-bindgen` CLI that matches `Cargo.lock` into `.local/tools` when that version is missing. The browser link flags are in `.cargo/config.toml`, so a `RUSTFLAGS` variable, which replaces them, must not be set.

Everything the page loads after `index.html` sits in a folder named by a hash of its contents, so a browser may keep those files for good. Only `index.html`, and the other files a browser asks for by a fixed address, change in place.

A service worker, `service_worker.js`, makes reloads instant and the page usable offline. It needs no list of files:
- Files in the hashed folder come from its cache once stored, since they never change. It stores each one the page fetches through it, and the page hands it those it loaded before the worker took control, so the first visit already works offline.
- `index.html` comes from the network when it can, past the HTTP cache, so a new build is picked up on the next load. When the network fails or answers with an error, the cached page is used.
- Storing happens in the background, so it neither delays a response nor fails one.
- Each new `index.html` removes the cached files of other builds.

A web app manifest names the page, so an iPad can add it to the home screen. It has no icon yet.

The [site workflow](../../.github/workflows/site.yml) publishes two builds beside the website, in one GitHub Pages artifact. Every address a page, its service worker and its manifest use is relative, so each works under its path and its worker's scope is that path.
- `foveonic.app/try/` follows releases: it is built from the latest published release with that release's own `web_build.py`, when a release is published and on every run. A published release starts a manual run on `main` rather than deploying from the release run, whose deployment reports success but leaves the site unchanged. A release's build is cached by its tag, so it is rebuilt only when the release changes. A release from before the browser build has no `web_build.py`, and the site then goes out without `/try/`.
- `foveonic.app/canary/` follows `main`: every push to `main` that changes the site or what the app is built from publishes it. Its build is cached by the hash of those sources, so a site-only push reuses it. If it fails, the run reports the error and the site and `/try/` go out without `/canary/`. It needs no setting beyond the `main` branch the environment already allows.
- The page title shows the version and commit, so a report from either build names it.

Trunk was tried and not used. For the page's module it always adds a script that imports the generated glue and starts the module, and the glue's import evaluates the event loop, which needs JSPI. The feature check could then no longer run first. Trunk's worker mode adds no such script but leaves the glue and module unhashed.

## Reduced on the web

- No disk cache, JPEG XL export, import copies, Perfetto trace capture, system inventory or support-log files.
- Noise calibration cannot choose files.
- Memory follows the one ledger with separate CPU and GPU totals, whatever the hardware shares, because the module heap does not hold GPU memory. Automatic means 3 GiB of system memory and 2 GiB of GPU memory, which the settings show in decimal units as 3.2 GB and 2.1 GB. A memory preference can lower either total but not raise them. The 2 GiB GPU limit is a fixed default, and the out-of-memory retry remains the backstop.

## Checks

`scripts/web_check.py` builds the browser interface, runs it in headless Chrome for Testing, opens one Merrill, one Quattro and one Classic file, processes them to JPEG downloads and compares each with a native CLI export of the same file. It also opens a memory card's folder tree, checks where editing recipes are kept, and measures frame pacing and the heap, described below. It finds the newest Chrome for Testing that Playwright installed, unless `--browser` or `FOVEONIC_CHROME` names one. It is part of the [change gate](../testing-coverage.md#change-gate), on the macOS host.

The reload checks load the page once, then reload it and require that the server was asked for no file in the hashed folder. They then serve the same build with a changed app module, reload once and require the new module, with only the new build's files cached. Working offline is not checked.

The reopen check opens a private-storage folder, reloads the page and requires the folder to reopen without the button, with an edit reaching its recipe file. Private-storage folders are always writable, so the button and the permission prompt are left to a person's trial.

The recipe checks drag the Warmth slider in a writable folder and read the recipe file the page wrote. A folder holding that recipe, and the photo picked with it one by one, must then open with the edited value, and an edit of the picked photo must reach page storage. Headless Chrome cannot answer the folder picker, so the checks use folders in the page's private storage, which are always writable; the permission prompt and declining it are untested. A site check serves the build at `/try/` and `/canary/` of one origin and requires the version in the title, and that a folder and an edit made at the first path are neither remembered nor seen at the second. `scripts/test_web_records.py` covers where reads and writes go, including ratings, settings and a failed folder write. It needs Node.js and is skipped without it.

The check drives the page through the interface's automation snapshot rather than screen positions. It presses buttons by their label and waits for conditions, such as the photo it opened being shown with its view no longer loading, instead of fixed delays. The page exposes the snapshot, the heap size and the build's system-memory limit to the check.

The comparison decodes both JPEGs without color conversion and compares every fifth pixel byte, skipping alpha. Browser and native shader compilers round differently, so the check allows these levels. The Quattro level is a baseline measured in the spike; the owner pinned the Classic and Merrill levels.

| Photo | Family | Bytes that differ, at most | Largest difference |
|---|---|---|---|
| `merrill-hazy-coast.x3f` | Merrill | 0.03% | 7 of 255 |
| `dp3-quattro.x3f` | Quattro | 0.25% | 9 of 255 |
| `dp1.x3f` | Classic | 0.011% | 3 of 255 |

Settings: each photo's defaults with As Shot white balance and color mode, JPEG at the default quality. The Quattro level was measured on an Apple M1 Pro across five Quattro examples in the spike. The Classic and Merrill levels are this engine's measured differences on the same machine, pinned by the owner on 2026-12-06.

The differences come from noise reduction. With every other stage turned off in turn the differences stay, and with noise reduction off both exports match native byte for byte. The likely mechanism is that the noise filters turn a floating-point distance into a weight-table index, so a last-bit rounding difference between the browser's and the native shader compilers picks a neighbouring weight for a few pixels.

The check fails on any page error, a missing download, a different image size or a difference above these levels.

The check builds a card as a camera writes it, `Untitled/DCIM/100SIGMA/SDIM0001.X3F`, in the page's private storage, because nothing can answer the folder picker in a headless browser. It opens the card's root and fails unless the photo's export arrives.

The check records frame pacing while the example folder opens and during later interactions, with the pointer moving throughout, since headless Chrome slows the frames of a page left without input. These are latency evidence, not a pass or fail.

Opening eight large photos in a row, Quattro H, Quattro and Merrill, must not crash, and the heap after each must stay below the build's system-memory limit.

## Open questions

- Revisit the 2 GiB GPU memory default with measurements.
- Confirm the 1 GiB heap margin with measurements of what the ledger does not count.
