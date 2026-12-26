---
summary: "What the 2026-12 architecture consolidation left open: in-flight branches, approved follow-ups, deferred decisions and failures that predate it."
---

# Architecture consolidation: what is left

Written 2026-12-13 to close the consolidation round (track C, test markers, GPU memory, SD1, read-ahead and embedded-preview removal). Main at `5d1f44bf` has all of it. Everything below is not done.

## Parked

- **Full-size images keep only their texture; the loupe works like zoom.** A memory optimization and a loupe smoothness change; nothing is broken without it. Parked 2026-12-13 on branch `work/full-size-texture` (no worktree): `3e4d0106` is the loupe change; `47948a2d` is an unreviewed WIP commit of the texture and scopes rework (41 files, +671 −1830, deletes the window's `rendering/worker/presentation.rs`). The code compiled and focused tests passed when parked; specs and docs, the review, full checks, measurements and byte-identity are not done. Owner, 2026-12-13: that dropping one duplicate image buffer touched many files (the render coordinator, requests, matching, the worker, the viewport, memory accounting and several scenarios) is evidence of why the repository refactor should come first; revisit this slice on top of it rather than rebasing the WIP as is. Owner decisions:
  - A full-size image keeps its display texture and its restart input (`linear.edits`), not an f32 copy. The f32 copies are held by the window (`RenderResult.artifact.content`, the worker's `Presentation`), not the scheduler.
  - Scopes read the display texture for every image. Viewport scopes measure exactly the visible area (patch texture, or the visible crop of the full-size texture, through crop, rotation and patch origin); whole-image scopes measure the whole image's texture. Stop if the texture is display-converted rather than half-float rounding of today's values.
  - Crop or rotation recomposition re-renders from the restart input.
  - The loupe plans the same full-size follow-up as zoom under `background_full_image_completion` and uses zoom's 64 px overscan (`smart::patch_region`). Committed at `3e4d0106` with spec changes; not yet measured or reviewed.
  - Expected saving: 176–235 MiB per full-size Merrill image. Measure with `zoom-pan`, `loupe-pan`, edit-to-refresh time and `compare --memory`.

## Approved, not started

- **Remove Quattro's whitelist.** `validate_photographic` / `normalize_photographic` in `render/recipes/quattro/controls.rs` duplicate the control table's families and ranges. Write four behavioral tests first: a Quattro render refuses every non-default Merrill-only field through `validate_for_camera` alone; a Quattro photo with Corrections on renders the same pixels with `repair`, `despeckle` and `highlight_restoration` set or cleared; an older recipe with exposure beyond ±4 EV or sharpening beyond ±2 renders clamped; a Smooth/Crisp `detail` with no level is refused.
- **Guarded checkpoint areas, small version.** Proposal on branch `design/guarded-storage` (`plans/guarded-checkpoint-areas.md`, `f250e2ee`) needs trimming to what the owner approved: a checkpoint keeps an area of up to 4 rectangles (past 4, the bounding rectangle), computed when stored from its readers' support rules; a `Frame { radius }` support rule; one pack/unpack copy kernel; the Merrill monochrome histogram reads its directional guide through a window. No patch growth (coverage stays in the cache key) and no re-packing after storage; add re-packing only if the memory-pressure scenario shows memory stranded in oversized checkpoints. Replaces the removed border node and recovers about 61 MiB per monochrome Merrill photo.

## Recorded directions, waiting on the owner

- **App event stream and undo history.** `plans/app-event-stream.md` (committed `c91cd3d5`; active, not started). One ordered stream with action and observation topics; undo is an action; actions use `controls::apply`. The [session contract](../docs/specs/session-history.md) settles history scope and lifetime. File actions remain open. Known symptom until then: the `zoom-pan`, `loupe-pan`, warm-edit and multi-edit scenarios can read retained memory one trim early (commented at each site).
- **Second bound on spare GPU memory.** [Earlier memory trials](./archived/one-memory-ledger.md). Punted until the single-pool allocator from the optimization research work merges.
- **Windows device loss.** windows-box (UHD 630) loses the device in about half the original-file GPU tests on main, likely Windows' 2 s per-submission limit on full-size Merrill passes, cascading through each test binary's shared device. Deferred until users on integrated GPUs report it: splitting long passes for slow integrated GPUs, and reacquiring the device without a restart (the engine and window share eframe's device, so both must be recreated). Until then the first device-lost failure in a test binary is real and later ones are knock-on. Do not raise `TdrDelay`.
- **egui 0.38** after the next release (`explore/egui-038`).
- **Help system** (`work/help-system`) must rebase and read controls from `render/controls.rs`.

## Small follow-ups found during the round

- The Merrill monochrome recipe names its node kinds `Stage::…`; `docs/architecture/concepts.md` calls them nodes.
- Track C: the batch opens a photo without a sidecar twice; `Settings::validate_values` still holds ranges the control table also holds (one owner for value ranges needs field-by-field tests); `export.rs` keeps `entries_for` and `saved_recipe` for unit tests.
- The v1 settings fixture was written by a main build in v1 format, not by 0.11.1.
- Monochrome histogram options not taken: one dispatch per strip (byte-identical, lets other work interleave); exact integer bin sums for a parallel whole-frame histogram (changes output; needs owner approval on photographs).
- A public original SD1 test file: the user-supplied files are private; asking the user to donate one is the owner's call.

## Failures that predate the round

- media-box `foveonic-gpu-originals` run unsharded runs out of GPU memory from about the 60th test (passes sharded).
- macOS `a_command_buffer_the_driver_aborts_fails_only_its_job_which_runs_once_more`.
- `classic_small_preview_originals_keep_controls_and_match_fresh_sessions` (DP2).
- windows-box `continuous_drag_makes_progress_then_settles_with_matching_scopes`.
- The docs-index `generation_is_idempotent…` test fails only in the full workspace run (copy race).
