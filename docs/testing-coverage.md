---
summary: "The acceptance inventory connects user paths to available behavioral, smoke and numerical evidence and records gaps."
kind: reference
---

# Acceptance coverage

## What the suite tests

Foveonic's processing is its own. Tests check behavior Foveonic promises, not agreement with another program's output. A test written to answer a research question, such as a measurement probe or a check on a one-off input, is exploration. Once it has answered, record the result in the plan or specification it informed and delete the test.

Some stage tests compare output for small synthetic inputs with JSON fixtures in [`crates/foveonic/tests/data`](../crates/foveonic/tests/data/README.md). The fixtures record Foveonic's own output, so these tests catch unintended changes. The commit that records a fixture is its approved revision, and this section is its generation procedure. Rerecord only after an intentional, reviewed behavior change. Rerecording at the approved revision reproduces the committed fixture within the test's tolerance.

With `FOVEONIC_UPDATE_FIXTURES=1`, fixture tests write their current output instead of checking it, and other tests run as usual. Set it for the ordinary library tests and for the planned commands of the `foveonic` test target's groups, such as `foveonic-gpu`, from the [ignored test inventory](#ignored-rust-test-inventory), after applying each command's environment removals:

```bash
FOVEONIC_UPDATE_FIXTURES=1 cargo test -p foveonic --lib -- --test-threads=1
```

Fixture tests sharing a file update it in turn, so keep one test thread. Run the same checks again without the variable to confirm the new fixtures, and commit them with the change that explains them.

### Captures shot in monochrome

No tracked original was shot in a camera's monochrome mode: the owner's Merrill photographs record Standard, and the Quattro examples record a color-mode code with no monochrome header mark. Checks of such captures make them while reading. The paths `FOVEONIC_TEST_MONOCHROME_CAPTURES` lists, and those `foveonic::source::read_as_monochrome_captures` adds in tests and with the `test-support` feature, are read, both the summary and the full decode, write a monochrome capture's marks into the file's properties and then describe it as any file is described: the Monochrome color-mode label for Merrill, and for Quattro also the header mark and a saved color-mode code its table does not name. Each check lists its own disposable copy of a tracked original, so other checks still read the original as recorded. Classic files carry no monochrome mark and are read as recorded.

- `render::monochrome_capture_tests` opens Merrill and Quattro monochrome captures, switches them to Color with As Shot and back, saves and reloads each state, pastes and applies family defaults between them and colour-shot photographs, and exports a DNG of each rendering.
- `rendering::worker::tests::a_monochrome_capture_renders_in_color_with_as_shot_choices` renders a Quattro monochrome capture in the editor's worker in both renderings at Speed and Quality.
- `rendering::worker::tests::a_failed_current_render_still_brings_the_editing_values` checks that a recipe that cannot render still brings the editor its values, as when a photo reopens with such a saved recipe.
- `render::family::tests::quattro_monochrome_capture_as_shot_names_a_usable_color_mode` checks the resolution from synthetic metadata.
- `render::tests::every_offered_choice_renders_and_another_cameras_is_kept_out` renders every white balance and color mode a Merrill, Quattro and Classic original offers, and checks that a choice only another camera offers is kept out when fitted.
- `multi_edit_runtime::tests::a_photo_whose_settings_are_not_loaded_keeps_its_saved_choice` pastes to a photo whose settings are not loaded, twice in quick succession, and checks the writer keeps its saved and then its first-pasted choice.
- `multi_edit_runtime::tests::a_paste_reports_only_its_own_kept_choices_once_every_photo_has_it` pastes to a loaded and an unloaded photo, edits the loaded one before the writer applies the paste to the other, and checks the paste's status line holds only its own kept choices.
- The acceptance jobs `smoke-base-response-monochrome-capture` (a Merrill original), `smoke-base-response-monochrome-capture-quattro` (a Quattro original) and `scenario-lifecycle-journey-monochrome-capture` (a Merrill, a colour-shot Merrill and a Quattro original) repeat the base response smoke and the lifecycle journey with the photos the catalog's `monochrome_captures` positions name listed in `FOVEONIC_TEST_MONOCHROME_CAPTURES` for the app and the fresh renderer (`scenarios.py --monochrome-capture INDEX`). The smoke opens its photo without a recipe, switches Rendering to Color with As Shot choices through the base-response states, and back to Monochrome. The journey opens the captures with saved Color recipes with As Shot choices and runs its saving, reopening, copying, pasting to every photo, defaults, resets and presets with them beside a colour-shot photo, then verifies its final images.

The Quattro code is an assumption: the code a camera saves in monochrome mode is not known. A tracked Quattro original shot in monochrome mode would pin it, and a Classic original shot in a black-and-white mode, if any Classic camera offers one, would show whether that mode needs handling.

## Acceptance catalog

The [acceptance catalog](../scripts/profiling/acceptance_cases.json) maps user paths to explicit checks. List a domain with `python3 scripts/profiling/acceptance.py --domain browser --list`, or list the full inventory with `--full --list`. The runner requires an explicit domain, job, `--full` or `--change-gate` and a new output directory. A catalog that repeats a job identifier or a user path fails selection, as does a slider declaration that repeats a fixture or case name. Its JSON report updates after each job with outcomes, evidence locations and counts of covered, partial and missing paths. Overall completion stays false until all selected jobs have returned. A missing selected input, unsupported job, missing completion artifact or failed child makes the run unsuccessful. Job success and coverage completeness are separate report fields. Covered means every mapped job passed the declared checks and the path has no recorded gap. Partial means some evidence exists while a mapped job or behavior remains unchecked. This inventory describes maintained acceptance contracts, not every possible ordering of user input.

The [Rust smoke modules](../crates/foveonic-gui/src/smoke/AGENTS.md) own native actions, observations and scenario expectations. Feature suites keep their readiness checks with their actions and assertions. Python's [scenario checks](../scripts/profiling/scenario_checks.py) validate intended edits before [image replay](../scripts/profiling/image_replay.py) checks capture identity and compares fresh renders. Shared results stay in `results.py`, isolated input staging in `inputs.py`, and workload identity and UI timing in `interaction_latency.py`. Runnable scripts and adjacent portable tests retain the existing commands and discovery pattern.

