---
summary: "Track C of the coherence cleanup: one core export path for the app and the command line, one batch output naming rule, command-line flags generated from engine control descriptions, and export on the scheduler."
---

# One export path

**Next** — The export and controls changes landed. For the approved [Quattro follow-up](#decisions-for-the-owner-to-check), cover the four behaviours listed there with tests before removing the separate list of accepted settings.

**Review goal** — The camera validation path enforces the supported fields while preserving the agreed rendering and legacy recipe behaviour. Review duplicated value ranges separately.

Implements track C of the [coherence cleanup](./coherence-cleanup.md#tracks), [render scheduler](./archived/render-scheduler.md) step 10 and the "smaller command-line copies" and "command line offers the engine's controls" items. Requirements: [output strategies](../docs/specs/output-strategies.md), [import workflow](../docs/specs/import-workflow.md), [render scheduling](../docs/specs/render-scheduling.md) and [application workflows](../docs/specs/application-workflows.md). Finder previews use the shared preset rules. The [backlog](./backlog.md#owner-decisions) covers the remaining Finder work.

Owner direction, 2026-12-11: command-line changes may break scripts, since only the team uses the command line. Flags may be renamed and commands removed without a compatibility path. The command line cannot follow the app fully automatically. Derive what can be derived and name what a person still keeps in line. A release-review step checks that remainder.

## Review guide (2026-12-12)

This records the review of `work/track-c-2` against `3f385a4f`. The changes merged in `5d1f44bf`.

### What changed

- **Export on the scheduler.** The app's batch plans every photo, opens each original (after copying it, for an import) and submits its exports as Export jobs to the render thread beside the photo view's work. The command line runs the same `export::Exporter` with a minimal host. `render::Host` has defaults for the questions a minimal host does not care about, and test DNGs are written through the Exporter (`export::write_for_test`).
- **One control table and one apply.** `render/controls.rs` lists all 88 editing controls: id (a JSON pointer into the recipe), label, the families that offer each with its values, and its command-line flags. `controls::apply` gives a photo a map of entries and is the one path for paste, presets, family defaults, opening a saved recipe and the command line. Entries a photo's family cannot take keep the photo's value; entries not in the map leave it unchanged. Presets are a name and entries, defaults are entries per family, and settings move to `settings.v2.json` with a migration from `settings.v1.json`. Command-line help and parsing come from the table, and `--verbose` lists what each photo skipped. The cross-family paste bug is fixed.
- **Conversion recipes.** `convert INPUT_OR_DIR... [--recipe camera|defaults|preset:NAME|sidecar] [--output DIR]` replaces `batch`; `render INPUT OUTPUT` stays. Both call `export::plan_conversion`.
- **Whole-scope review** fixes (see "Final review round").
- **This round:** the three failing scenarios' checks, and tightening (below).
- **Owner decisions (2026-12-13):** main merged at `c91cd3d5`; the outcomes are in the decision list below.

### Scenario check changes (this round)

`lifecycle-journey`, `lifecycle-journey-monochrome-capture` and `background-edit` failed on the MacBook at `d3334b43` and passed on main. Each check change follows agreed behaviour, and none hides a product bug:

- **Copy check** (`smoke/lifecycle.rs`): the clipboard now holds `{"foveonic_settings": 1, "entries": ...}`, as decided, so the check compares it with the copied photo's family entries instead of decoding a whole recipe.
- **Paste check**: the journey pastes a Merrill photo's settings onto a Quattro photo, which by the one-apply rule takes only the entries its family offers. The old check required every photo's authored edits to equal the copied photo's. The new one requires each photo, loaded and recorded, to hold every copied entry its family offers. The first fix looped over the photo's own entries, which would let a never-applied noise value pass; review caught it, and the check now loops over the copied entries.
- **Background edit** (`smoke/background.rs`): the batch now plans every photo before opening the first (a recorded decision), so an edit made as soon as import decisions were saved could land before any batch photo began. The edit now waits for the imported copy, which opening starts with. The scenario still fails if the batch ends before the edit.
- **Trace analysis** (`scripts/profiling/trace_analysis.py`): a batch photo spans several scheduler jobs, so it is recorded as an elapsed interval when it ends rather than as a scoped slice. The analysis reads it as such. It measures back from the event's own time by `duration_ns` rather than comparing the backend's CPU-clock `start_ns`/`end_ns` with trace time, which need not share a clock.

### Tightening (this round)

- `RecipeDefaults` is the defaults' one name; the `Defaults` and `editor::Defaults` aliases are gone.
- `RecipeDefaults::open(saved, record)` is the one way a photo opens, for the editor, the batch, Finder-preview keys and the Before view. It replaces `taken_recipe` and `for_record`. The batch still opens a photo without a sidecar twice (once at scan with the defaults, once at planning, which returns it unchanged): opening sidecar photos at scan would read every scanned photo's summary, which the memory fix removed.
- The Family trait's `exposure_range` and `reference_sharpening_range` are gone. Sliders take their widest span from the GUI (`EXPOSURE_SPAN`, `CAMERA_SHARPENING_SPAN`) narrowed to the table's range (`controls::number_range`, GUI `slider_span`), so Quattro's exposure and sharpening limits live once in the table.
- `controls::camera_offers` is the one "camera offers this option" check, replacing `offers_color_mode`, the apply's own check and two `camera_options(..).contains` calls.
- Small cleanups in `controls.rs` (help's number form shared, the camera's recipe read directly, the flag parser reuses `finite`).
- Five duplicated tests removed or narrowed.
- Not done: **one owner for value ranges.** `Settings::validate_values` still checks the ranges the table also holds (tone ±2, highlight amount 0..1 and so on). It runs on every render and every sidecar read without a family, so taking its ranges from the table means a JSON round trip per render, and tests cover the table against `validate_for_camera` (`family_ranges_are_what_validation_accepts`) but not against `validate_values` field by field. The export conversion helpers `entries_for` and `saved_recipe` stay because unit tests use them.

### Production lines

Non-test Rust in `crates/*/src` (excluding `*_test.rs`, `tests.rs`, `tests/` folders and a `#[cfg(test)] mod tests` block at a file's end), counted by one script from `git show` at each commit: 146,850 on main (`3f385a4f`), 147,821 at the start of this round (`418f0f50`, +971), 147,789 at the end (+939 against main, −32 this round). About 400 of the growth is the settings v1 migration step. The earlier rounds' figures below (+961) used a different count of the same files, so compare the three numbers here with each other only.

### Decisions for the owner to check

All are under [decisions](#decisions-taken-for-the-owner-to-check); the ones most worth a look:

- Settings move to `settings.v2.json` with a migration. The `settings-v1.json` fixture is now the owner's own file, last written by a build of main in v1 format, not by 0.11.1 (owner, 2026-12-13). It has no presets, so the preset cases use the library 0.11.1 brought over from `unversioned-settings.json` unchanged.
- Converted presets merge by name only within one scope and when they agree, otherwise `Name (Family Scope)`; a merged preset joins only the first of its name.
- Out-of-range values are skipped, not clamped; controls a family lacks are skipped silently; choices a camera lacks and out-of-range values are reported.
- Opening a photo no longer saves a fitted recipe; validation refuses non-default values in fields a family does not offer.
- The clipboard holds entries; 0.11.1 clipboards do not paste.
- `convert` replaces `batch`; `preset:NAME` applies over the family defaults, as the app applies a preset to a photo opened without edits, and a Finder preview with a preset follows (owner, 2026-12-13); `sidecar` fails a photo whose sidecar is unreadable; flags replace the recipe's entries in one apply; the command line reads `settings.v2.json` only.
- The app's batch opens each original before submitting its exports (alternative: a source-ready handle on the request), and plans every photo before the first export.
- Quattro's graph reads `/reconstruction/noise_enabled` and `/reconstruction/detail_enabled` (`recipes/quattro.rs` zeroes noise, or sets Smooth/Crisp to one half, in both renderings), so its Noise and Detail section now shows them. It never reads `/monochrome/detail_enabled`, so that switch is offered on Merrill only and paste skips it for Quattro (owner, 2026-12-13).
- Monochrome noise stays one control shared by Merrill and Quattro: the levels mean the same thing directionally (owner, 2026-12-13).
- **Follow-up slice after the merge (owner-approved): remove Quattro's `validate_photographic`/`normalize_photographic` whitelist**, which stays beside the table until then. It still keeps `/monochrome/detail_enabled`, which the table no longer offers on Quattro. Removing it needs behavioural tests first: a Quattro render refuses, through `validate_for_camera` alone, every non-default field Quattro does not offer (Merrill speckle, banding, shadow, ColorDQ and noise-method fields); a Quattro photo with Corrections on renders the same pixels with `repair`, `despeckle` and `highlight_restoration` set or cleared (the quirk the whitelist keeps); a recipe from an older version with exposure beyond ±4 EV or sharpening beyond ±2 renders at the clamped value; and a Smooth/Crisp `detail` that maps to no level is refused.
- Panels and sections stay GUI-only layout that refers to control ids (owner decision).

### Shared and per-family controls

88 controls in the table:

- **Shared by all three families (44):** white balance, color mode, rendering, automatic exposure and its source, tone method, base response, tone (contrast, shadows, highlights), the four HDR tonal ranges, brightness, local contrast, dehaze amount and haze color, warmth, tint, picked neutral, saturation and its method, universal saturation, saturation contrast and the three band saturations, clipping protection, the three color-editor values, the five universal sharpening values, the five section switches, crop and rotation.
- **Shared, with per-family values (3):** exposure (Quattro ±4 EV, others finite) and camera sharpening (Quattro ±2, others nonnegative); bad-pixel repair (Merrill any threshold, Classic camera or off).
- **Merrill and Quattro (6):** monochrome mix, monochrome noise, noise and detail switches, chroma and luma noise.
- **Merrill and Classic (2):** despeckle, highlight restoration.
- **Merrill only (29):** monochrome detail switch, monochrome banding and texture (5), speckle method, threshold and size, the four shadow-neutralization values, highlight threshold, method and the two color-field values, row correction, ColorDQ gain, column noise, the four texture-restoration values, noise method, and the four banding-correction values.
- **Quattro only (3):** monochrome Smooth/Crisp, highlight recovery, Smooth/Crisp.
- **Classic only (1):** noise reduction as a whole (`/reconstruction`, on or off).

### Checks at `58c0b086`

- **This Mac:** formatting, native and browser Clippy, the documentation index, the three Python suites, and the core and app unit tests after each tightening step.
- **MacBook (M1 Pro):** `foveonic-gpu-originals` (sharded with media-box, 213 tests), `foveonic-gui-gpu-originals`, `foveonic-gui-gpu-macos`, `command_line-gpu-originals`, `smoke-editor`, `smoke-import`, `smoke-multi`, `smoke-workflow`, `smoke-keys` (copy and paste), `capture-save-exit` and the scenarios `lifecycle-journey`, `lifecycle-journey-monochrome-capture`, `background-edit` and `choice-journey`: all passed. `foveonic-gpu-originals-macos` failed only `a_command_buffer_the_driver_aborts_fails_only_its_job_which_runs_once_more`, as on main. The three scenarios also passed at `bdd5295c`, before the tightening.
- **media-box (RTX 3050):** Python suites, workspace tests, `foveonic-gpu`, `foveonic-gui-gpu`, `foveonic-gui-gpu-originals`, `foveonic-gui-originals`, `capture_export-gpu-exiftool-originals`, `command_line-gpu-originals`, `quicklook_preview-gpu-originals` and its three shards of `foveonic-gpu-originals`: all passed. Sharded, the group did not run out of GPU memory as it does unsharded.
- **windows-box (Intel UHD 630):** workspace tests and `capture_export-gpu-exiftool-originals` passed. `foveonic-gpu-originals` failed 119 of 213, 110 of them with "Parent device is lost"; every failure is either among main's 117 or, for two tests main's group does not run, the same device loss. `foveonic-gui-gpu-originals` failed only `continuous_drag_makes_progress_then_settles_with_matching_scopes` ("detail starved image publication"), as main does on this host. `command_line-gpu-originals` failed `convert_writes_beside_the_original_with_each_recipe`, new on this branch, twice in a row: the `defaults` conversion (Merrill monochrome defaults over three photos) loses the device after `preset:Mono` succeeded. Main has no such test and passes its three. This is the host's known device loss under Merrill renders, but it is reproducible and new coverage, so it is listed for the owner rather than waved through.
- Commits after `58c0b086` change only this plan.

### Checks at `a55a05f6` (owner decisions)

- **This Mac:** formatting, native and browser Clippy, workspace tests and the documentation index: passed.
- **MacBook:** `command_line-gpu-originals`, `smoke-editor`, `smoke-keys` (copy and paste), `smoke-multi`, `smoke-noise` and `scenario-lifecycle-journey`: passed.
- **media-box:** `command_line-gpu-originals`, `foveonic-gui-gpu-originals` (no `gui_correctness-standard` job exists; this group holds the GUI correctness tests), `quicklook_preview-gpu-originals` and the Python suites: passed.

### Measurements

- **Memory and latency** (`coordinate.py compare --memory` on the MacBook against `3f385a4f`, default workflows): within noise. Warm edit 16.7 → 16.7 ms, cached switch 33.1 → 33.2 ms, initial selection 1,082.7 → 1,087.6 ms; peak memory 840.4 → 842.0 MiB (warm edit) and 1,595.8 → 1,612.4 MiB (cached switch, p 0.065, below its 47.9 MiB floor).
- **Command-line batch of eight JPEGs** on the MacBook, alternating builds in one session: main (`batch`) 4.80 and 4.86 s warm, 5.20 and 5.46 s cold; the branch (`convert --output`) 4.84 s warm, 5.44 s cold. The per-stage render profile is the same for both. An earlier session's main figures (4.6 s warm, 5.1 s cold) were faster on both builds, so compare within one session only.

### Pre-existing failures (not caused by track C)

- media-box `foveonic-gpu-originals`, run unsharded: out of GPU memory from about the 60th test (51 failures on main at `35ef91f5` too).
- windows-box: the device is lost in 117 of 235 `foveonic-gpu-originals` tests on main (`3f385a4f`).
- macOS `a_command_buffer_the_driver_aborts_fails_only_its_job_which_runs_once_more` fails on main.
- `classic_small_preview_originals_keep_controls_and_match_fresh_sessions` fails at `35ef91f5`, before the track.
- windows-box `continuous_drag_makes_progress_then_settles_with_matching_scopes` fails on main (`3f385a4f`) too.

## Inventory

Paths refer to the code at `bf946c4d`.

### Paths that write a file

| Path | Render | Write | Existing output | Events | Recipe |
|---|---|---|---|---|---|
| GUI `export::write` (`foveonic-gui/src/export.rs`), called by the batch worker for Browse and Import | `render_native_photo_with_progress` on a `NativePhoto`, or `dng::write_source` | Staged and published by `importing::write_output` | Chosen free by `export::next_path` under the batch's conflict policy | `operation.started` "Export started", `artifact.published` "Export saved", component `export`, phase per step | Sidecar or the user's default recipe, frozen at submission. Section switches and TIFF space come from processing preferences. |
| CLI `render` (`foveonic/src/main.rs` `convert`) | `Engine::render`, a fresh render outside any working photo | `Engine::write_image` straight to the destination | Checked in `main`, again in `write_image`, then `create_new` | "CLI render started", "CLI export saved", component `CLI` | Camera defaults plus flags. No sidecar, no default recipe, no sections. TIFF space is a recipe flag. |
| CLI `export-dng` | `dng::write_source` | `write_output` with Overwrite | Checked in `main` before opening, then overwritten at publication | "CLI DNG export started", "CLI DNG export saved" | As `render` |
| CLI `batch` | `convert` per photo | Straight to the destination | `batch_jobs` rejects existing outputs and case-folded duplicates before any work | As `render` | As `render`. Stops at the first failure. No DNG: `--format` lists four formats. |
| `dng::write_file` (core) | `dng::write_source` | `write_output` with Overwrite | None | `dng.source` error only | Caller's settings. Only the `export_dng` example calls it. |

Tests call `dng::write_source` (`tests/capture_export.rs`) and the GUI's `export::write` (`import_review_test.rs`) directly. Quick Look renders previews with `Engine::render` and writes no file.

So there are five ways to write an export, two render paths (a working photo in the GUI, a fresh render in the CLI) and three output naming rules: `export::next_path` (GUI exports), `importing::available_name` (GUI imports, which must keep the original, its sidecar and every output under one stem) and `batch_jobs` (CLI).

The worst differences:

- A failed CLI `render` or `batch` leaves a partial file. Only the GUI and `export-dng` stage the output.
- The existing-output check is made in `main`, in `batch_jobs`, in `Engine::write_image`, by `create_new` and at publication.
- The CLI batch stops at the first failure. The GUI continues and lists the failures.
- The CLI batch cannot write DNG.
- Export does not run on the scheduler. The GUI batch worker renders on its own thread with an Export-tier executor and the priority gate, and the CLI calls the engine directly. [Import workflow](../docs/specs/import-workflow.md) and [render scheduling](../docs/specs/render-scheduling.md) already require Export jobs in the Scheduler queue.
- The CLI writes the TIFF color space into the recipe. The GUI keeps it an output preference that overrides the recipe.

### The control contract the flags would derive from

There is no list of controls today. The pieces are:

- `Settings` and its nested controls, addressed by JSON pointer. GUI panels name each field by pointer (`multi_edit_controls::field`), and `Family::owns_field` answers by pointer prefix.
- Defaults from `camera_settings` and `Family::editing_defaults`. Families answer `exposure_range`, `reference_sharpening_range`, `default_noise_controls_for_metadata` and the `*_active` questions.
- Value checks in `Settings::validate_values` and each control's `validate`, with ranges written inline. A few ranges are constants (`TextureControls::AMOUNT_RANGE`, `PerceptualGrade::SATURATION_RANGE`, `MerrillSpeckleControls::THRESHOLD_RANGE`).
- GUI slider ranges and defaults, mostly written inline in each panel.
- The CLI's own hand-written parser (`options.rs`, about 300 lines) and help text (`USAGE`, about 95 lines). The profiling examples include `options.rs` by path, and the profiling scripts pass its flags.

The CLI drifted from these: `--fine-detail` says 0..2 but 3 is accepted, there is no way to turn noise reduction off, `--processing-quality` has no effect, and several flags (`--highlight-mode color-field-local`, `--adaptive-*-limit`, `--color-sensitivity`) write combinations of fields that no app control writes.

## Design

### Core export

A new core module, `foveonic::export`, owns writing one photo's outputs. The GUI's `export.rs` moves there and the CLI's copies go.

```rust
pub struct Output {
    pub path: PathBuf,
    pub format: Format,
    pub encoding: EncodingOptions,
    pub tiff_color_space: Option<TiffColorSpace>,
    pub sections: ProcessingSections,
    pub conflict: ConflictPolicy,
}

/// Fill camera choices, apply `for_export`, render or build the DNG,
/// encode into a staged file and publish it under `output.conflict`.
pub fn write(engine, photo: &mut NativePhoto, recipe: &Settings, source: &Path,
             output: &Output, profile, progress) -> Result<()>;

/// The one batch naming rule: the source's stem, then `-1`, `-2`, … until the
/// name is free under `conflict` and not reserved by an earlier photo of the batch.
pub fn output_path(source: &Path, directory: &Path, format: Format,
                   conflict: ConflictPolicy, reserved: &HashSet<PathBuf>) -> Result<PathBuf>;
```

- Support events, trace scopes and phases are the GUI's. The CLI's `CLI render started` events go.
- Rename refuses an existing destination before rendering. The command line also checks encoder choices once before opening any photo. Overwrite replaces it atomically when the new file is complete.
- Reserved names are an `importing::Reserved` set that compares without case, keeping the CLI's protection on case-insensitive volumes. `importing::available_name` stays beside `output_path` and shares that set: it reserves the original, its sidecar and every output under one stem, which is a different question.
- `dng::write_file` and the `export_dng` example go. `foveonic render INPUT OUTPUT.dng --wb NAME --mode NAME` does what the example did.
- The recipe stays the caller's: the app passes the frozen sidecar or default recipe, the command line passes camera defaults plus flags.

### Export on the scheduler

The export is a scheduler job with purpose Export. The host's `start` opens the original into a working photo and returns a `Render`. Its `finish` hands the final image to `export::write`'s encode-and-publish half. The DNG base becomes a recipe the scheduler can render: `Render` gains a choice between named photographic outputs and the DNG base, and `Engine::begin_render_execution` builds `Recipe::DngBase` instead of calling `render_dng_base` outside any execution. The white-balance statistics a DNG appearance needs stay a direct call in `finish`. They are small and only Quattro and Classic compute them.

- The CLI runs a `Scheduler` with a minimal host and the application's default memory target, as [the scheduler decisions](./archived/render-scheduler.md#decisions) require. One job per photo and output, Export purpose, at width one.
- The GUI batch worker submits its export jobs to the render thread's scheduler instead of rendering on its own Export-tier executor. Copying originals, sidecars and import history stay on the batch thread, which waits for each photo's export jobs.
- A working photo created only for an export is released when its jobs finish, as [render scheduling](../docs/specs/render-scheduling.md) already requires.

### Command line from control descriptions

A core table describes each control the command line offers: its flag, its JSON pointer into `Settings`, its kind, and a one-sentence help line. Kinds:

| Kind | Example | Flag forms |
|---|---|---|
| Number with a range | `--contrast` on `/tone/contrast`, -2..2 | `--contrast 0.5` |
| Whole number with a range | `--chroma-noise` on `/reconstruction/chroma`, 0..4 | `--chroma-noise 3` |
| Switch on a boolean field | `--despeckle` | `--despeckle`, `--no-despeckle` |
| Choice | `--tone-method` | `--tone-method universal`, values listed from the table |
| Number or automatic | `--highlight-threshold` on an `Option<f32>` | `--highlight-threshold auto` |
| Camera choice | `--wb`, `--mode` | a preset name or `as-shot`, checked against the photo's camera when it opens |
| Number list | `--mono-mix`, `--haze-color` | `--mono-mix 1,1,2` |
| Combined | `--highlight-mode`, `--color-sensitivity`, `--adaptive-*-limit` | a value form and a function that writes several fields |

- The parser writes each value into the serialized recipe at its pointer and reads the recipe back. Render parameters are not part of the saved recipe and are kept across the write.
- Section switches (`tone_enabled`, `saturation_enabled`, `/reconstruction/noise_enabled` and the rest) become ordinary switches, which fixes the missing way to turn noise reduction off.
- A test sets every numeric control to its range ends and just beyond them and checks that `Settings::validate_values` accepts and refuses the same values the table does. Drift between the table and the engine's checks fails a test instead of reaching a user.
- Help is generated: usage and output options by hand, then each control's flag, value form and help sentence in the table's order. The help sentence later comes from the per-control help files of the [help system](./help-system.md) once those exist.
- Output options (`--format`, encoding, conflict policy) stay hand-written in `main.rs`. There are seven of them, they edit `Output` rather than the recipe, and the app has no panel pointers for them to check against.
- Flags that write combinations of fields keep their names and value forms as Combined entries. The profiling cases in `scripts/profiling/test_inputs.json` and the help examples pass `--highlight-mode color-field-local`, `--color-sensitivity`, `--reconstruction` and the rest, and a build comparison runs main's cases against both builds, so a renamed flag would break every comparison across the change. Combined entries are the hand-kept part of the table.
- An entry may name fields it also sets (`--mono-mix` selects monochrome, `--exposure` turns automatic exposure off), and writing under `/reconstruction` first fills the family's noise defaults, as the hand-written parser does today.
- Help lists flags, value forms and ranges, not defaults: every photograph starts from its camera's defaults, which the help says once.

What stays hand-kept, checked by the release step in [releases](../docs/releases.md#review-locally):


- Which controls the command line offers. The table lists them by hand. A test fails when a GUI panel names a pointer the table lacks, but a new non-slider control (a list editor, a curve) needs a person to decide its flag.
- Ranges that differ per family. The table records the widest range the engine accepts, as `validate_values` does. Exposure and the camera's sharpening amount have no fixed range: the table leaves them open and the engine's final check refuses an exposure whose gain overflows.
- The help sentences until the help files land, and the output options.
- Combined entries and the fields an entry also sets.
- The GUI panels' own inline ranges. Moving them onto the table is a later slice, not part of this track.

### Control audit

Every recipe field as of `37403397`, from the families' `owns_field`, `clear_own_controls`, `reject_own_controls` and `normalize`, `adjusts_field`, `Scope::apply`, `Settings::validate_values`, `validate_for_camera` and the app's panels. M is Merrill, Q Quattro, C Classic. A family offers a field when its panel edits it, or, where no panel does, when its `normalize` keeps an edited value. Section is the editor section that holds the field today. Fields in no section are copied only by whole-recipe paste, presets and defaults.

| Id | Offered by | Values | Section | Needs or sets | Flag |
|---|---|---|---|---|---|
| `/crop`, `/rotation` | all | whole value | none, paste only | | not offered |
| `/rendering` | all | color, monochrome | none | | `--rendering` |
| `/color_mode` | all | a mode the camera offers, or As Shot | none | | `--mode` |
| `/white_balance` | all | a preset the camera offers, or As Shot | White balance | | `--wb` |
| `/white_balance_bias/warmth`, `/tint` | all | -1..1 | White balance | | `--warmth`, `--tint` |
| `/white_balance_bias/neutral` | all | whole value | White balance | | not offered |
| `/monochrome/mix` | M, Q | whole value | Mix | flag selects monochrome | `--mono-mix` |
| `/exposure` | all | finite. Q -4..4 | Tone | flag turns automatic exposure off | `--exposure` |
| `/exposure_auto`, `/exposure_auto_compensation` | all | switch, bracket/dial/both | Tone | | yes |
| `/tone_enabled` and the other four section switches | all | switch | their section | | `--tone-section` and others |
| `/prevent_color_clipping` | all | switch | none | | yes |
| `/tone/contrast`, `/shadows`, `/highlights` | all | -2..2 | Tone | | yes |
| `/tonal_ranges/*` (four) | all | -1..1 | Tone | | yes |
| `/photographic/tone_method`, `/base_response`, `/brightness`, `/local_contrast` | all | choices, -1..1 | Tone | | yes |
| `/saturation` | all | 0 or more | Saturation | | yes |
| `/photographic/saturation_method`, `/perceptual/saturation`, `/contrast`, `/bands/{0,1,2}/saturation` | all | choice, -1..2, -1..1 | Saturation | | yes |
| `/photographic/color_editor/bands` | all | whole value | Color range | | `--color-sensitivity` writes lightness only |
| `/photographic/color_editor/master`, `/advanced` | all | whole value | Color range | | not offered |
| `/photographic/sharpening/*` (five) | all | choice and ranges | Sharpening | | yes |
| `/sharpen_amount` | all | Auto or 0 or more. Q -2..2 | Sharpening | | `--sharpen` |
| `/dehaze/amount` | all | -100..100 | Corrections | | `--dehaze` |
| `/dehaze/shadow` | all | Auto or a color | Corrections | | `--haze-color` |
| `/color_dq_gain` | M | Auto or 0 or more | Noise | | yes |
| `/repair` | M, C | M: off, camera or a manual cutoff. C: off or camera | Corrections | | `--repair`, `--repair-badness` |
| `/despeckle` | M, C | switch | M: Noise. C: Corrections | | yes |
| `/row_correction` | M | switch | Noise | | yes |
| `/merrill_speckles/*` (three), `/neutralize_shadows/*` (four) | M | choices and ranges | Noise | | not offered (research controls) |
| `/merrill_noise_method` | M | three methods | Noise | needs `/reconstruction` | yes |
| `/merrill_banding/enabled`, `/method` | M | switch, two methods | Noise | method flag turns it on | `--merrill-banding-method` |
| `/merrill_banding/rows`, `/columns` | M | whole value | Noise | | not offered (curve editor) |
| `/highlight_restoration` | M, C | switch | Corrections | | yes |
| `/highlight_threshold_ev`, `/highlight_mode`, `/color_field/*` (two) | M | Auto or -2..2, choices, 0..1 | Corrections | | `--highlight-mode` writes mode and approach |
| `/highlight_amount` | Q | Auto or 0..1 | Corrections | | yes |
| `/reconstruction` | C | on or off | Noise | | `--reconstruction` |
| `/reconstruction/noise_enabled`, `/chroma`, `/luminance` | M, Q | switch, 0..4 | Noise | needs `/reconstruction`, filled with the family's defaults | yes |
| `/reconstruction/banding` | M | 0..4 | Noise | needs `/reconstruction` | yes |
| `/reconstruction/detail` | Q | 0..1 | Noise | needs `/reconstruction` | `--smooth-crisp` |
| `/reconstruction/detail_enabled` | M, Q | switch | M: Detail. Q: Noise | needs `/reconstruction` | yes |
| `/reconstruction/texture/*` (four) | M | ranges | Detail | needs `/reconstruction` | yes |
| `/monochrome/noise` | M, Q | 0..4 | Noise | flag selects monochrome | yes |
| `/monochrome/banding` | M | 0..4 | Noise | flag selects monochrome | yes |
| `/monochrome/detail_enabled`, `/texture/*` | M (Q keeps detail_enabled) | switch, ranges | Detail | | not offered |
| `/monochrome_smoothness` | Q | Auto or 0..1 | Noise | flag selects monochrome | yes |

Findings:

- The family lists disagreed. Quattro's `owns_field` named only `/monochrome_smoothness`, while its `clear_own_controls` also cleared `/highlight_amount`. Merrill's covered `/merrill_*`, `/color_field` and two highlight fields, but not `/neutralize_shadows`, `/despeckle` or `/row_correction`, which Quattro resets and Classic refuses. So with a Quattro and a Merrill photo edited together, Highlight recovery or Neutralize shadows stayed enabled for the photo whose family then reset the edit.
- Quattro keeps `/repair`, `/despeckle` and `/highlight_restoration` only while the batch's Corrections section is off, an artifact of checking processing settings. Its panel offers none of them, so the audit counts them as not offered.
- Classic stores noise off as no controls and refuses any other noise values, so it offers `/reconstruction` as a switch and none of its leaves. Merrill and Quattro offer the leaves and not the switch.
- The section a field sits in depends on the family only for the Noise and Corrections split (`noise_holds_speckles`) and for `/reconstruction/detail_enabled`.
- Render parameters the command line wrote through the table (`--tiff-color-space`, `--size`, `--adaptive-*-limit`) are not recipe fields.

## Behavior users would notice

- `export-dng` is removed. `render INPUT OUTPUT.dng` writes a DNG through the same path as every other format.
- `batch` can write DNG, continues past a failed photo and exits with failure when any photo failed, listing each.
- Batch outputs that collide get `-1`, `-2` suffixes, as the app does, instead of stopping the batch. `--conflict overwrite` replaces existing outputs. `render` with an existing destination fails unless `--conflict overwrite` is given.
- A failed export never leaves a partial file.
- `--tiff-color-space` is an output option, as in the app. `--processing-quality` is removed. Exports always render at Quality.
- Every control has both forms where it is a switch. New flags cover the section switches, noise reduction among them (`--no-noise` on `/reconstruction/noise_enabled`). `--reconstruction` keeps its name and gains `--no-reconstruction`.
- Existing flag names and value forms stay, so profiling cases, help examples and build comparisons keep working. Removed flags are listed in the changelog with **Breaking:**.
- The success line names the saved file without its pixel size.

## Migration

- GUI: the batch worker calls `foveonic::export`. `export.rs` and its tests move to core.
- CLI: `main.rs` keeps command dispatch and batch input scanning. `options.rs` becomes the generic parser over the table, which the profiling examples keep including.
- Docs: README command-line examples, [output strategies](../docs/specs/output-strategies.md) (CLI rules and DNG through `render`), [import workflow](../docs/specs/import-workflow.md) (unchanged requirement, now met), [detail and noise](../docs/specs/detail-and-noise.md) and other specs that list flags, `docs/profiling.md` where flags were renamed, and the changelog.
- Scripts: `scripts/web_check.py` already uses `render`. Profiling cases use flags that keep their names. Where a slice renames a flag a script passes, the script changes in the same slice.
- [Releases](../docs/releases.md) gains the command-line review step.

## Tests that prove one path

Behavioral tests come first in each slice.

- [x] A CLI export with invalid encoder choices fails before writing anything, and a batch photo that cannot be read leaves no output (slice 1). Staged publication itself is covered by the `importing` tests of `write_output`.
- [x] A CLI batch with two inputs sharing a stem keeps an existing `photo.tiff` and writes `photo-1.tiff` and `photo-2.tiff`. `--conflict overwrite` replaces `photo.tiff` and still gives the second photo its own name (slice 1).
- [x] A CLI batch continues after a photo that cannot be read and exits with failure (slice 1).
- [x] `render` to `.dng` writes a DNG, refuses an existing destination and replaces it with `--conflict overwrite` (slice 1). The app and the CLI share `export::write`, and the capture export tests now go through it for every format.
- [x] Every table control round-trips through its flag into the field at its pointer, and its range ends and just beyond them agree with `validate_values` (slice 3).
- [x] Every pointer a GUI panel edits has a table entry, or is on the table's short list of controls the command line does not offer (slice 3).
- [x] Every command line the profiling cases, help examples and help assets pass parses, and one use of every flag the old parser took parses (slice 3). Before the old parser went, both parsers gave identical settings for all 126 of these command lines.
- [x] An export job yields to viewport work and completes, and its working photo is released afterwards (slice 4).

## Slices

Each slice ends with focused checks and independent review. Commit only with owner approval. Line estimates are non-test code.

- [x] **1. One core export path.** Move `export::write` and the naming rule into `foveonic::export`. The CLI's `render`, `export-dng` and `batch` call it, `convert`, `batch_jobs` and `dng::write_file` go, and `render` accepts `.dng`. Batch conflicts follow the conflict policy. Estimate: about 250 deleted, 120 added.
- [x] **2. Smaller command-line copies.** One X3F extension check in core used by the CLI scan, the GUI browser, noise calibration and the examples. The engine reads `FOVEONIC_CALIBRATION_RESOURCES`. `--format` uses `Format`'s own name table. Remove `--processing-quality` from the CLI. `profile_pipeline` parses it itself, since the render matrix still passes it. Estimate: about 60 deleted, 25 added.
- [x] **3. Flags from control descriptions.** The control table, the generic parser and generated help replace the hand-written parser and `USAGE`. Estimate: about 500 deleted, 450 added. This is the slice whose saving is smallest. It buys flags that cannot silently disagree with the engine's checks.
- [x] **4. Export on the scheduler.** The DNG base as a schedulable recipe, the CLI's minimal host, then the GUI batch worker submitting export jobs. Estimate: about 200 deleted, 250 added. The CLI half can land before the GUI half.

## Decisions taken for the owner to check

The owner asked for judgment calls to be recorded here rather than held for answers (2026-12-11).

- **One command, not two.** `export-dng` goes and `render` takes the format from the extension, because the core path already chooses by format and a second command was the duplicate.
- **Default conflict policy on the command line is Rename.** The CLI never overwrote before, and Rename keeps that while giving the app's `-1` suffixes. Overwrite is one flag away. The app keeps Overwrite as its default, as the import workflow specifies.
- **The command line keeps camera defaults as its starting recipe.** It does not read sidecars, the app's default recipe, presets or the app's User noise calibration profile, so it never depends on the app being installed, as the scheduler decisions already say for memory. Its exports render with the Provided profile, which supplies no camera-specific defect locations. The app's export carries the calibration its batch froze. Superseded on 2026-12-12: `--recipe` chooses camera defaults, the app's defaults, a preset or the sidecar, and camera defaults stay the default.
- **Batch continues past failures**, as the app does, and exits with failure.
- **Case-insensitive reservation in the one naming rule**, carried over from the CLI, because two sources that differ only by case would otherwise overwrite each other on macOS volumes under Overwrite.
- **Low-risk slices first, the scheduler last.** Slices 1–3 change no rendering. Slice 4 changes scheduling for every export and needs a build comparison on a timing host.
- **No step-organised recipe needed.** Pointers into today's `Settings` are enough for the table. When [RAF item 2](./general-raw-editor.md#work) reorganises the recipe, the pointers change in the table and nowhere else.
- **The `export_dng` example goes** rather than moving to the core path, since `foveonic render INPUT OUTPUT.dng --wb NAME --mode NAME` does the same.
- **Existing flag names stay.** The profiling cases, help examples and main's build comparison pass them, so renaming would break comparisons across the change for little gain. This replaces the first design's renames.
- **The engine reads `FOVEONIC_CALIBRATION_RESOURCES`** when it starts, so the app and the command line cannot disagree. `Engine::with_calibration_resources` stays for tests, which should not set a process-wide variable.
- **Output options stay hand-written.** They edit the output rather than the recipe, there are seven, and nothing in the app names them by pointer, so a table would add a second mechanism for no check.
- **`--detail-restoration`, not `--detail`.** `--detail` once set a different Merrill control and was removed. Reusing it would give an old command line a silently different meaning, while an unknown flag fails loudly.
- **The stale `--detail 0.97` leaves the highlight-correction help asset.** The command line refused it, so the recorded arguments could not reproduce the images. The images predate that flag's removal and are unchanged.
- **New flags are switches and sliders the app already shows**: the five section switches, `--noise`, `--detail-restoration`, `--no-reconstruction`, `--no-auto-exposure`, `--brightness`, `--warmth` and `--tint`. Merrill research controls (speckle method and shadow neutralization) and the banding curves stay app-only: they are table controls without flags.
- **`--no-reconstruction` is Classic's off.** Only Classic stores off as no noise controls. Merrill restores missing controls to its defaults and Quattro reads them from the file, so on those cameras the flag is refused with a pointer to `--no-noise` and `--no-detail-restoration`, which is how their recipes store off. Superseded on 2026-12-12 by control entries: the flag is skipped on those cameras, silently unless `--verbose` is given, as for any control a family does not offer.
- **GUI slider ranges stay inline in this track.** Moving them onto the table touches every panel and per-family range. The release review and the pointer coverage test keep them in line meanwhile.

- **The app's batch opens each original before submitting its exports; the command line opens in the job's start.** The app's render thread serves only the photo view's plan, and an import must render from the copy it has just written, so the batch opens the original (after copying, for an import) and then submits. At most two photos are open at once, which bounds the batch's memory. The alternative is a source-ready handle on the export request so the batch submits every job at plan time and the render thread opens originals by path; that is a second way to load a source on the render thread. Left for the owner.
- **Import history is recorded once all of a photo's files are complete**, in the batch thread, and saved after each photo, as before. A photo whose copy or export failed is not recorded and stays picked for retry.
- **A batch reads every photo's metadata while planning**, before any photo renders, so names are reserved up front and a photo that cannot be planned fails before others write. On a card this adds one header read per photo to the time before the first export starts. Not timed yet; see the final checks.

Control entries (2026-12-12), taken overnight while the owner was away:

- **Settings move to `settings.v2.json`**, with a migration step from `settings.v1.json`. Presets and defaults held whole recipes keyed by family and scope, and now hold entries, so a 0.11.1 file would read with a different meaning. Alternative: keep the name and convert on load, which the migrations spec forbids.
- **The `settings-v1.json` fixture is derived, not saved by 0.11.1.** It is `unversioned-settings.json` with the two keys 0.11.1 changed (`memory_cache_bytes` null for Automatic, the disk cache's prefetch keys dropped). The spec asks for a file saved by the release's own code. Replace it with one saved by the 0.11.1 app before release. Superseded on 2026-12-13: the owner's own `settings.v1.json`, `last_folder` replaced, last written by a build of main in v1 format and not by 0.11.1. It holds no presets, only a Merrill Tone default, so the preset tests read the library 0.11.1 brought over from `unversioned-settings.json` unchanged.
- **Converted presets merge by name where they share a scope and agree**, and otherwise each becomes `Name (Family Scope)`, such as `Soft (Quattro Tone)`. Merging them all would let one family's values overwrite another's for the controls they share, and merging across scopes would give one family's whole-editor values to photos of another (fixed in review, 2026-12-12). Alternative: always suffix, which multiplies menu entries for presets saved once per family.
- **Converted defaults**: a family's whole-editor defaults, then its section defaults over them, become its one set of entries, as 0.11.1 applied them.
- **A preset is listed in a section's menu when all its entries belong to that section for the photo's family**, and in the top menu otherwise. The Finder preview lists top-menu presets. The section is derived from the entries rather than stored. Alternative: store the section with the preset, which is a second copy of what the entries say.
- **Applying a preset reaches every editing target**, each taking the entries its family holds in the preset's section. Before, a section preset applied to targets of the preset's family only.
- **Out-of-range values are skipped, not clamped**, and the photo keeps its own value with a status message. A Quattro exposure recorded beyond ±4 EV still opens at its limit, since that is the camera's own value, not a pasted one.
- **Controls a family does not offer are skipped silently.** The panel never shows them, so naming them would only confuse. Choices the camera lacks and out-of-range values are reported.
- **Opening a photo no longer saves a fitted recipe.** Loading applies the saved recipe's family entries over the camera's defaults and logs what it skipped. The file changes at the next edit.
- **A Merrill or Quattro recipe saved without noise controls opens with the camera's.** They store off as controls with noise disabled, and `null` (0.3.0 to 0.4.0's off) already became the family's defaults once the app read the summary, then was saved. Now the writer gives the same settings on load and does not save them. The sidecar test that read `null` straight from the writer checks the family's own off form instead.
- **A photo whose summary cannot be read keeps its settings on paste**, since there is no family to take entries for. Its render reports why it cannot be read.
- **Validation is stricter for fields a family does not offer**: they must keep the camera's defaults. A Merrill recipe holding a non-default Quattro `/reconstruction/detail` is now refused by `validate_for_camera`. Apply never produces one, so only a hand-edited recipe reaches this.
- **The clipboard holds `{"foveonic_settings": 1, "entries": {...}}`**, the copied photo's family entries. 0.11.1's clipboard recipes do not paste. Alternative: accept a whole recipe as well, which is a second paste path.
- **The command line skips a `--wb` or `--mode` the camera does not offer, or a value outside the photo's range,** rather than refusing the batch, and says so on stderr. Options the camera architecture lacks, such as `--no-reconstruction` on Merrill, are skipped silently unless `--verbose` is given. A value outside every family's range still fails while parsing. `--auto-exposure` gained `--no-auto-exposure` from the table's switch form.
- **Saving under an existing preset name adds to it**, and the button says "Add to". A section saved under a name another section's preset holds turns it into a whole-editor preset in the top menu. Alternative: refuse a name already used by a preset of another section.
- **The changelog gained an `## Unreleased` section.** No section exists past 0.11.1, and the release workflow reads one named by version, so it is renamed at release. The export-path slices' own user-visible changes are not in it yet.

Conversion recipes (2026-12-12), taken overnight while the owner was away:

- **`convert` replaces `batch`, and `render` stays.** `convert INPUT_OR_DIR... [--output DIR]` writes beside each original by default. `render INPUT OUTPUT` keeps an exact destination, which the help-example and browser-check scripts need for names other than the photo's stem. Both are thin callers of `export::plan_conversion`, `render` with `Destination::File`, so both take `--recipe`. Alternative: drop `render` and give `convert` an exact-file form, which would need the scripts to rename outputs or a file-or-folder guess on `--output`.
- **`preset:NAME` applies the preset over the camera's defaults**, as a Finder preview with that preset renders, and both now resolve through `Library::entries`. Alternative: over the family defaults, as applying a preset in the app to a photo that opened without edits does. Superseded on 2026-12-13: the owner chose the app's base, the family defaults, and the Finder preview follows since both resolve through `Library::entries`.
- **`sidecar` without a sidecar uses the app's family defaults**, as the app opens such a photo. A sidecar that cannot be read, or is malformed or from a newer version, fails that photo. The app opens it with defaults and warns, but a conversion would then pass the defaults off as the photo's edits. Alternative: convert with defaults and print a warning. Sidecars are read even when the app's sidecar preference is off, since the person asked for them.
- **Flags replace the recipe's entries for the same control, and the photo takes the combined map in one `apply`.** This keeps `--rendering` choosing the camera defaults of that rendering, as before. A combination the engine refuses then leaves the whole photo on its camera's defaults, reported per entry. Alternative: a second `apply` of the flags over the opened recipe, which changes what `--rendering color` gives a monochrome-mode camera.
- **Core owns where the app keeps its files**: `shared_settings::storage_directory`, the folder `eframe` chose, which the app now uses too. A GUI test checks the two agree. On Windows it reads `APPDATA` where `eframe` asks the known-folder API; they name the same folder unless the environment was changed. Smoke runs keep their own folder through the app's override, which the command line does not read.
- **The command line reads `settings.v2.json` only, and a damaged file counts as missing**, as for Quick Look. A person whose settings are still in an earlier version's file has no presets on the command line until the app brings them over.
- **The adaptive tone limits and noise calibration stay the command line's own**: its flags and the Provided profile, not the app's preferences, whatever `--recipe` says.

Final review round (2026-12-12), taken overnight while the owner was away:

- **Quattro offers its noise and detail switches without showing them.** The panel coverage test now checks each family in both directions and found that Quattro's table entries `/reconstruction/noise_enabled`, `/reconstruction/detail_enabled` and `/monochrome/detail_enabled` have no Quattro panel. They stay offered, so presets and pastes between Quattro photos carry them, and the test lists them as not shown. Alternative: stop offering them on Quattro, which changes what a Quattro preset holds and what validation accepts. Superseded on 2026-12-13: Quattro's graph reads the first two, so its panel shows them; it does not read `/monochrome/detail_enabled`, which is now Merrill only.
- **A converted preset merges only into the first preset of its name.** Merrill "Look" over the whole editor, then Quattro and Classic "Look" over Tone, become "Look", "Look (Quattro Tone)" and "Look (Classic Tone)", though the two Tone presets agree. Merging the second into the first suffixed one would give it a name that names one family. Alternative: merge into any preset of the name and scope, under a name without the family.
- **`profile_pipeline` takes `--profile` with `--settings-snapshot`.** `--profile` moved from the shared editing parser to the example's own options, so a snapshot run can now be profiled, where before it was refused as a render option.
- **`write_for_test` names its export's photo by the destination.** Several test sources are built in memory and have no file, and the name only groups jobs on the test's own exporter.

## Progress and findings

- 2026-12-11: inventory and design written.
- 2026-12-11: slice 1 landed. `foveonic::export` holds the writer and `output_path`. The CLI calls it for every format, and the capture export tests go through it too. Review findings fixed: encoder choices are checked once before any photo opens, reserved names became `importing::Reserved` with case-folded keys instead of a linear scan, and the command-line test checks its photograph's hash.
- 2026-12-11: slice 2 landed. Review findings fixed: `profile_pipeline` reads the quality through serde as `profile_checkpoints` does, the `--format` error lists the choices, and the test-only extension checks use `source::is_x3f` too.
- 2026-12-11: build comparison of slices 1–2 (`035974a8`) against main (`bf946c4d`) on the MacBook M1 Pro, default workflows: within noise. Warm edit 16.5 → 16.7 ms, cached switch 33.1 → 33.2 ms, opening 166 → 158 ms. Export itself is not among the latency workflows.
- 2026-12-11: slice 3 landed. Review findings fixed: `--no-reconstruction` did nothing on Merrill and Quattro, the GUI coverage test accepted any pointer under a control's, and a non-finite Combined value could turn into a missing one in the recipe write. Fields a control also sets now apply to Combined entries too. `foveonic::render::controls` holds the table, the CLI and the profiling examples parse through it, and `--help` lists it. The profiling, scripts and asset Python suites pass with the system Python. Two help-example tests skip without Pillow, and both mock the renderer.
- 2026-12-11: slice 4 stopped at the slice 3 boundary for an owner decision: whether a DNG may use the working photo's shared cache, which a scheduled render always uses. Running the DNG uncached would have needed a second execution mode.
- 2026-12-11: **owner decision.** A DNG export may use the working photo's shared cache. Slice 4 became the priority because of issue 7: on a 4 GB card, exporting after about ten seconds of editing failed with "not enough GPU memory". The app's export rendered on its own thread with no admission, no freeing and no out-of-memory retry beside the photo view's working photo.
- 2026-12-11: slice 4 landed on the memory chain's main. Review findings fixed: a cancelled export no longer keeps the render thread from waiting, export start lost its unreachable deferral, a retry after a missing original goes through the pending request alone, the command line reports a failed working-photo release as the export's result, and the test-only DNG writer resolves its recipe in production's order.
  - `Render` carries `Outputs`, either named outputs or the DNG base. `foveonic::export::Export` plans an export (checks, recipe, output), names the render it needs, encodes the result on the engine that rendered it and publishes the file.
  - The command line runs exports through `export::Exporter`, a scheduler with a minimal host.
  - The app's batch submits each export to the render thread, which runs it as an Export job beside the photo view's work. The batch thread no longer has an executor. It plans, waits and publishes, and cancels a waiting export when the batch stops. A clear does not cancel an export, but it drops every job, so closing the folder restarts a running export from its request. A working photo loaded only for an export is released once no job or plan uses it, and an export of the open photo shares its working photo.
  - Exports use whatever room-making the scheduler has: admission, freeing and its out-of-memory retry. The make-room merge on `work/make-room` applies to them unchanged.
  - Behavioural test: `an_export_after_editing_makes_room_on_a_full_device` edits a photo, caps the device to what the edit keeps plus half an export, then exports a full-size JPEG. Before this slice it failed with the issue's error. The [later investigation](./archived/one-memory-ledger.md#can-a-photo-that-exports-fresh-still-export-after-editing) covers a Speed preview followed by a Quality export with Color Editor adjustments.
  - Known gaps:
    - The Classic DNG white-balance estimate and the GPU encode step run when the job finishes, outside admission. Both are small beside the render.
    - The export sets its batch's noise calibration on the render engine and may reuse the view's working photo. As with the view's own renders, nothing invalidates a working photo when the calibration changes.
    - Each format of one photo is its own job, and an export-only working photo is released between them. The app exports one format per photo, so only tests export several.
  - Checks, rebased onto `work/make-room` (`ba597960`): unit tests, native and browser Clippy, formatting, documentation index, the capture export and command-line tests, and the GUI export, batch, import review and trim tests. Two worker tests, `native_photo_return_reuses_source_and_replacement_invalidates_both_grids` and `browsing_and_selection_changes_decode_only_displayed_photos`, fail on this Mac on main too.
  - media-box (RTX 3050 6 GB, Linux): the issue test and the batch export tests pass in release.
  - Build comparison against `ba597960` on the MacBook M1 Pro, default workflows: within noise. Warm edit 16.6 → 16.7 ms, cached switch 33.3 → 33.3 ms.
  - Command-line export of one Merrill photo on the MacBook, warm runs: JPEG 1.03 s on main and 1.2 s at slice 3, now 0.85 s. DNG 1.0 s at slice 3, now 0.68 s. The cause of the gain was not profiled.
- 2026-12-11: tock pass over the four slices, rebased onto `work/make-room` (`e0e7db58`). Production lines: 102,218 at the base, 102,818 after slice 4, 102,799 now. Each change kept behavior unless noted:
  - Encoder choices are checked by one rule that accepts DNG, so the plan and the command line stop special-casing it.
  - The command line names each output flag once.
  - The native render with progress, used only by the old app export, went.
  - `Export` holds its original and the path its working photo is named by, so neither the app's export request nor the command line's job keeps another copy.
  - The render thread notices new and cancelled exports by one flag instead of comparing every export with its last sync. New test: `a_cancelled_export_is_answered_while_held_back`.
  - A batch builds its export files from its output choices in one place.
  - A scheduled render's profile comes back with its outputs, which closes the `--profile` gap: the command line's report shows render, encoding and publication stages again (`profiling_an_export_reports_its_render_and_encode_stages`). The app's export timing never carried a profile, so it lost nothing.
  - The DNG base's description moved from the test-only direct render to `Outputs::DngBase`. The scheduling spec and the app's source guide no longer say exports render on a thread of their own.
  - Kept: the command line's host beside the app's (about 60 lines of trivial methods, and merging would tie core to app state), `Outputs` beside the internal `Recipe`, the export and trim handles as two types for two clients, and the test-only direct DNG writer.
  - Gaps kept: closing the folder restarts a running export (keeping it would need a scheduler call that drops all jobs but one and an exception in clearing photos), and the Classic DNG white-balance estimate and the encode run after admission (bringing the estimate in means making it part of the DNG base recipe).
  - For the owner: `--tiff-color-space` is still an editing-table entry that writes a render parameter the command line copies into the output. Moving it to the output options would put it under Output options in help and remove the round trip, but the profiling examples and the 126-line parse test parse through `options.rs` alone and would need the output flags split out first.
  - Checks: unit tests, native and browser Clippy, formatting, documentation index, the profiling example, the capture export and command-line tests, the GUI batch, import review, trim and export tests including issue 7's, and the three Python suites. The two worker tests reported failing on this Mac (`native_photo_return_reuses_source_and_replacement_invalidates_both_grids`, `browsing_and_selection_changes_decode_only_displayed_photos`) fail on main as well in debug builds and pass in release on both, so they are a pre-existing debug-only timing limit.
  - Build comparison of `cf71169b` against `ba597960` on the MacBook M1 Pro, default workflows: within noise. Warm edit 16.7 → 16.7 ms, cached switch 33.2 → 33.2 ms.
  - Command-line export of the Merrill example on the MacBook, median of six warm runs: JPEG 1.19 s at `ba597960`, 0.88 s at slice 4, 0.85 s now. DNG 1.04 s at `ba597960` (through `export-dng`), 0.70 s at slice 4, 0.68 s now.
- 2026-12-12: rebased onto main at `fdb323a6` (camera-choice fit, shader helpers, read-ahead removal, the primitives principle), then a whole-branch pass held to [build features from a few general primitives](../docs/architecture/principles.md#build-features-from-a-few-general-primitives).
  - The command line's up-front refusal of an unoffered camera choice and `Export::plan`'s check were the same `validate_for_camera` call. Planning keeps it, for both hosts.
  - Noise calibration: the app's export sets its batch's frozen User or Provided selection. The command line has no calibration choice and renders with the Provided profile, which supplies no camera-specific defect locations, as it reads no other app state.
  - The command line's batch is export jobs submitted together: every photo is planned from its metadata first, with its name reserved, and each export is published as it finishes. `Export` no longer holds its original. The command line opens it when its job starts, and the app's export request carries the one its batch loaded. `render` is a batch of one. With `--profile`, each export's report carries its source load timings in its profile and drops `completed_ms`, the GPU activity and the settings, and the separate `source_load` line goes. No script reads them.
  - Each host's handling of a render's outcome moved into `Export::finish`. The command line's export jobs are exclusive, as the app's are. The output choices are one `OutputOptions`.
  - The import smoke's processing steps now wait for their batch. An export yields to the photo view, so a Browse batch could still run when the smoke asked for the import, which was then refused.
  - Not done, for the owner: the app's batch still submits one export at a time. Submitting a whole batch needs the render thread to open originals by path, which conflicts with importing from the copy just written, and changes when import history is committed. Also open: one core apply for pointer edits shared with the app's multi-edit, moving the test-only DNG writer's tests onto `Exporter`, and parsing command-line flags once per batch.
- 2026-12-12: control entries landed (`adb0fcc8`), from the [control audit](#control-audit). Decisions are under [decisions](#decisions-taken-for-the-owner-to-check).
  - The table in `render::controls` lists every recipe field's control: its id, the families that offer it and the values each takes, a label and its flags. `controls::apply` gives a photo the entries its family offers and returns the rest with their reasons. Paste, presets, family defaults, resets, sidecar loading and the command line go through it. `validate_for_camera` checks ranges and offering from the table.
  - Gone: `owns_field`, `clear_own_controls`, `reject_own_controls`, `adjusts_field`, `fit_to_photo`, `clear_other_families`, `color_dq_adjustable`, `noise_adjustable`, `Family::validate`, the core `Scope`/`Section`/`DefaultRecipe`, and the hand-written command-line value parser.
  - The paste bug: pasting a Quattro recipe onto a Merrill photo reset its Merrill controls, because the Quattro side cleared them before the Merrill side fitted. Test: `pasting_another_familys_recipe_keeps_the_photos_own_family_controls`.
  - The editor owns its sections (`editor/sections.rs`): which section holds a control for a family, and which menu lists a preset. Presets are a name and entries, and defaults are entries per family. Settings move to `settings.v2.json`, and the `settings_v1_json` step converts 0.11.1's library with its own frozen copy of the controls and sections.
  - The command line parses flags once per batch. `--tiff-color-space`, `--size` and the adaptive limits are output options in `main.rs`, and `--verbose` lists what each photo skipped.
  - Found while testing: recipe values are single precision, so JSON read from settings gave 0.30000001192092896 where a saved file says 0.3, and a family's 0.3 lower bound refused its own 0.3. Recipes now go to JSON through their text, and ranges are checked in single precision. Quattro clamps recorded exposure to the family limits when reading the capture defaults.
  - Independent review findings fixed:
    - The app's batch exported a sidecar the editor never opened as saved, so it could refuse what the editor showed. Opening and batch planning now both build settings through `render::taken_recipe` (`a_photo_takes_what_its_camera_offers_of_a_saved_recipe_and_keeps_its_own`).
    - One rule, `Why::reported`, says which skipped entries a person is told about. The command line now always reports a choice the camera lacks or a value out of range, and `--verbose` adds controls the family lacks. The profiling examples refuse a case whose photo did not take a reported option, and the parse test checks profiling cases as the examples parse them. The examples' check for an output size went, since their options can no longer set one.
    - A combination the engine refuses reports only the entries the photo would have taken. A whole value such as a curve is not written out in the status line.
    - The table takes Quattro's exposure and sharpening ranges from the family's constants.
    - New originals test: a paste onto photos whose settings have not loaded gives each what its family offers (`a_paste_onto_unloaded_photos_gives_each_what_its_family_offers`).
    - Smaller fixes: the save dialog says "Add to" for an existing name, since saving merges. `set_default` lost a redundant clear, and the test-only recipe snapshot became test code. The migration table lost a duplicate row. The speckle and shadow controls go through one section rule. The specs now say what the code does.
  - Review findings left, for the owner:
    - **Speed is not measured.** `validate_for_camera`, which the status bar runs every frame, now goes through JSON twice and walks about 90 pointers. `apply` reads the whole recipe back once per whole-value entry, on every paste and every photo open. This needs `coordinate.py compare` against main for opening, switching and editing, which this run was not allowed to do. If it shows, cache the status bar's check by recipe.
    - Quattro's `validate_photographic`/`normalize_photographic` and Classic's `normalize` remain on the render path as hand-written lists beside the table. They refuse what the table refuses, plus Quattro's quirk of keeping corrections only while that section is off. Removing them changes what rendering accepts, so it is a separate step.
    - `apply` fills missing noise controls by matching `/reconstruction`. The table could mark optional parts instead, but this is its only one.
    - `Change::Apply.within` filters a preset's entries by each target's family. It matters only for presets merged across families, where a section can hold different controls per family, as `/despeckle` does. It is kept so a Tone preset never reaches another section on any photo.
    - `RecipeDefaults` stays a public map wrapper that callers reach into.
  - Checks on this Mac at `a50f86ab`: formatting, native and browser Clippy, `cargo test --workspace` (1,631 passed), the documentation index, and in release with originals the command-line tests, the camera-option, monochrome capture and override tests, the Quick Look previews, and the app's sidecar, batch (including byte-identical frozen exports), multi-edit, action and editor tests.
  - Not run: the native GUI acceptance suites, the full ignored-test plan, the Python suites and a build comparison, since this run could not use `coordinate.py` or other hosts.
  - Production lines (non-test Rust in `crates/*/src`): 124,253 before, 124,856 after, +603. About 330 are the migration step and about 200 the editor's sections, which moved out of core and gained preset listing. Core's table grew by about 350 with the families and values, and the family lists, edits and the old parser lost about 1,250.
- 2026-12-12: conversion recipes landed. Decisions are under [decisions](#decisions-taken-for-the-owner-to-check), "Conversion recipes".
  - `foveonic convert INPUT_OR_DIR... [--recipe camera|defaults|preset:NAME|sidecar] [--output DIR]` replaces `batch`. `render INPUT OUTPUT` stays and takes `--recipe` too.
  - Core: `export::plan_conversion(inputs, &Conversion, &Library) -> Result<Vec<Result<(Export, Vec<Skipped>)>>>` resolves each photo's recipe, names and reserves its output and plans its export. It fails as a whole only when no photo could be served: a bad encoding, a missing preset, or one output file for several photos. `Conversion` holds the `RecipeSource`, the entries over it, render parameters, a `Destination` (beside the originals, a folder or one file) and the output format and options. The command line loads the app's library, calls it, and submits the plans to `Exporter`. A Finder or Explorer action would make the same call.
  - `shared_settings::storage_directory` owns where the app keeps its files. The app uses it in place of `eframe::storage_dir`, and a GUI test checks they agree. `Library::entries(source, family, saved)` gives a recipe source's entries. The Finder preview's recipe resolves through it, so `preset:NAME` renders as the preview of that preset does. `Defaults::opening` returns the entries a photo opens with, which the app's sidecar restore and `sidecar` share.
  - Tests: recipe entries for each source, a missing preset and a photo without a sidecar (`each_recipe_source_gives_its_own_entries`), flags replacing a recipe's entry, naming beside the originals, in a folder or to a file, failing before any photo, a missing or malformed sidecar, and the `--recipe` and `--output` parsing. The command-line test now converts with `--output`, and a new one converts a temporary copy beside itself with `sidecar`, `camera`, `preset:` and `defaults`, from a settings file in a home folder of its own, and checks that a missing preset fails before any photo.
  - Independent review findings fixed: the storage folder uses the system's home folder as `eframe` does, and its known differences are commented. The command-line tests no longer read the person's settings and now check presets and defaults end to end. A test shows flags replacing a recipe's entries. `--help` says an unreadable sidecar fails the photo. The `--output` folder is created only once planning succeeds. Kept: `Library::entries` takes the saved recipe only `Sidecar` reads, so the preview and the conversion share one match.
  - Checks on this Mac: formatting, native and browser Clippy, `cargo test --workspace`, the documentation index, the command-line tests in release with originals, and the Quick Look tests with originals. Python suites were not run, since no script changed: `scripts/` and the examples never called `batch`, and `render` keeps its form.
  - Production lines (non-test Rust in `crates/*/src`): about +200. Core's conversion planning adds about 135 in `export.rs`, recipe sources and the storage folder about 65 in `shared_settings.rs`, and the command line's growth in help is offset by the planning it handed to core.
- 2026-12-12: memory regression found and fixed. A build comparison on the MacBook (`latency-cached-switch-8`, `--memory`) showed peak memory +69 MiB (p 0.0001) after the control-table change, and within noise before it. Cause: the sidecar writer read every saved photo's metadata summary again, including its CAMF decode, to open its recipe. It now only reads the recipe file, and the editor opens it with the summary it already waits for (`Session::take_resolved`), as before the change. Test: `read_recipes_open_for_the_summary_the_caller_gives`. With the fix, peak memory against main 1579.0 → 1581.6 MiB (+2.6, p 0.19), latency within noise. The opened settings were byte-identical before and after the control-table change for the workflow's photos, so no cache key changed.
- 2026-12-12: step 0 finding. `foveonic-gpu-originals` fails on media-box (RTX 3050, 4.7 GB budget) with out-of-GPU-memory errors from about the 60th test on, and main's equivalent group `core_public_original-standard` fails the same way at `3f385a4f`'s parent `35ef91f5` (51 failures, same first test). So it predates the marker merge. The MacBook passes every group.

- 2026-12-12: final review round over the track, from an independent whole-scope review. Decisions are under [decisions](#decisions-taken-for-the-owner-to-check), "Final review round".
  - Fixed, each with a test that failed first:
    - Presets, defaults and sections now name controls by exact id. `controls::offers_control` answers for one control, and `Scope::holds` uses it. Before, "Add to" with a Merrill or Quattro preset deleted Classic's `/reconstruction` from a merged preset, and Classic's noise preset was listed in Merrill's Noise menu (`adding_to_a_preset_keeps_another_familys_controls`, `a_scope_holds_only_the_controls_the_family_offers`). The group query `controls::offers` remains for multi-edit pointers only.
    - The v1 settings step merges presets of one name only within one scope, compared by section, and skips family names it does not know, which panicked on an empty one.
    - A reset to defaults that choose a rendering starts from that rendering's camera values. It goes through `camera_settings_with` instead of a copy of it (`a_reset_to_defaults_starts_from_the_rendering_they_choose`).
    - A batch checks for stop while planning, so quitting during a large card's planning no longer waits for every header (`a_stopped_batch_plans_no_further_photos`). New GPU originals test: `quitting_mid_batch_cancels_its_exports_and_ends`.
  - Simplifications: the sidecar writer's "fit" names became "apply" and "unloaded". `--profile` moved to `main.rs` and `profile_pipeline`, so `options.rs` parses only table controls. The optional noise part is named once in the control table.
  - Skipped, with why:
    - One core "open a photo" function. The conversion needs the entries before taking them, so flags can replace a recipe's own. The batch scan avoids reading every summary, which is what the memory fix removed. Opening is already `Defaults::opening` plus `camera_settings_with` everywhere.
    - A table marker for optional parts. Noise is the only optional part, and a marker would need a fill function per part.
    - `write_for_test` keeps the destination as its photo's name (see decisions).
  - The panel coverage test now checks each family's panels against the table in both directions. It found Quattro's three unshown switches (see decisions). The superseded `--no-reconstruction` decision is marked.
  - Tests that had broken earlier in the track and now follow the editor's opening: the sidecar tests' loader now gives the summary that `take_resolved` needs since the memory fix, the Browse batch test expects recipes as the editor opens them, and the DNG test's older recipe is opened before export.
  - Checks on this Mac: formatting, native and browser Clippy, `cargo test --workspace`, the documentation index, the profiling examples build, the profiling Python suite, and in release with originals the GUI batch, sidecar, multi-edit, action, editor, import review and export-worker tests, the command-line tests, the core export, controls and DNG tests and the Quick Look tests.
  - Failing, and failing before this round: `an_export_after_editing_makes_room_on_a_full_device` (out of GPU memory, also at `8c7dda41`), and `classic_small_preview_originals_keep_controls_and_match_fresh_sessions` (a grid shape assertion, also at `35ef91f5` before the track).
  - Not run: the native GUI acceptance suites, the full ignored-test plan and a build comparison (no `coordinate.py`).
  - Production lines across the whole track: non-test Rust in `crates/*/src` (the `.rs` files, excluding `*_test.rs`, `tests.rs`, `tests/` folders and an inline `#[cfg(test)] mod tests` at a file's end), counted from `git show` of each file: 146,401 at `35ef91f5`, 147,343 at the start of this round (`8c7dda41`), 147,362 now. That is +961 for the track, about 400 of them the migration step, and +19 for this round.
  - The Mac's free space was 39.7 GB at the end, below the 40 GB floor. No incremental folder older than six hours was left to delete.

- 2026-12-12: scenario checks and tightening, recorded in the [review guide](#review-guide-2026-12-12). The three scenario failures were checks written for whole-recipe paste and for a batch that opened its first photo at once; each now checks the agreed behaviour, and the trace analysis places a batch photo's elapsed interval by its own recorded end. Tightening removed 32 production lines. An independent review found the first paste-check fix looped over the photo's entries, which would let an unapplied copied entry pass; fixed.
- 2026-12-13: merged main (`c91cd3d5`) and applied the owner's decisions: the owner's `settings.v1.json` is the v1 fixture; `preset:NAME` and Finder presets apply over the family defaults (`Library::entries`); Quattro shows its noise and detail switches and `/monochrome/detail_enabled` is Merrill only; monochrome noise stays shared; the Quattro whitelist removal is a follow-up slice.