The [external RAW sample manifest](../scripts/profiling/external_raw_samples.json) pins ten Classic, Quattro and Quattro H originals used by the numerical matrix, capture metadata and ignored Rust tests. Each entry records its local filename, publisher download URL, SHA-256, byte length, camera family and source-reported license and notes. Fetch these photographs directly from RAW Pixls rather than adding them to the project's example release. SD9, SD10 and DP1s are listed under CC BY-NC-SA 4.0, while the other seven are CC0. The manifest preserves those different terms. The owner's photographs, including Hazy Coast, remain in the [example release](https://github.com/hank-bond/foveonic/releases/tag/example-photographs).

Prepare both original collections from the repository root:

```sh
cargo xtask examples sync
python3 scripts/profiling/fetch_samples.py
```

Both commands use `.local/example-photographs` by default. The external fetcher verifies every existing sample's byte length and SHA-256 before starting downloads. It leaves mismatched originals untouched and fails. Downloads are staged, verified and linked into place without overwriting another file. Use `--offline` to verify cached external samples without network access, or `--directory PATH` for a separate sample cache.

The [test input definitions](../scripts/profiling/test_inputs.json) track the ten-source numerical matrix, eight-photo interaction recipes, mixed-choice recipes and five slider fixtures. They name originals without personal paths. The external identities remain in their existing manifest. Other originals have pinned hashes in the test definitions. The Quattro H fixture explicitly aliases one original rather than claiming two independent photographs.

The [input setup command](../scripts/profiling/prepare_inputs.py) syncs both collections through their existing commands, verifies all declared originals and generates runner-compatible JSON plus aliases in a new directory:

```sh
python3 scripts/profiling/prepare_inputs.py --directory .local/test-inputs
# Use cached originals without network access:
python3 scripts/profiling/prepare_inputs.py --offline --directory .local/test-inputs-offline
```

Use `--source-dir PATH` for another original collection. Generated `render-cases.json`, `scenario-cases.json`, `choice-cases.json` and `fixtures.json` go to the render tools' `--cases` and the acceptance runner's `--cases`, `--choice-cases` and `--fixtures` arguments respectively. `smoke-sources.json` names the original for each smoke `source_requirement`. `provenance.json` records the verified original hashes, aliases and declarations. Existing output directories are preserved. Missing or changed originals fail before generating anything. The owner's Medium/Low Merrill originals are included in the example release, so both native RAW sizes can be rebuilt through the same setup command.

For a run, supply the built GUI through `--binary`, source photographs with repeated `--source`, and scenario input recipes with `--cases`. Broad selection, cached-switch and collection cases need eight declared manual exposure recipes. Use a representative mixed-camera set, with the Merrill pair first, to exercise the pending-edit re-add regression recorded in the plan. The choice journey takes `--choice-cases`, with two recipes using Sunlight and Incandescent white balance, no picked neutral, enabled Tone with contrast 0.25, manual exposure and a compensation source other than Dial. The journey chooses Sunlight and Dial, then bypasses Tone. The Incandescent case has nonzero Warmth and Tint. Check both choices and the original offsets in each final recipe and captured render. Multi-edit smoke requires eight source paths, and comparison and Smart smoke require at least two. Supply a Tiger original separately with `--tiger-source`, a source that produces an automatic haze estimate with `--dehaze-source` and a Quattro original with `--quattro-source`, as `smoke-sources.json` names them. The slider matrix requires `--fixtures` and `--slider-cases`. The four Advanced Color Range gestures use one recipe on the first source. Mixed gestures still require multiple recipes. Final app-image checks require `--renderer`. Capture checks need a local `--trace-processor`. Missing requirements are reported per job. Sources are hard-linked into a new owned folder with separate sidecars and home. Failed acceptance cases remain unsuccessful and are recorded in the plan. Windows default to the background. `--foreground` opts into foreground windows.

Legacy suites combine direct application operations, synthetic egui events, readiness checks, assertions and screenshots. Each catalog job describes its specific evidence. Exit status and a terminal screenshot establish sequential completion, not trace integrity. Their screenshots are evidence for visual inspection, not automatic image comparisons. The multi-edit smoke also checks selection, edits, retained textures and completion, and white balance, haze and Color Range picks on an editing photo that is not active: the pick cursor shows and the pick reaches every editing photo. The slider matrix declares 90 numeric control cases and exercises actual egui widget input for the declared fixtures and controls. It can compare settled results with fresh renders. Its inventory is limited to observed controls and declared configurations. Native scenarios have their own structured results and may combine direct commands with input dispatch. The render matrix compares complete floating samples and geometry against the supplied baseline, without claiming GUI coverage. None establishes physical pointer or screen presentation.

The key drive, `smoke-keys`, presses every [key binding](../crates/foveonic-gui/src/shortcuts.rs) as winit keyboard and modifier events that the app's event loop hands to egui-winit, so the platform's key translation runs as it does for a person's press. Each binding is pressed with no text field focused, where the drive checks its effect, and again with the browser search focused, where it checks that typing leaves the workspace alone. It also copies settings with Command+Shift+C (Ctrl+Shift+C off macOS) and pastes them onto another photo with the paste chord, through the system clipboard. `keys.json` records each press with the workspace state before and after it. The drive needs the app built with the `key-drive` feature, which adds a test constructor to the [vendored winit](../vendor/winit/FOVEONIC.md) and a window event queue to the [vendored eframe](../vendor/eframe/FOVEONIC.md); published builds leave it off. The coordinator's `key-drive-build` stage builds it, keeps it as `foveonic-gui-key-drive` beside the ordinary app and restores the ordinary build. It does not cover the operating system's delivery of key presses to winit.

Native correctness tests reuse an app session unless a job needs a clean start. A catalog job declares `clean_start` with its reason only when it depends on how the app starts or stops: startup and first-render timing (empty app caches, first allocations), first-run or upgrade behavior (settings resets, old cache removal, cache creation), shutdown (exit crashes, thread joins, leftover files) or a clean memory baseline. A clean start is a new app process with a new home, so its preferences, app caches and memory start empty. It keeps the operating system's and GPU drivers' shader caches as the host left them, so pipelines compile only for shaders that changed since the host last ran them. macOS and Windows keep those caches outside home, and on Linux the harness points the NVIDIA and Mesa caches at the host user's own. The latency jobs, `scenario-initial`, `scenario-warm-disk`, `capture-save-exit` and `shutdown-pending` are marked. Smoke and scenario jobs already launch the app once per job, and native session support covers only slider cases, so today the slider matrix is the only runner that shares a launch between cases.

`behavioral.py` runs one app for each fixture, theme and processing quality. Reuse requires Off mode and `--compare-images`. `--clean-start` launches each case separately instead. `acceptance.py` passes it only to a slider job marked `clean_start`. Each case opens its own staged inputs and recipes, so it starts from an explicitly applied, known state, and keeps its own evidence. Reused slider sessions also use `PresentMode::AutoNoVsync` and immediate UI-step repaints while retaining all 12 drag steps, layout stability checks and settled-frame presentation checks. After the shared app exits, the independent fresh-render checks run for every case. Reused sessions are marked unsuitable for fresh-launch latency comparisons. See the [session requirements](specs/slider-test-sessions.md).

When a group fails, the runner reruns each failed case in its own launch, up to the case where the session stopped, and records both outcomes under `clean_start_reruns` in `behavioral-report.json`. A case that passes alone failed because of what earlier cases left behind. That carry-over is a real finding, and the matrix still fails. A case that also fails alone is a case failure. A case left unverified because its group's verifier batch stopped at another case, and that passes alone, is recorded as `batch-stopped` rather than carry-over. Concurrent runs rerun failed groups after the cohort closes, under the guard each group ran with. Memory-guard stops, aborted groups, and sessions stopped by their deadline or an interruption are not rerun. A session whose app crashed on exit fails every case's exit check, so each case reruns alone and reports carry-over.

On macOS, `behavioral.py --workers N --memory-budget-mb M` runs those correctness groups concurrently. It also requires background windows and monitoring. The default remains one worker. Admission reserves each fixture's `worker_memory_mb` through application execution and sequential fresh verification. `--max-memory-mb` overrides every fixture reservation and child guard. Choose a total child budget that leaves room for the operating system and Python wrappers. Sampled guards cannot guarantee a physical-memory ceiling. A stopped or incomplete group blocks a passing aggregate. `acceptance.py --slider-workers N --slider-memory-budget-mb M` forwards these limits only to the slider matrix. Performance comparisons retain exclusive execution.

A slider case may declare `worker_memory_mb_by_family` to separate a brief heavy control from its fixture's lighter session. The precedence is global `--max-memory-mb`, then the case-family hint, then fixture `worker_memory_mb`. Custom fixtures still need a base guard unless a global guard is supplied. All hints are operational limits that need target-host validation. Concurrent groups use guard-qualified outer worker identities, while serial session grouping stays unchanged. Lighter pending groups are admitted first; the same full case identities and assertions remain required.

`--batch-image-verification` runs one independent renderer process per standalone case, or one process per reused slider session group. Each photograph gets a newly opened source, a fresh executor and preparation, and emptied spare GPU storage and upload caches, sharing only the device and compiled-kernel resources. Across a reused run or stripe with two or more cases, a deterministic guard sample (every 20th case in declaration order plus the final case) is excluded from the group batch and verified alone in its own fresh verifier process. Settings, geometry and complete bytes retain their independent checks. `--prune-verified-images` keeps the final successful slider reports, action logs and retention receipts while removing only fully verified raw sample pairs after their producers exit. It preserves failed evidence and all original/baseline files. Both options are available through `acceptance.py`.

Split native jobs between prepared hosts with repeated `--job` selectors. Freeze the same drivers, declarations, application and renderer on both hosts, then combine complete disjoint reports:

```sh
python3 scripts/profiling/acceptance.py --full \
  --merge path/to/first-host/acceptance.json \
  --merge path/to/second-host/acceptance.json \
  --directory .local/acceptance-merged
```

The merger requires identical platform/tool/frozen tracked-contract identities and the exact selected job union. It rejects failed, incomplete, duplicate and unselected jobs. Actual photographs and recipes remain per-job provenance, allowing host-specific prepared paths. It does not assert equality of arbitrary custom input declarations or reopen remote raw evidence. A Windows report cannot satisfy missing macOS work. Keep publication review and exclusive performance comparisons separate.

The numerical matrix streams processing-mode statistics through `profile_pipeline --compare-samples`, outside render measurements. `render_matrix.py --sample-comparator PATH` selects a current tool when the renderer itself is an older release. Pixel regression between two revisions comes from [render runs](./profiling.md#render-runs-from-any-revision), which need no stored approved images.

The transition journey combines seeded selection and exposure edits with single- and multi-photo quality changes, fixed Draft/Thumb drawn zoom/pan/Fit, matching scopes, framing and Before/After. Smart zoom also checks that display-demand changes preserve the Before rendition. The journey verifies quality for retained inactive tiles with one editing target, preserves active inspection during overview refresh, and restores the original photographic processing identity on returning to Final. It includes a controlled in-flight edit and quality change, and records the complete sequence and expected composition. The lifecycle journey checks Browse saves and reopening, Import isolation, clipboard command handlers, scoped defaults/resets, frozen copied-original recipes, a truncated RAW and valid-file recovery, and error acknowledgement. It observes the actual Process button disabled without a destination, enabled when picked, disabled after unpicking, and enabled after repicking before clicking it. Clipboard command output is captured before it reaches the OS clipboard. The browser journey types and clears search, changes name order, applies rating/pick commands, navigates, and checks the browser selection remains larger than the editing limit. Collection coverage stages 100 labeled aliases from eight originals, checks the eight-photo editing bound and retained edits, then returns to the original folder. Those aliases are a collection-size test, not 100 independent sensor samples.

The capture-exit job leaves a recording active and closes the actual application. Its report requires a saved trace, valid capture analysis and an `application_exit` action. The shutdown-edit job submits a Browse edit and requests close immediately, then checks each saved sidecar after process exit. It verifies accepted edits and revision advancement but does not establish that a sidecar write was still pending at close. Startup and already-pending capture-save shutdown cases also have controller-boundary tests. Background export checks decode every pixel of the real TIFF with Pillow after the app exits, on every platform. They check the expected dimensions and fail an export whose pixels all share one value. They do not compare the export with a fresh render.

Interaction smoothness is recorded by `scripts/profiling/smoothness.py` as part of the [release performance comparison](./releases.md#compare-performance-before-publication). It reports frame-gap distributions and is not a correctness check. Latency jobs compare two builds, so `acceptance.py` refuses them: [perf_compare.py](../scripts/profiling/perf_compare.py) runs them, directly or through the coordinator's [`compare`](#compare-two-builds). Acceptance jobs default to a disabled disk cache, with an explicit 1 GiB budget for warm-disk and Smart jobs. Legacy launches also retain the binary hash, inputs, window placement and owned cache namespace. Natural scenarios cover initial group selection, warm disk, single-photo edits in Quality and Speed, and eight-photo edits, switching, supersession and pressure. Initial selection begins after one active photo and the GPU device have loaded. These timings do not measure process startup, and input hashing warms the filesystem cache. Controlled delivery waits and screenshot durations are excluded from these latency comparisons. See [profiling usage](profiling.md) and the [behavioral testing plan](../plans/archived/behavioral-testing.md) for fixture formats and remaining coverage.

Each legacy smoke step has a 60-second liveness deadline. A stalled step fails with its requested/displayed state, admission, scopes, navigator and thumbnail readiness in the owned log. The direct smoke launcher also terminates its own process group on interruption or its overall timeout. Delegated runners forward interruption to their scenario owner, which closes its application. Forced termination of an unresponsive wrapper can still prevent cleanup. Check owned processes before controlled measurements.

The catalog explicitly leaves native file-dialog selection missing and preference-input/restart coverage partial. Other recorded gaps include native clipboard round-trips, rating filters and persistence, destination disconnects during export, and headed recorder-startup/save races. Unit or handler coverage is identified separately where it exists.

## Test coordinator

The [coordinator](../scripts/coordinate.py) runs selected jobs for one revision on registered test hosts and merges their results into one JSON file. It runs on the machine that coordinates and reaches every host through a [Rex](https://www.superlogical.com/rex/docs) server. The Rex server and the host's build and test tools are the only things a host needs beforehand: the coordinator copies everything else it uses, and keeps all of it in the `foveonic-coordinator` folder in the host's home directory, with the checkout, the Cargo target, the example originals and the lock. Deleting that folder removes the coordinator from a host.

The [install scripts](../scripts/coordinator/install/) prepare a host: [macos.sh](../scripts/coordinator/install/macos.sh), [linux.sh](../scripts/coordinator/install/linux.sh) and [windows.ps1](../scripts/coordinator/install/windows.ps1). Each checks the build and test tools, Rex and Tailscale, and that the Rex server starts on its own and listens on the tailnet (`--extra-listen tailnet://:7297`), so the coordinator reaches it through Tailscale identity. An Apple silicon Mac runs the server from a login item and needs the open-source `tailscaled` from Homebrew, because the Tailscale app offers the listener no way to ask who is calling. A Linux host needs only Nix: every step runs in the tested revision's development shell, so it keeps no clone of its own, and `rex.service` runs as a user unit enabled at boot, with a drop-in that adds the listener to the unit's own command. Windows starts the server at sign-in, in the desktop session, from a scheduled task. Run one on the host itself, such as `sh scripts/coordinator/install/linux.sh` or, on Windows, `powershell -ExecutionPolicy Bypass -File scripts\coordinator\install\windows.ps1`. Without `--apply` (`-Apply` on Windows) a script only checks and prints what it would change, and exits with status 1 if anything is left to do. Run again, it changes nothing. It installs only what the current user may, and prints the exact command for anything that needs an administrator, a password or a sign-in, and for restarting the Rex server, which would end its terminals. A tool it finds installed must still be on the `PATH` the host's [command wrapper](#host-registry) gives.

```sh
python3 scripts/coordinate.py run --hosts path/to/hosts.json --revision HEAD \
  --job change-gate --job rust-x3f@windows-host
```

Jobs come from the tested revision's own catalogs and the change gate's [settings](../scripts/change_gate.json) (its Python suites, lint commands and test stack), so `run --list` prints that revision's jobs with their platforms and needs. The oldest revision the coordinator can test is the one that added it; an older revision has no `scripts/change_gate.json` and is refused before anything runs. Each `--job` names a job, alone to run it on every eligible host, or as `JOB@HOST` to run it on that host only. A host is eligible when the job supports its platform and the host has every capability the job needs. `change-gate` selects every job marked for the [change gate](#change-gate) and places each on every eligible host; `change-gate@HOST` keeps the ones that host can run. `--working-tree` tests the tracked working tree, including uncommitted changes, as a snapshot commit made with `git stash create`, which leaves the branch, index and stash list alone. Untracked files are not included, and no local ref keeps the snapshot, so Git may later prune it here. `--plan-only` prints where each job goes without contacting any host. The jobs are:

- `python-suites`: the three Python suites, on macOS and Linux only.
- `node-lint` runs Clippy on the core library with the [node rules](../crates/foveonic/src/nodes/clippy.toml). Production nodes must use generated calls and typed plane or output allocations. The underlying GPU methods remain available to the generated code, GPU internals and tests. This runs in the Mac change gate.
- `browser-lint`: Clippy for the browser build with the platform lints, on macOS only, since only the macOS install script adds the `wasm32-unknown-unknown` target. The command comes from the gate's settings.
- `web-check`: the [browser check](./specs/web-build.md#checks) in headless Chrome for Testing, with the example originals, on macOS only, since only the macOS install script adds Node and Chrome for Testing. It needs `gpu`. The script comes from `web_check` in the gate's settings; the job passes once the check's last evidence, `heap.json`, comes back.
- `rust-x3f`: the core crate's `x3f` unit tests in release mode, a short Rust check.
- `rust-workspace`: the ordinary workspace tests in release mode.
- `rust-renderer`: the renderer example's tests in release mode.
- One job per group of the [ignored Rust test inventory](#ignored-rust-test-inventory), named by its group ID, on the platforms its markers name, or on every platform when they name none. A group marked `gpu` needs `gpu`.
- One job per [acceptance catalog](../scripts/profiling/acceptance_cases.json) job, named by its ID, except the latency jobs, which time two builds against each other and are the workflows of [`compare`](#compare-two-builds). Every one needs `gpu`, `display` and `interactive_desktop`. Smoke jobs run on every platform, unless their catalog entry names `platforms`. `smoke-display-x11` names Linux and lists `WAYLAND_DISPLAY` under `unset_environment`, so its window opens through Xwayland; full, change-gate and domain runs of the acceptance runner leave it out on other platforms, and naming it with `--job` there fails. Scenario and slider jobs need Unix process groups, so they run on macOS and Linux only. A job the change gate narrows, such as the slider matrix, also has a `-change-gate` job with the gate's selection. Smoke jobs that need a Tiger, Dehaze or Quattro source get it from the prepared inputs' `smoke-sources.json`.

Test groups and change-gate marks come from the catalogs.

### Sharded jobs

A shardable job's result does not depend on the host's platform, so when it is placed on several hosts it is split into shards that any of those hosts may run. Selected for one host, with `JOB@HOST` or because only one host is eligible, it runs whole there. The shardable jobs are:

- `slider-matrix`: ten shards, `slider-matrix.N-of-10`, each running one stripe of the job's declared selection through `acceptance.py --slider-stripe INDEX/10`: every tenth (fixture, theme) pair, with all of that pair's runs, as [behavioral.py](../scripts/profiling/behavioral.py) stripes it. A stripe may hold no runs. When every stripe passed, the coordinator combines their coverage with the tested revision's `acceptance.py --combine-coverage`, and gives the job's `coverage` and `coverage_complete` as a whole run's report would.
- The ignored-test groups the [inventory](#ignored-rust-test-inventory) gives shards, `foveonic-gpu` and `foveonic-gpu-originals`: six shards each, `GROUP.N-of-6`, each running every sixth test of the group in plan order, as the [test planner](../scripts/profiling/rust_test_inventory.py) stripes it. More shards than hosts lets a host that finishes early take more of the group.

`run --list` marks them. Each host runs its own jobs first, then takes the next shard it has not tried, of a job whose stages passed there, until none is left. A failed shard runs once more on another eligible host. A shard whose host lost contact before it ended is not an attempt: it goes back to the pool for the other hosts. While a shard it has not tried runs elsewhere, a free host waits, because that shard may fail and come back to it. In the result, a sharded job is one entry with no host and every attempt of each shard: `passed` when every shard passed, `failed` when a shard failed on two hosts or on the only host that could run it, `not-run` when a shard never ran, and `suspect` when a shard failed on one host and passed on another. A suspect job names the hosts its failures came from in `suspect_hosts`. Its `seconds` add up the host time of every attempt, so they are not wall time. It does not pass the run: the failure may belong to that host's platform or hardware rather than to chance.

### Compare two builds

`compare` times the tested revision's app against a base commit's on one host. Use it on every change that could affect speed, with the workflows that change touches:

```sh
python3 scripts/coordinate.py compare --hosts path/to/hosts.json \
  --workflow latency-slider-drag-2 --workflow latency-cache-workflow-2
```

The tested revision is a snapshot of the tracked working tree, including uncommitted changes, unless `--revision` names a commit; the base is `main` unless `--base` names another. `--host` names the host. By default it is the first registered one that can: a macOS or Linux desktop marked `trusted_timing`, which means the owner has checked that identical builds measure alike there. A named host that cannot is refused with what it lacks. Workflows are the jobs of the tested revision's acceptance catalog whose driver its `build_comparison` names, the latency jobs, named by their IDs, such as `latency-initial-1` for opening a photo, `latency-warm-edit-quality-1` for editing it, `latency-cached-switch-8` for switching between photos, `latency-slider-drag-2` for dragging a slider and `latency-cache-workflow-2` for zooming, editing and returning to Fit. Without `--workflow` it runs that entry's `default`, which covers opening, editing and switching photos; `--full` runs them all. `--list` prints them. `--memory` also compares each workflow's exact peak memory, in trials of its own. `--trials` sets the trials per build, an even number of at least six, and `--fresh-base` measures the base again.

The comparison is one job, run as any other: the host is taken, its clock checked, and both revisions are shipped. The tested revision is checked out, built by the app-build stage and given the prepared inputs. Then:

1. The base is built with the app-build stage's command, in its own worktree and Cargo target in `builds`, beside the tested checkout's, so building it leaves the tested build as it was. It is built in the tested revision's environment, such as its Nix development shell, so both apps come from the same compiler and the comparison measures the change in source; a toolchain change shows when a release compares packaged apps. Its app is kept in `builds/COMMIT`; a later comparison against the same commit builds nothing. Base builds are bounded as [host disk use](#host-disk-use) describes.
2. The tested revision's [perf_compare.py](../scripts/profiling/perf_compare.py) measures both apps on each workflow in turn, alternating them trial by trial, after one discarded launch of each, and judges each action by its floors and the separation of its trials. Its base measurements are kept in `before-sets` and reused for a day by later comparisons of the same base build, workflow, inputs, trial count and measuring scripts. These still measure the base twice, alternating with the tested app, and measure both again when those trials have drifted from the kept set.

It prints each workflow's verdict and a line per action, such as:

```text
latency-warm-edit-quality-1: within noise
  initial-selection                      153.2 ->     160.0 ms     +6.7 (+4.4%)   floor   20.0  p 0.0649  within noise
  warm-edit                               16.6 ->      16.7 ms     +0.0 (+0.1%)   floor   20.0  p 0.4740  within noise
overall: within noise
```

The job's evidence is `comparison.json` and that summary. A comparison that fails part way, for example on a trial whose timing another workload spoiled, keeps the workflows it finished in `comparison.json`, and the command prints their verdicts with the failure. perf_compare.py exits with status 1 on a regression, which fails the job, and the command then prints the summary and exits with status 1, as on a failed run. Like any step, the comparison stops after three hours; `--full --memory`, a release's set, takes longer, so run it on the host directly as the [release checks](./releases.md#compare-performance-before-publication) do. Reading a verdict and choosing trial counts are described in [profiling](./profiling.md#compare-two-builds).

### Host registry

The host registry is a JSON file that stays outside the repository, because it names private machines. It holds `schema_version` 4, `rex_cli` (the Rex command on the coordinating machine), `example_photographs` (the coordinating machine's verified example originals, relative to the registry) and a `hosts` list. Each host sets every one of these fields:

- `name`: the name used in `JOB@HOST` and in results.
- `rex_address`: the Rex server address, such as `http://host.example.ts.net:7297` for its tailnet listener, or `ssh://user@host`.
- `platform`: `macos`, `windows` or `linux`.
- `gpu`: a description of the GPU, for the result.
- `capabilities`: `gpu`, `display`, `interactive_desktop` and `trusted_timing`, each `true` or `false`, as seen by programs the Rex server starts. On Windows these depend on where the server runs: one started at sign-in runs in the desktop session, with the GPU and a display, but one started over SSH runs in session 0, with neither.
- `files`: files the coordinator copies into the host's `tools` folder for every run, as `{"name there": "path relative to the registry"}`: the host's command wrapper, and any files its `setup` and `teardown` commands use.
- `command_prefix`: arguments placed before every build and test command, normally the wrapper from `files`, such as `["sh", "../tools/run.sh"]`. Rex starts commands directly with only the Rex server's own environment, so the wrapper puts the build and test tools on `PATH`, or enters a Nix development shell, and then runs its arguments. On Windows a `cmd` wrapper ending in `%*` passes arguments on exactly as Rex quoted them; a PowerShell wrapper does not keep empty or quoted arguments.
- `setup`: commands, each a list of arguments, run in the checkout after the tools are copied and before the revision is shipped. A Windows host can use one to fail preparation when its Rex server runs in session 0. A Linux host can use one to set its display layout for GUI jobs.
- `teardown`: commands run in the checkout when the host is put back, every time the coordinator took the lock, even when preparation or a job failed. Each runs even if an earlier one failed. Use them to put back what `setup` changed.
- `trace_processor`: a Perfetto Trace Processor relative to the home directory, for acceptance jobs that record captures, or empty.
- `gui_prefix`: arguments placed before every acceptance command, such as `caffeinate -u -d` to keep a Mac display awake or `kde-inhibit --power --screenSaver` on a Plasma desktop, or an empty list. On Windows a screen saver holds the input desktop, so no window has the foreground and Windows refuses display changes such as switching Advanced Color; a prefix there can end one that has no password and keep the display awake. `kde-inhibit` exits 0 whatever its command returns, so an acceptance job also needs its `acceptance.json` to show `jobs_passed`.
- `display`: the monitor that native GUI jobs open their windows on, by the system's name for it (`HDMI-A-5`, `\\.\DISPLAY10`, or on Windows the name Display settings shows, such as `VDD by MTT`), or empty to let the app choose. The coordinator passes it to acceptance commands as `FOVEONIC_DISPLAY`, which [opens the app there](specs/gui-workspace.md) and fails a launch that cannot. Name a test monitor where a person watches the host's own display. Comparisons do not get it: they keep the 1440x1000 workspace on the app's own choice of monitor, the geometry of the base build, the previous release and the recorded latency baselines. On Windows the display smoke switches the Advanced Color modes of a monitor the launch names.
- `startup_limit_seconds`: how many seconds a native GUI test launch may take to become ready before it [fails](specs/gui-workspace.md), a positive whole number. The coordinator passes it to acceptance and comparison commands as `FOVEONIC_STARTUP_LIMIT_SECONDS`. Use the app's default of 15 on most hosts and more on a slower one, such as 30 on a host with integrated graphics, whose first launch of a new build compiles its graphics programs slowly.

Setup and teardown commands are host plumbing, so they run without `command_prefix`. A broken development environment then cannot stop teardown from putting the host back. A command that needs the development environment names it itself.

Unknown or missing fields, and missing files, fail before anything runs.

### Windows desktop sessions

A Windows Rex server serves one user on the named pipe `\\.\pipe\rex-<SID>`. An `ssh://` address reaches the server on that pipe, and starts one in session 0 when none is running. Start the server at sign-in in the desktop session, and keep that user signed in. The [install script](../scripts/coordinator/install/windows.ps1) registers a sign-in task at normal priority that retries for up to five minutes until Tailscale has its address, since a server started earlier cannot bind the tailnet listener and exits. A server that an `ssh://` address starts in session 0 during those minutes takes the pipe, and the task then stops retrying, so reach a Windows host through its tailnet address. `rex server install --user` writes a Run entry instead, which starts once and can fail that way. A second server for the same user can run with its own `REX_RUNTIME_DIR`, which adds a suffix to its pipe name, but an `ssh://` address cannot reach it.

### What a run does

The coordinator resolves the revision. On every host with work at once, it:

1. Runs one command in the host's own shell, `sh` or Windows PowerShell, that creates the work folder's `tools`, `checkout` and `tmp` folders, and takes the host lock by creating the `host.lock` folder. Its terminal's process reports the home directory, which later steps use to start in the checkout. If the lock folder already exists, the host is reported busy with the owner recorded in its `owner.json`, or as not recorded yet when the run that took it has not written one, and nothing runs there. The one exception is a lock abandoned on this machine: when `owner.json` names this machine as the coordinator and its process has ended (a process ID the system has since reused counts as running, so that host stays busy), the coordinator claims the lock by renaming `owner.json` to a name of its own run, so of several runs that find the lock at once only one goes on, and the lock stays held. If the renamed file no longer names the abandoned run, another run reclaimed the lock first: the file is renamed back and the host is busy. The claiming run puts the host back for that run, as step 7 does for that run's own sessions, records it under `reclaimed` in the host's report, logs the run it reclaimed from and takes the lock. If that leaves anything behind, listed under `reclaimed`, the host stops with an error and needs `cleanup`. So does a lock whose claiming run stopped before putting the host back: it shows its owner as not recorded yet. Otherwise the coordinator copies the run's owner into `owner.json`.
2. Copies the [host tool](../scripts/coordinator/host_tool.py), its layout and the host's `files` into `tools`, so every run works with the coordinator that started it, whatever revision it tests. Then it runs the host's `setup` commands and checks, through the wrapper, that Git, Cargo, Rust, Python 3.10 or newer and, on Windows, clang-cl and CMake are there, naming any that are missing. The coordinator installs none of them. It bounds the host's caches, as [host disk use](#host-disk-use) describes. Last it reads the host's clock, free disk and work folder size. It stops if the host has less than 20 GiB free (`DISK_FLOOR_BYTES`), naming what the work folder holds, if the clock is more than a minute from the coordinating machine's, or if any file in the Cargo targets, `target` and `builds/target`, is dated after the host's own clock. Cargo rebuilds only what is older than its sources, so output written while a host's clock ran ahead is never rebuilt, and the host would silently test old code; the last check finds that output even after the clock was set right. The error says to set the clock and to empty the host's caches, its `target` and `builds` folders among them, with [`clean`](#host-disk-use).
3. Creates the checkout with `git init` if needed, with LF line endings, and reads its current commit. It sends a Git bundle with `rex cp` holding only the commits after that one, the full history when the host has nothing the coordinating repository knows, or nothing when the host already has the revision. The host fetches the bundle and checks out the revision, skipping the checkout when the clean checkout is already at the revision: rewriting the Git index would make the core crate's build script rerun and recompile the workspace crates. Ignored folders, such as the shared test interpreter, stay between runs.
4. Runs `scripts/setup_tests.py --install`, and empties the host's run folder.
5. Runs the shared stages its jobs and the shardable jobs it may share need, once each: the workspace test build with its compiler messages, the shared test inputs with the inventory's fixture copies, the Rust test plan, and the app and renderer build. A stage whose required stage failed does not run and records that stage as `blocked_by`; the others still run. When the inputs stage is among them, the coordinator first copies the example originals the host lacks into the work folder's `photographs`, which stays between runs, and the inputs stage verifies them. Downloading them needs GitHub credentials, which hosts do not hold. A job whose stage did not pass fails without running, naming the stage that failed.
6. Runs each of its own jobs, then the shards it takes, in its own Rex session, one Rex terminal per step, stopping the job at its first failed step, and copies back its evidence, such as an acceptance job's `acceptance.json`. An acceptance job passes only when its step exited 0 and that report shows `jobs_passed`. Each terminal is labelled with its folder and step, such as `stages/plan`. Other evidence stays in the host's run folder until the next run. If anything other than Rex fails during a job, that job fails and the next job still runs.
7. Puts the host back: kills the run's own Rex sessions, runs the host's `teardown` commands, deletes the fixture copies and the `tmp` folder, and releases the lock. The deletions use the host's own shell, not the wrapper.

A step that runs for more than three hours, or whose terminal shows no progress for 30 minutes (`STALL_SECONDS`), fails with exit status 124, like any failed step: its job or stage fails, and the next teardown command still runs. Progress is a change in the length of the terminal's text, so a line redrawn in place at the same length does not count, or a changed Rex program status; the coordinator looks once a minute, so a stalled step stops up to a minute late. The longest quiet stretch recorded is one GPU test that runs for about ten minutes on Windows and up to 17 on Linux without a line of output, and the slider matrix, whose terminal shows nothing for its whole run, reports each case as a status. A step that prints more than its terminal keeps, about 64 MiB, could look stalled, as its output stops growing. Each stage, job and teardown command runs in its own Rex session, and closing that session stops the step, so a hung test build does not hold the Cargo target while the app builds. A step that a signal ends, such as a crash, fails with status -1 and the signal named at the end of its log.

Ctrl-C stops the run: hosts take no more shards, each finishes its current step, starts nothing more and is put back, and `result.json` is written with the jobs not run marked `not-run` and the hosts `stopped`. The coordinator's Rex commands run in their own process group, so Ctrl-C reaches only the coordinator. A second Ctrl-C does not stop that either: the coordinator still waits for every host to be put back, writes `result.json` and exits with status 130. To abandon the run at once, end the coordinator process. The next run from the same machine reclaims its locks; from another machine, use `cleanup` on each host first.

A step outlasts a dropped link: when Rex fails while the coordinator waits for a step or reads its output, it tries again after 5 seconds, then after pauses that double up to a minute, until five minutes after the first failure, counting the failed requests' own time. A wait that returns no status asks the terminal's process whether the step ended.

When Rex itself fails on a host after that, or at any other point, for example because the network or Tailscale drops for longer, the coordinator takes it as lost contact. The host gets no more work. The job it was running is `not-run` with the error as the reason, its jobs not yet started are `not-run` with the same reason, and the shard it was running goes back to the pool. A sharded job lists such hosts under each shard's `interrupted`, and a shard that no host ran gives the job a `reason`. The coordinator still tries step 7 three times, 30 seconds apart. If that does not finish, or a teardown command, the deletion of the run's own files or the unlock fails, the host's report in `result.json` lists under `left_behind` what may remain: the lock, the teardown commands still to run, the fixture copies and `tmp` folder, and the Rex sessions still open. The coordinator prints the same on standard error with the cleanup command for the host, and exits with status 1 even when every job passed. If the lock step itself loses contact before it ends, the lock is listed because it may be held.

Each step's output is captured from its terminal into a log in the output directory, `.local/coordinator/RUN` by default. `result.json` gives each host's report, with what was shipped and its preparation, stage, job and restore steps with exit status, duration and log, and each job's outcome on each host: `passed`, `failed`, or `not-run` when its host was busy, unreachable, lost contact or failed preparation before the job ended, with the `reason`, and one entry for each sharded job, as described in [sharded jobs](#sharded-jobs). It also gives the run's wall time in `seconds` and marks a working-tree snapshot with the commit it was made on. The run passes only when every job passed. A terminal keeps about 64 MiB of output, so a step that prints more loses its oldest lines. The workspace test build writes its compiler messages to a file, and no other step comes near that.

The Rex app shows each stage and job as a program status, nested under the run: working while it runs, then done or error, with a short message such as `12/35 tests, 1 failed` or `slider-matrix 4/9 cases`, and a progress bar when the host tool can count tests, acceptance jobs or slider cases. The host tool reports these to its terminal (OSC 7501) when the coordinator names the run and task in `COORDINATOR_RUN` and `COORDINATOR_TASK`. Preparation steps and steps that do not run the host tool, such as the change gate's Python suites, report none. Nothing reads them back.

Reusing an application between jobs is not yet supported.

### Run one command on a host

Builds, tests, app runs and anything else that writes on a coordinator host go through `exec`, so they hold the host lock, never overlap a run or another agent's work, and use the coordinator's environment and folders:

```sh
python3 scripts/coordinate.py exec --hosts path/to/hosts.json --host HOST -- cargo build --release
```

It is a run with one job, `exec`, whose one step is the command: the host is taken and prepared as [steps 1 to 4](#what-a-run-does) describe, without its `setup` commands, and the revision is shipped and checked out. The command then starts directly, not through a shell, in the checkout through the host's `command_prefix`, with the shared Cargo target and the work folder's `tmp`, and the host is put back. Pass `sh -c '...'` or `cmd /c ...` for shell syntax. The revision is a snapshot of the tracked working tree, including uncommitted changes, unless `--revision` names a commit. `--gui` also runs the host's `setup` commands, which prepare its display for GUI work. Its `teardown` commands run either way, as after [`clean`](#host-disk-use), so they also put back what an abandoned run that `exec` reclaims set up. Output to keep goes in the run folder, `~/foveonic-coordinator/run`, which the next run empties.

The command's output is printed when it ends, after the run's progress lines, and the command exits with its status, or with 1 when the host was busy, preparation failed or the host was not put back. The run's log and `result.json` are in `.local/coordinator/RUN`. A host whose lock is held fails at once, naming the holder and its command; `--wait MINUTES` tries again every minute for that long, each attempt a run of its own with its own folder. The command stops, with status 124, after three hours, or once its terminal has shown no progress for 30 minutes; `--stall-minutes` sets another limit, such as a shorter one for a command known to print often; progress is looked at once a minute, so a limit below a minute acts as one. Ctrl-C lets the command run to its end before the host is put back. To stop it at once, end the coordinator process: the next run from this machine reclaims the lock, as for any run.

### Host disk use

What the coordinator writes on a host is under its work folder, `~/foveonic-coordinator` or `%USERPROFILE%\foveonic-coordinator`; deleting that folder removes it from the host. Every step's `TMPDIR`, `TMP` and `TEMP` point at the work folder's `tmp`, so what the app, its tests and the tools leave in temporary storage stays there, and putting the host back deletes it. Outside the work folder, the host's own tools keep their shared caches: Cargo's downloaded crates in `~/.cargo`, on Linux the Nix store's development shells, and the app's preferences file. The coordinator bounds none of these. The host's `setup` and `teardown` commands, which the registry supplies, run with the host's own environment.

The work folder holds one checkout and one run folder, which each run replaces, the example originals, and these caches, bounded by named constants in the [host tool](../scripts/coordinator/host_tool.py). Every run bounds them when it takes the host, deleting the least recently used first, but never the most recently used, such as a build just made:

- Base builds for comparisons, one folder per commit: at most 3 (`BUILDS_KEPT`) and 1 GiB together (`BUILDS_MAX_BYTES`). A release app is about 115 MB on Linux, with its line tables, and about 40 MB on macOS and Windows. Building or using one marks it used.
- Before-sets, the measurements of base builds: at most 50 (`BEFORE_SETS_KEPT`) and 64 MiB (`BEFORE_SETS_MAX_BYTES`). Reusing one marks it used.
- Cargo targets, the tested checkout's `target` and the base builds' `builds/target`: Cargo keeps every revision's output and never removes any, so a target past 25 GiB (`TARGET_MAX_BYTES`) is deleted whole, and the next build starts afresh.

Each run reports the host's free disk and the work folder's size in its log and under `disk` in the host's report. One walk of the work folder finds its size and any future-dated build output; files that vanish during it, as a build beside it deletes them, are skipped.

To empty the caches on hosts, for example before a host is used for something else:

```sh
python3 scripts/coordinate.py clean --hosts path/to/hosts.json --host HOST [--host HOST ...]
```

It takes each host's lock, so it waits for no run: a host in use is reported busy and left alone. It deletes the Cargo targets, base builds, before-sets and the run folder, keeps the checkout and the example originals, prints the free disk, and puts the host back, which deletes `tmp` and runs the host's `teardown` commands, though it ran no `setup`. Its report goes to `.local/coordinator/clean-TIME-HOST`. The host keeps one run folder, which each run replaces; the coordinating machine keeps every run's output in `.local/coordinator` until it is deleted.

### Clean up after an interrupted run

```sh
python3 scripts/coordinate.py cleanup --hosts path/to/hosts.json --host HOST
```

This puts back what an interrupted run left on one host, as step 7 does, but kills every Rex session whose label starts with `coord-` and releases the lock whichever run holds it. Its log and `cleanup.json` go to `.local/coordinator/cleanup-TIME-HOST`. It exits with status 1 when anything is still `left_behind`, judged as for a run. Run it only when no coordinator run is using the host, because it stops that run's sessions and releases its lock. A run left by a coordinator that ended on the same machine needs no cleanup: the next run from that machine reclaims its lock, as step 1 describes.

## Change gate

The [change gate](../scripts/change_gate.py) is the smaller set of checks to run on every change. Release checks stay as described elsewhere in this document. The gate supports macOS only. Run it on a macOS GPU host with a desktop session, using the shared test interpreter:

```sh
.local/test-python/bin/python scripts/change_gate.py \
  --trace-processor path/to/trace_processor_shell --directory .local/change-gate
```

It runs these steps in order and stops at the first failure:

- The three Python test suites.
- Clippy for production node dispatch and storage, using `node_lint` in the gate settings.
- Clippy for the browser build, the core library and the interface, with the lints that send threads, locks, channels, clocks and file opens through `foveonic::platform`. Its command and the `CLIPPY_CONF_DIR` that selects those lints are `browser_lint` in the gate's settings. The lints apply only to the browser build, where `platform` has its own types. Natively, `platform` re-exports the standard library, so the same lints would flag every use of it.
- The [browser check](./specs/web-build.md#checks), `web_check` in the gate's settings: it builds the browser app and drives it in headless Chrome for Testing with the example originals in `.local/example-photographs`. Its first run needs the network, to install the `wasm-bindgen` CLI that matches `Cargo.lock`.
- A release build of the app and the renderer example.
- Ordinary workspace tests and the renderer example's tests, both in release mode.
- The ignored-test groups marked `change_gate` in the [inventory](#ignored-rust-test-inventory). The gate prepares the inventory's full-copy fixtures in its output directory and deletes them after these groups.
- The native jobs and slider cases that the `change_gate` entry of the [acceptance catalog](../scripts/profiling/acceptance_cases.json) selects, through `acceptance.py --change-gate`: every smoke and scenario job and a narrowed slider matrix. The full slider matrix and the latency jobs stay release checks.

Each step's command, exit status, duration and log are recorded in `change-gate.json` in the output directory. Through the coordinator on the Mac, Linux and Windows hosts, the gate took about 17 minutes in December 2026, builds included. Native jobs took 4 minutes on the Mac, 7 on Linux and 2 on Windows.

## Ignored Rust test inventory

Each ignored test classifies itself: its `#[ignore = "..."]` reason is a list of markers from a fixed vocabulary, or starts with `excluded:` and says why the test stays outside the suite. The markers say exactly what the test needs: `gpu` only if it creates a GPU device, `originals` only if it opens tracked originals, and so on.

| Marker | Meaning |
|---|---|
| `gpu` | Needs a host with a working GPU adapter. |
| `exiftool` | Needs ExifTool installed. Runs with `--nocapture`, so its export warnings stay visible. |
| `originals` | Needs the [tracked originals](./specs/performance-diagnostics.md#reproducible-test-inputs) in `FOVEONIC_FIXTURE_DIR`, which tests open by name through `foveonic::test_originals()`. |
| `alone` | Needs a process of its own. |
| `slow` | Too slow for the ordinary test run. |
| `macos`, `windows`, `linux` | Compiles only on that platform. |

For example, `#[ignore = "gpu originals"]` or `#[ignore = "excluded: timing, not correctness"]`. Exclusions are timing measurements, which are not correctness checks, checks that need an original the test inputs lack, and a memory check that needs a group of its own.

The markers make the groups: each group runs the ignored tests of one test target that have the same markers, and is named after them, such as `foveonic-gpu-originals`. A new combination of markers becomes a new group. The [inventory](../scripts/profiling/rust_test_inventory.json) names each test target's sources and keeps only what markers cannot say: which groups the [change gate](#change-gate) runs and how many shards a group splits into. A setting for a group no test makes fails.

The [planner](../scripts/profiling/rust_test_inventory.py) reads the ignore attributes in the test targets' sources, and compares them with each compiled target's ignored tests and reasons from libtest's JSON listing, which is unstable, so it sets `RUSTC_BOOTSTRAP=1` for the listing only. The coordinator runs the tested revision's planner with `--groups` on that revision's sources, to know the groups before anything is built. A reason outside the vocabulary, an ignore attribute the planner cannot read, a declared test that does not compile on a platform its markers admit, a compiled test the sources do not declare for this platform, and ignored tests in a test target the inventory does not name all fail planning, so no ignored test goes unrun without saying why. A test that compiles only on some platforms must name them. The plan names the other platforms' groups. The surface reconfiguration race test in `foveonic-gui-gpu-macos` needs a Core Animation layer, so it compiles only on macOS. Windows and Linux have no automated check for that race. A classification is not an execution result or a waiver. Ordinary workspace tests remain required separately.

Prepare the cached originals in a new output directory, then capture clean Cargo JSON stdout. The opt-in `--rust-fixtures` adds independent full-file copies of the inventory's exact standard set alongside the existing GUI/numerical declarations. It verifies every required cached input before creating output, rehashes the copies and writes `rust-fixtures.json` receipts with inventory provenance in `provenance.json`. Every required original comes from the example-photo release or the raw.pixls.us manifest, and must already be cached under its pinned inventory filename. This option adds no downloads and never substitutes another original.

```sh
python3 scripts/profiling/prepare_inputs.py --offline --rust-fixtures \
  --directory .local/release-test-inputs
cargo test --offline --locked --release --workspace \
  --no-run --message-format=json > .local/compiler-tests.jsonl
python3 scripts/profiling/rust_test_inventory.py \
  --compiler-json .local/compiler-tests.jsonl \
  --fixture-dir .local/release-test-inputs/rust-fixtures/standard \
  --output .local/rust-test-plan.json
```

The planner verifies source hashes before printing standard serial libtest commands and environment assignments. It runs listings only. Apply each command's environment removals before its explicit assignments, then prepend its `library_path` to `PATH`, as Cargo does when it runs a test. On Windows the staged DirectX shader compiler DLLs are found only through that path. Keep tests marked `alone` in their separate processes. Source-copy membership and the additional originals' download provenance live in the inventory. Missing required inputs fail planning. Exclusions remain visible and must not become passes.

The release and RAW Pixls have no redistributable original from the Classic DP2, DP1 Quattro or DP3 Quattro, no Quattro above ISO 100 and no rotated Quattro. Tests that need one of these remain exclusions, and the high-ISO Quattro filter support and rotated Quattro previews lack an original-file check.

## Test environment setup

Pillow is a declared dependency in the pinned [test requirements](../scripts/test-requirements.txt). The common setup command prepares one reusable `.local/test-python` environment for all Python suites. Individual tests do not install dependencies or create environments. Use `.local/test-python/bin/python` for the Python check groups (`.local/test-python/Scripts/python.exe` on Windows). CI runs the three suites on macOS and Linux only, in line with the platform priority in [AGENTS.md](../AGENTS.md): Windows must not break, and only macOS and Linux are optimized. On Windows the artwork suite passes, but the profiling and scripts suites fail; the [Windows release plan](../plans/archived/windows-release.md#python-suites-on-windows) lists the causes.

Run the [test setup command](../scripts/setup_tests.py) from the repository root. Python 3.11+, Rust 1.88+ with Cargo, and Git are bootstrap prerequisites. Build-identity tests create isolated Git repositories and fail if Cargo or Git is missing. Native builds also need a C/C++ compiler and CMake for the JPEG XL dependency. Prepare native build tools once per shared test host and select that toolchain and CMake path for subsequent builds. Individual test cases must not install them. On macOS, install/select Xcode command-line tools first. Building the native app bundle still requires Xcode 26+ as described in [release guidance](./releases.md).

```sh
# Check installed tools without installing or downloading anything:
python3 scripts/setup_tests.py
# Explicitly install missing supported tools, then sync/verify the images:
python3 scripts/setup_tests.py --install --images
# Repeat using the existing tools and cached originals only:
python3 scripts/setup_tests.py --images --offline
```

The command checks Rust, Cargo, Git, rustfmt, Clippy, a C/C++ compiler, CMake, ExifTool and the shared Python test dependencies. Windows requires `clang-cl`, as used by the native build. Online image preparation also requires GitHub CLI and an authenticated GitHub session for the example release. The tool list and install mappings live in the setup script. Missing prerequisites and failed installations return a failing exit status. `--install` installs missing Homebrew packages on macOS, missing Rust components through rustup, and prepares the shared Python environment from the pinned requirements. Repeated runs reuse dependencies that already match. Homebrew, Rust, Git and Xcode must already be installed. On other systems, install the reported native tools with the system's package manager and rerun the checker. Tests never install tools themselves. `--offline` cannot be combined with `--install`.

On Windows x64, setup also checks the pinned DirectX shader compiler archive and its `dxcompiler.dll` and `dxil.dll` files. `--install` downloads and verifies the same archive used by the Windows release workflow, then stages both DLLs beside application and test executables under Cargo's debug and release target directories. Cargo metadata resolves the target root, including a custom `CARGO_TARGET_DIR` or Cargo configuration; its offline lookup requires the workspace dependencies to be available locally. Existing different DLLs are left untouched and reported as conflicts. A later check verifies the cached archive and all staged copies without downloading. These paths cover native Windows builds; an explicit cross-target build may need additional staging beside its executables. The trace processor remains a separately supplied tool for trace-based checks.

On Windows, `--virtual-display` checks for the open-source [Virtual Display Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver), a virtual monitor that offers Advanced Color where a host's own display does not. With `--install`, run from an administrator prompt, it downloads the pinned driver and the nefcon device tool, verifies both checksums, trusts the driver's publisher and creates the device. It keeps an existing `C:\VirtualDisplayDriver\vdd_settings.xml`, and the trusted publisher certificate stays after the driver is removed. The default check and the coordinator's preparation never install it. A host whose registry `display` names it runs GUI jobs on it rather than on its own displays, and the display smoke switches its Auto Color Management and HDR.

For Windows builds, configure the compiler as in CI before running Cargo:

```powershell
$env:CC = 'clang-cl'
$env:CXX = 'clang-cl'
$env:CXXFLAGS = '-DNOMINMAX -DWIN32_LEAN_AND_MEAN -D_CRT_SECURE_NO_WARNINGS'
```

`--images` reuses the existing example sync and external-sample verifier. Repeated runs preserve originals and sidecars. `--source-dir PATH` selects another image cache. For the generated recipes and aliases used by the larger behavioral suite, continue using `prepare_inputs.py` above with a new output directory. GPU availability, graphical sessions, independent pixel baselines and the optional Trace Processor remain requirements of the specific suites that use them.

## Capture metadata exports

The headless [capture export tests](../crates/foveonic/tests/capture_export.rs) exercise seven real photographs through all five formats (35 exports): Merrill, Classic SD9 and SD15, DP1s, Quattro, Quattro with a descriptive lens name, and Quattro H. Each checks the source against maintained sample hashes, compares metadata-only loading with full decoding, removes a disposable source copy before exporting, and independently reads capture details and geometry with ExifTool. Cases apply a quarter turn and centered half crop, then resize to 96×64. The originals and saved editing recipes remain untouched. These checks cover processing and export APIs, not desktop UI interactions.

Requirements: a working GPU, the example collections prepared above, and `exiftool` on `PATH`. Use the [test environment setup command](#test-environment-setup) to check or explicitly install it. A missing photograph, changed source hash or unavailable ExifTool fails the selected test.

Run all seven groups serially from the repository root:

```sh
cargo test --offline --release -p foveonic --test capture_export -- --ignored --nocapture --test-threads=1
```

The [command-line tests](../crates/foveonic/tests/command_line.rs) run the `foveonic` binary on the hash-checked Merrill example. They check `convert`'s naming with `-1` suffixes, that a conversion continues past an unreadable photo and exits with failure, that `--conflict overwrite` replaces outputs, that `convert --recipe sidecar` writes beside the original with its saved edits and that a missing preset fails before any photo, that `render` writes a DNG and refuses an existing destination, and that `--profile` reports an export's render and encoding stages. They need a working GPU and the tracked originals in `FOVEONIC_FIXTURE_DIR`:

```sh
FOVEONIC_FIXTURE_DIR=.local/example-photographs cargo test --offline --release -p foveonic --test command_line -- --ignored --test-threads=1
```

A separate CPU-only encoder test checks 33 combinations of destination color space, TIFF compression, JPEG quality, PNG depth and JPEG XL quality/lossless mode. It requires ExifTool, with no originals or GPU:

```sh
cargo test --offline --release -p foveonic --lib encoding_options_have_clean_capture_exif -- --ignored --nocapture --test-threads=1
```

These checks inspect the stored shutter numerator/denominator pair, TIFF ICC tag type, and stock ExifTool validation with user configuration disabled. Warning decisions and explanations come from [the shared capture EXIF checks](../crates/foveonic/tests/common/capture_exif.rs). `--nocapture` displays the explanation generated from that code immediately beneath each reviewed warning. Ordinary synthetic tests cover rational bounds and reduction, standard-field precedence, malformed comments, Unicode byte order, fixed-size image identifiers, TIFF directory/value alignment, destination color declarations and exact decoded samples. Alignment checks force odd-length data and compressed-strip endpoints before inspecting directory links and offsets.

The default source directory is `.local/example-photographs`. Set `FOVEONIC_FIXTURE_DIR` to use another prepared collection. Normal workspace runs list these dependency-specific cases as ignored. The commands above explicitly run them. These metadata checks do not establish pixel-level crop/rotation correctness or full-image decoder interoperability. Existing numerical geometry and encoder tests provide separate evidence for those behaviors.

## Quick Look previews

The inventory's `quicklook_preview` group runs the [Quick Look library](../crates/foveonic-quicklook/AGENTS.md) on tracked originals. It checks a Merrill High preview's half-size extent, pixel layout and color space; that a preview follows the application's size and recipe choices for its own camera family only; upright thumbnails at two requested sizes; that DP0's differently framed JPEG is never used; and that a failed render falls back to the upright embedded image. It covers the Rust paths, not the Swift extensions or Quick Look itself. `cargo xtask bundle` reads back each ad-hoc signed extension's entitlements and fails unless they are exactly those in its source file, so packaging cannot lose the preview's read-only exception for the app's storage folder. The release's [Finder preview check](./releases.md#publish-manually) runs the packaged preview end to end. Build with `cargo xtask bundle`, open the app once so macOS registers both extensions, then look at X3F icons in Finder and press space on one. `qlmanage -t` does not use thumbnail extensions; ask `QLThumbnailGenerator` instead. The group also reads Spotlight's capture details through the library on a Merrill and a Quattro original. To test the packaged Spotlight importer, `mdimport -r <app>/Contents/Library/Spotlight/FoveonicSpotlight.mdimporter` loads it for a build outside `/Applications`, then `mdimport -t -d2 <file>` prints the attributes it returns. Finder shows the details only once the app's exported X3F declaration is active: install the app in `/Applications`, launch it once, re-index with `mdimport <files>` and restart Finder, which caches file types.
