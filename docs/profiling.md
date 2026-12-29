---
summary: "Capture native application behavior with shared Perfetto traces and compare explicit Off baselines, aggregate benchmarks and separate numerical checks."
kind: how-to
---

# Profiling

The [shared diagnostic requirements](./specs/performance-diagnostics.md) define native captures. The [processing profile requirements](./specs/profiling.md) also cover the aggregate reports used by existing scientific harnesses. Keep their output formats and measurement costs distinct.

| Mode | Shared native capture | Scheduling |
| --- | --- | --- |
| `off` | No optional trace | Normal baseline |
| `wall` | Host scopes, task flows, cache/I/O observations, delivery and resource counters | No profiling-only GPU waits |
| `gpu` | Wall observations plus supported device timestamp observations | Queries resolve after normal completion |

The GUI defaults to Off. Start a bounded capture from Settings → Diagnostics, or set `FOVEONIC_PROFILE=wall` or `gpu` for startup capture. Saving produces `trace.pftrace`, `manifest.json` and `summary.json` through the same SDK-backed Perfetto recorder for manual and scripted runs. Console output remains ordinary text. The implementation and limits of the original checks are recorded in the [diagnostics plan](../plans/archived/performance-diagnostics.md).

Headless examples use `--profile` or `--mode` and report JSON. GPU mode waits for the requested measurements. Native recording collects the same observations on normal device polls. Host intervals from independent runs have separate origins.

Match a launch by device clock, submission and dispatch index. Repeated calls to one kernel have distinct indices in a batch. A stage can further identify the work, such as a brightness or color solve. A missing duration means the work launched without usable timestamps. Check coverage before comparing costs. GPU intervals can overlap, so their sum measures accumulated pass time. Subtracting it from elapsed time cannot isolate CPU work.

## Check the cost of repeated edits

Use runs with recording off as the latency baseline. Measure from each change to the last requested photo, then record when the queue drains. Name the endpoint you observed, such as handoff to the GUI or draw encoding. During drags, also count how often each photo updates. Compare one, two, four and eight photos at Automatic and at a budget that makes the scheduler defer work. The maintained mixed-value drag uses at least two photos. Advanced Color Range uses one.

Use a separate capture to explain the timing. Count preparations, admission attempts and memory checks across the whole edit. Report the elapsed time for each kind of work alongside its count. A cheap check can run once per photo on every attempt. Keep waits separate and count each nested interval once. Native GPU profiling adds asynchronous timestamp submissions. Report those separately from the work of rendering the photos.

Alternate recorded and unrecorded runs to check how much the recorder changes timing and work. Check dispatches, submissions, retained bytes and how many photos advanced together. Pixel checks can also affect the next edit. For example, copying a texture through the renderer’s recycler can leave a different spare buffer behind. Verify pixels separately and check whether the same work ran before attributing a latency difference to a change.

## Shared build artifacts

When switching worktrees that share a Cargo target, ensure the selected crate inputs are newer than cached artifacts before building. Touch that checkout's crate source inputs without changing contents, or clean only the affected package if needed. Verify compilation used the intended checkout and that the expected named tests ran with a nonzero count. A zero-test filtered result is not validation. Copy each measured executable before another worktree builds, and retain its hash and the relevant source hashes. Shared dependency artifacts may remain in place.

## Completed full processing

Build with `cargo build --release -p foveonic --example profile_pipeline`. Use a new export directory:

```sh
target/release/examples/profile_pipeline INPUT.x3f .local/profile-method-a \
  --warm 5 --wb Sunlight --mode Standard --noise --profile wall \
  > .local/profile-method-a.jsonl
python3 scripts/profiling/summarize.py --input-kind benchmark-json .local/profile-method-a.jsonl
```

The runner shares the normal photographic option parser, so new algorithm controls should be added there once. Each iteration executes the complete selected final recipe from the decoded source, without an interactive retained boundary. Its first iteration is cold; warm repetitions are separate in the summary. GPU initialization is outside render intervals, and source file-cache state is uncontrolled. Choose enough repetitions for the actual comparison; one method/recipe per dataset is easiest to interpret.

Use `--capture-float OUTPUT NEW_FILE` to render a named floating image output after all timed iterations. The capture record includes source, settings, storage extent, color space, nominal linear white, active crop, rotation, data type and byte order. Raw samples use the recorded physical layout; apply the recorded view when comparing photographs. This separate render and readback are outside timing. The destination must not already exist.

Request `--profile gpu` for one additional synchronized diagnostic iteration after the ordinary warm repetitions. Its results remain in a separate mode group. Render and TIFF export have separate profiles/activity deltas. Optional `--goldens DIR` compares or creates full-float snapshots outside timed intervals; choose a distinct golden directory per intended recipe. Byte equality applies to output-equivalent optimizations, not to different denoisers or recovery methods. Evaluate photographic quality separately.

Each record's `activity` counts storage requests in `storage_bytes` and the part served from recycled storage in `reused_bytes`. Their difference is fresh buffer memory, which costs time to create. With a profile mode on, `profile.copies` lists every full copy a node made because it could not rewrite its input, with the stage, the bytes and the reason: `later-reader` (another node of the graph reads the input afterwards), `checkpoint` (the planner keeps it so edits can restart there), `requested` (the caller asked for it as an output), `cached` (the session cache holds it) or `unexplained`. A `later-reader` copy can often be removed by making the rewriting node the last reader. A `checkpoint` copy is a policy cost to weigh against faster edits. An `unexplained` copy means something holds storage the graph does not know about.

## Render runs from any revision

Use `pipeline_benchmark.py` to record a render run from any revision and compare two runs. A run is one revision's renderer executed over the render cases. It keeps each case's image fingerprint and warm render times, not the images. Supply reproducible cases from the [maintained input setup](./testing-coverage.md). The [comparable runs plan](../plans/comparable-runs.md) records the design and what remains.

```sh
python3 scripts/profiling/pipeline_benchmark.py record --revision v0.8.4 --directory .local/runs/before
python3 scripts/profiling/pipeline_benchmark.py record --revision worktree --directory .local/runs/after
python3 scripts/profiling/pipeline_benchmark.py compare .local/runs/before .local/runs/after \
  --output .local/runs/comparison.json
```

`--revision` takes a commit, tag or branch, or `worktree` for the working tree. A commit is exported to `.local/runs/builds/COMMIT` and built once. The current tool drives every revision's renderer, so both runs use the same cases. `--binary` records an already built renderer instead.

`compare` matches cases by name and requires that both asked for the same photograph, recipe, size and processing quality. Both runs must come from the same machine. It prints the cases whose pixels changed, with the share of samples that differ and the largest and mean difference, then the cases whose timing changed beyond the spread of their samples. A timing change counts when the two sets of samples do not overlap. To measure a pixel difference it renders the changed case again from both runs, so both renderers must still be present. `--fingerprints-only` skips that. Cases present in one run only are named. The delivered size is reported beside each case and may differ between runs.

Each invocation uses profiling Off. The declared warmup iterations are excluded from the reported distributions. Subsequent iterations are fresh graphs from the already-decoded source, not retained edits. Source loading and the first image's numerical readback remain separate from measured processing. The runner records per-case median and nearest-rank p95, actual settings and geometry, input hashes, measured executable identity and hardware. `--build-source-revision` adds a caller-declared label rather than attesting which sources produced the executable.

A case may declare either photographic CLI `options` or an inline `settings_snapshot` from a fixed workload. Snapshots preserve saved controls and request-owned analysis flags that the CLI does not expose. The runner writes an owned copy with the matrix-selected working scale and processing policy, then checks the actual serialized photographic settings. The maintained flower case uses this route rather than reading a mutable sidecar.

Without an explicit `--max-regression-percent`, timing remains observational and the command succeeds. Pixel changes are reported for review and do not fail the comparison.

The runner monitors known competing workloads through each owned renderer and uses the sampled memory guard described below. Each case records the renderer's [exact peak memory](#exact-peak-memory) and what it measures. `compare` reports a peak change only between runs that measured the same kind of peak, and the summary lists cases that changed by 10% or more. Successful full-float files are discarded after hashing by default. Use `--retain-floats` for numerical or crop investigations. Failed or contended evidence is retained. Compact reports can accompany release baselines, while raw records and large images remain separate artifacts.

Use `pipeline_benchmark.py export REPORT.json --output NEW_BASELINE.json` to retain the same validated comparison schema without local source, executable or float-artifact paths. Keep release observations under `scripts/profiling/baselines/VERSION/HARDWARE/` and retain raw evidence separately. Export keeps source and executable hashes, actual settings, geometry, hardware and timing samples, plus the full source-report hash. It does not approve a latency target or promote candidate output expectations.

Retained-edit measurements use the existing checkpoint probe. Native and multi-photo behavior use the native scenario reports and their separate [Off comparison](#compare-controlled-off-baselines). A fresh-processing matrix alone does not establish complete release workflow coverage.

To check only that whole renders stay byte-identical, while other work uses the machine, compare two revisions' floating samples and exported TIFFs with `render_fingerprints.py`. It records no timing. Resolve `RENDER_CASES.json` and `FINGERPRINT_CASES.json`, whose edited and monochrome variants cover one original per family and Merrill Medium, with `prepare_inputs.py`. Each renderer is built from its revision, or from the working tree with `worktree`, by the same build as `pipeline_benchmark.py`. The report records each renderer's source revision and binary hash and each original's hash, and the run fails on any difference or render error:

```sh
python3 scripts/profiling/render_fingerprints.py --cases RENDER_CASES.json \
  --cases FINGERPRINT_CASES.json --directory .local/fingerprints before=REVISION after=worktree
```

## Native-detail transitions

Compare detail-first refinement with direct Full from equivalent Merrill or Quattro Fast sessions:

```sh
cargo run --offline --release -p foveonic --example profile_smart_preview -- \
  INPUT.x3f .local/smart-transitions.json
```

The report destination must be new. Use `--region-first exposure --fractions 0.25,0.5 --repeats 3` for bounded regional comparisons. Add `--direct-only -- --tone-method universal --base-response natural` to measure a Fast-to-Full transition with Adaptive; regional Adaptive is unsupported. Render options after `--` override the camera settings used by every route. Each trial records epoch-millisecond bounds for its whole route, including the prior image and any verification, while reported durations use a monotonic clock. These bounds conservatively identify potential workload overlap.

For a separate instrumented region-first edit, add `--diagnostic wall` or `--diagnostic gpu` with `--region-first exposure` or `noise`. The first fraction selects the diagnostic viewport. `--diagnostic-only wall` or `gpu` skips the Off timing pairs. Pass `-- --merrill-banding-method directional` to select the Merrill directional method with its default row and column controls. The prior image uses Off. Diagnostic durations are not comparison timings. Node records distinguish required and available cached outputs, requested execution, published outputs, and one half-open range `gpu_start..gpu_end` into the profile’s GPU observations. An empty range carries no timing information. Check the dispatch count to distinguish a skipped node from missing observations. Host durations exclude recipe preparation, cache storage and submission-window waits.

For a separate Full-to-Full warm edit, use `--full-edit exposure --diagnostic-only wall` or `gpu`. The available edits are exposure and noise. The initial Full image runs with Off, followed by the instrumented Full edit in the same session. This does not cover every control invalidation.

A Full-to-Full exposure sequence can be measured with`profile_smart_preview INPUT.x3f REPORT.json --full-edit exposure --benchmark-off --repeats 8 --diagnostic wall -- --noise`. It primes a Full session, retains each previous image and texture through the next completed render, alternates +0.5 and original exposure, and excludes two warmup edits. The Off-mode runs report completed engine/view times. The optional Wall diagnostic runs separately in a newly primed session and records preparation spans; its durations are not Off-mode baselines. Source decoding and GPU initialization are outside both timings.

The default command uses Sunlight/Standard with camera-default controls and a central 992×1002 native-pixel detail tile. It excludes source decoding and GPU initialization. Each route starts from its own completed Fast overview. Five measured pairs follow one warmup pair, with alternating route order. Completed processing and display-texture preparation use profiling Off and retain the overview/detail textures as the GUI does. Separate GPU diagnostic runs contain stage timings and transfer/activity counters. Compare the first detail, direct Full, and additional Full continuation independently. Add the two progressive durations to measure when the whole image becomes Full. These are engine-to-ready measurements, not input-to-screen latency. Stored camera adjustments and different viewport sizes can change native app costs.

## Resource overlap

`profile_noise_resources` compares stateless processing (`async`) with a fresh editor-style session (`staged`). `switch` alternates cases using a fresh session per photograph. Each case in the JSON array is a replay request, as `profile_pipeline` records it: `source`, a named `output` and the complete `settings_snapshot`, with an optional `label` and `expected_grid`. Naming an earlier output measures a processing prefix separately. With an expected grid, the measured output must match its processing quality, working scale, region and extents. Source decoding and device setup precede measurement. Every interval ends with GPU completion. Settled memory sampling uses explicit holds after setup, completed processing, image/session release, source release and engine release.

```sh
cargo build --offline --release -p foveonic --example profile_noise_resources
target/release/examples/profile_noise_resources \
  CASES.json async off 6 0 .local/resource-times.jsonl
python3 scripts/profiling/resources.py \
  --binary target/release/examples/profile_noise_resources \
  --cases CASES.json --directory .local/resource-memory --route async --repeats 3
```

The macOS recorder starts only its own headless process, preserves raw `vmmap` snapshots, and samples outside render intervals. Run it separately from acceptance timings, builds and other measured renders. Peak physical footprint includes driver resources. The allocation window limits queued allocation traffic, not resident memory. Fresh sessions retain checkpoints while stateless renders do not, so compare completed and released states separately. The switch route loads all sources before measurement and does not emulate retaining the previous displayed photo during a transition.

## Trace GPU buffer lifetimes

Run one GPU library test at a time with the test trace set to `buffers`. For example, with the [tracked originals](./specs/performance-diagnostics.md#reproducible-test-inputs) available, run

```sh
FOVEONIC_GPU_TEST_TRACE=buffers cargo test --offline -p foveonic --lib \
  channel_noise_forwards_the_source_and_preserves_either_cached_output \
  -- --ignored --nocapture --test-threads=1 > .local/gpu-test.log 2>&1 &&
  sed -n 's/^.*phase=buffers //p' .local/gpu-test.log
```

For a synthetic Merrill case, substitute `reduced_local_and_global_bases_keep_filters_restore_and_transposed_seed`. For the edge-only branch, run `reconstruction_inspection_is_selective_and_retains_signed_detail` with the originals. Check the log for the test count and any failures. This option only affects library tests. The existing value `1` keeps the short device startup trace.

Read each ID as `allocation.write_generation`. A new write guard advances the generation on the same allocation. Count its capacity once. Follow one test thread in host order.

- `BEGIN` and `END` delimit successful graph node runs. A failed run can lack an end marker. `INPUT` and `RETURN` identify incoming and newly published ports. Direct kernel tests can run outside those boundaries.
- `ALLOC` and `INPUT` give the ID, requested bytes, capacity in bytes and label. `REUSE` reports a spare taken for the following allocation and whether it needs clearing. A recycled buffer gets a new logical ID.
- `DISPATCH` lists binding slots and guards. A writer (`w`) may also read or update only part of the buffer. A reader (`r`) can be unused on a shader branch. `BATCH` covers the combined bindings of a Color Field submission. `COPY` lists source, destination and total bytes. `READBACK` identifies a buffer read by the host.
- `RELEASE` marks the last host guard dropping. GPU work can still be in flight and the recycler may keep the storage.

For an independent review, give the reviewer a complete interval and this key. Ask which allocations overlap later work, which have another use and where the evidence is incomplete. Check candidates against the caller, shader and cache owners. Compare the same requests before and after, including subsequent renders. Measure latency and process peaks separately with tracing off.

## GPU memory by owner

Every GPU resource the engine creates is charged to an owner: the node, or the declared output of a node, that asked for it, or a fixed owner outside the nodes such as spare storage, upload staging, readback or the display. Bytes an owner lets go stay counted to it as in flight until the GPU work that used them retires. This includes storage handed to spare, and an upload's staging until the submission that carries its copy retires. A copy flushed by a submission the engine does not track, such as the GUI's own, stays counted until the engine's next submission or wait, so staging can read high. The device's own numbers come from the backend: device-local size, the driver's budget and this process's usage on Vulkan and DX12, and the recommended working set and current allocation on Metal. A number the backend does not report is `null`.

- Traces carry `gpu_memory.held_bytes`, `gpu_memory.in_flight_bytes`, `gpu_memory.untracked_bytes` and the three `gpu_memory.device_*` counters after each executed node.
- A profiled graph run records `gpu_memory` in its profile JSON. For each owner it gives held and in-flight bytes, its peak, and what it had when all owners together peaked. It also gives the device numbers at the end.
- `untracked_bytes` is the device's usage less the engine's held and in-flight bytes: what the engine cannot see, such as the GUI's and egui's textures, wgpu's own resources and driver padding. On Vulkan and DX12 the usage covers device-local memory only, while the engine also counts host-visible staging and readback, so the gap can read low there. Their usage also counts whole allocator blocks, up to 256 MiB on DX12, so free space inside reserved blocks reads as untracked.
- `FOVEONIC_GPU_MEMORY_LOG=PATH` appends the same report as one JSON line per graph run, with its graph identity, targets and Unix times in milliseconds when it started and ended, without enabling profiling. It works in tests and the app. For a render admission estimated, the line also carries the estimate: the graph's estimated peak with tile headroom, the delivered view admission adds to it, the largest node input extent in megapixels, and for each node that runs its kind, its `basis` (`audited` for a declaration or audited formula, `generic` for a fallback), its output, temporary and released bytes, and the megapixels of the input extent it was sized from.
- The report's `opened_bytes` is what all owners held when the graph started. Its peak less that is what the run added, with any work beside it.

Owners are device-wide, so concurrent graph runs share a report. A node owner is one run of a node, and the report gives each node kind together: held and in-flight bytes summed over its runs, and its largest run's peak. The memory log's line also lists each node run of the graph under `runs`, with its node index, kind, the storage it returned as outputs and the scratch it held beyond them at its peak. Those are the run's own, whatever ran beside it. The GUI's own textures are counted only within the untracked figure.

## Manual native capture

Coordinate GPU work and pointer focus with the owner first. In Settings → Diagnostics, choose whether to include available GPU timestamps, press Start, reproduce the interaction and optionally add a named Mark. Press Stop and save… and choose a parent folder. The app stays open while the bounded capture is saved in a unique child folder. `FOVEONIC_DIAGNOSTICS_DIR` can select that parent folder for a controlled launch. An active or starting capture also saves on orderly application exit. Without a configured parent, exit saves under the platform temporary directory in `foveonic-captures/`. Closing during an already-requested save waits for its completion.

Before each app launch, the maintained launchers check actual executables for another Foveonic instance, compiler/build or measured workload. An existing app from another checkout also blocks the run. Resolve the competing work before retrying. The workload monitor continues through the owned app's lifetime. Any observed competing workload marks timing invalid separately from behavioral correctness. `--no-monitor` on the scenario runner also marks timing invalid, rather than treating an unchecked run as uncontended. While a native check or scenario runs, the app discards pointer and keyboard input from the operating system before adding the check's scripted input, so a hand on the mouse or keyboard cannot change a trial. Manual runs through `native.py` have no check and keep system input.

The maintained native launcher supplies isolated preferences, build/input identities and workload observations. It uses the app's capture controller and does not record a second event stream:

```sh
python3 scripts/profiling/native.py record \
  --binary target/release/Foveonic.app/Contents/MacOS/foveonic-gui \
  --fixture INPUT.x3f --directory .local/native-method-a --mode wall \
  --trace-processor PATH_TO_LOCAL_TRACE_PROCESSOR
```

The controlled launcher uses a unique `record-…` temporary cache namespace by default and records it in `launch.json`. Use `--cache-namespace NAME` for explicit reuse of one validated component. It does not use or clear the owner's normal cache. Starting a capture inside an ordinary running app keeps that app's existing cache unchanged.

Use the app's Stop and save… action to save while continuing to work, or close the recorded app normally to save on exit. The launcher keeps `launch.json`, raw `stdout.txt` and `stderr.txt`, and shared captures under `captures/`. It stops only its own app and monitor. Ctrl-C terminates that owned app and preserves partial artifacts. Forced termination cannot turn an unsaved recording into a complete capture. The source fingerprint describes checkout inputs at launch, not proof of the loaded binary. Capture manifests distinguish an on-disk executable hash from loaded-image attestation.

Set up the source, controls, window geometry, navigator/scopes and view scale. Supply actual screen coordinates for a physical macOS pointer drag:

```sh
python3 scripts/profiling/native.py drag --directory .local/native-method-a \
  --start 1414 --end 1532 --y 805 --steps 61 --seconds 2 --label detail-up
```

Coordinates are illustrative. External `pointer.jsonl` records dispatch evidence on its own clock. They are not merged into the trace as precise screen-presentation timestamps. Keep warm-up actions separate from measured ones. Memory sampling such as `vmmap -summary PID` belongs after timed interactions and settlement. The workload monitor detects known commands, not every competing GPU workload.

## Scripted native scenarios

The runner extends the existing opt-in native smoke driver. It launches the actual app and uses existing browser commands, edit descriptors and egui pointer dispatch. Each step labels `direct-command` versus `input-dispatch` coverage. These are not physical mouse tests. Native runs support one through eight photographs in Quality or Speed. Both modes choose working resolution from physical display demand. The transition journey checks both modes through zoom, selection, framing and Before viewing. Native detail retains the selected processing policy.

Supply an existing `profile_editing` case array containing `source` and optional serialized `settings`, or repeat `--source INPUT.x3f` for camera defaults:

```sh
python3 scripts/profiling/scenarios.py \
  --binary target/release/Foveonic.app/Contents/MacOS/foveonic-gui \
  --cases CASES.json --directory .local/native-warm-edit \
  --scenario warm-edit --count 8 --quality quality --mode wall \
  --trials 3 --repeats 5 --trace-processor PATH_TO_LOCAL_TRACE_PROCESSOR
```

The destination must be new. Inputs are hard-linked into each owned trial folder so recipes can be staged without modifying caller sidecars or copying RAW payloads. Source and destination must support hard links. The manifest records the selected inputs, recipes, hashes, hardware, quality, cache setup and automation coverage.

On macOS, add `--max-memory-mb 5120` to stop an owned app or renderer above an explicit sampled physical-footprint threshold. The scenario, render-matrix, behavioral and acceptance runners support this option, including fresh-image replay children. The guard records samples and preserves output when it stops the child. It samples every 100 ms, so the threshold is not a guaranteed peak ceiling and does not account for every graphics-driver allocation. A stopped run remains incomplete. Keep this separate from the app's retained-cache budget.

For an original X3F, `source.original` separates file opening, metadata access, allocation and payload reading. `source.read.complete` reports actual bytes and read time. `decode.source` includes section parsing, sensor decoding, and camera-metadata decompression and parsing. In plane-compressed formats, `decode.sensor.planes` shows elapsed time for all sensor planes. `decode.plane.top`, `decode.plane.middle` and `decode.plane.bottom` record their stored index, dimensions, sample count, compressed bytes and format. Storage order is bottom, middle, top. Every plane decodes as one or more fragments, each in four lockstep lanes. `decode.plane.fragment` records each fragment's plane index, fragment index and bit count. After the fragments, the plane scope contains `decode.plane.join`, which joins them and finds each row's starting pair. A second plane scope on the file's thread then holds `decode.plane.reconstruct`, whose row sums appear as `decode.rows` slices on the workers, one plane after another. A plane that cannot split, or whose fragments do not join, shows serial allocation and sample decoding in its first scope instead. A plane whose row sums leave the code range is decoded serially in the second scope. Packed type-4 metadata uses the same fragments, recorded as plane 0 under `decode.camf.plane` within `decode.camf.decompress`. Fused lookups are prepared once per sensor table. For split type-5 metadata, `decode.camf.fragment` records each worker interval. `decode.camf.decompress` includes verification and the byte carry adjustment. Use the elapsed parent scope when worker intervals overlap. Classic format 6 decodes interleaved layers by independent row groups, four rows at a time in lockstep, shown as `decode.sensor.rows` and `decode.rows`, rather than separate planes. The scope hierarchy report retains recorded attributes as well as task context so sizes can be compared alongside times.

| Scenario | Measured actions after setup |
| --- | --- |
| `initial` | Select the declared group with processing state reset and disk state as found in the isolated namespace |
| `warm-disk` | Select the group after its cached capture details and previews are ready, with processing state reset |
| `warm-edit` | Initial selection followed by repeated relative exposure edits |
| `cached-switch` | Cached selection changes, removal and re-addition around a pending edit |
| `rapid-supersession` | Repeated edits without waiting for each intermediate result |
| `memory-pressure` | Apply the existing memory-cache preference, then repeat unique exposure edits |
| `slider-drag` | Drive a real multi-photo slider through repeated pointer movements, inspect the painted readout and geometry, and wait for the final edited photographs |
| `selection-journey` | Edit, retarget, remove and re-add viewport targets while a computed image is held at delivery, then check unchanged selection reuse |
| `selection-pressure` | Run the selection journey, lower the memory budget, prove an inactive processing entry was evicted, then edit it and check rebuilding |
| `background-edit` | Start a frozen TIFF import through the actual batch worker, edit while it is active, settle foreground results, then separately await batch completion |
| `cache-workflow` | Fit two to eight photos with automatic resolution, zoom one or more to 200%, edit them all and return to Fit, measuring visible delivery separately from background Whole settlement |
| `zoom-pan` | Zoom every photo to 200% from Fit, drag the first twelve times with a one-second look after each, then back in one continuous 60-frame drag, and return to Fit. Each move records how long until native detail covers the view, whether a new patch or the background full-size image covered it, and the retained memory |
| `loupe-pan` | The same moves with the loupe held over the first photo at Fit, then released |

`--rapid-edits`, `--pressure-mib`, `--repeats`, `--step-timeout` and `--timeout` control these existing actions. A single active image and device are set up before capture. Input hashing warms the OS filesystem cache, so `initial` does not claim a cold storage device. Warm disk means ready cached capture details and previews; photos still decode from their originals. Actual payload reads establish which work ran.

Each run uses a unique `FOVEONIC_DIAGNOSTICS_CACHE_NAMESPACE` by default, isolated from the owner's normal temporary cache. `--cache-namespace NAME` explicitly reuses a validated single-component namespace for controlled trials. The runner does not clear the global cache. A new staged source path may still require a new entry, so interpret reuse from the recorded identity and reads rather than the namespace name alone.

Each trial saves the same shared capture files as manual recording, plus `evidence/scenario-result.json` and raw console output. The parent `regression.json` aggregates matched trial results. Use a separate new directory with `--mode off` for the baseline. Off results contain elapsed group measurements without a trace. Keep these results distinct from Wall/GPU attribution. Fresh numerical equality is not inferred from native frame/settings checks. Associate the same fixture/recipe manifest with a separate headless cached-versus-fresh verification outside timing.

Each native trial also writes `evidence/test-result.json`. Headless render-matrix cases write the same result shape to `<case>.test-result.json`, and both aggregate reports embed it as `test_result`. It identifies processing quality separately from numeric resolution, along with the driver, scenario, binary hash, GPU adapter, original source hash, observed processing family and artifact scale.

Application checks compute expected sampling independently from drawn image bounds, native extent and display density. Quality permits at most 1.1 physical display pixels per working sample, while Speed permits 1.2. Same-policy completed finer images remain sufficient. Missing geometry, mode, family or scale evidence is incomplete. Headless fixed-resolution probes require their exact numeric grid, including Classic's divisor-four smallest grid and Merrill/Quattro's divisor-eight grid. An application fixture staged under another filename is mapped back to its declared original source and hash.

The scale assertion verifies each artifact's reported scale; it does not independently measure image dimensions. The optional image assertion below compares complete floating storage and its geometry. The app scenario still owns its interaction and final-state checks. Neither assertion establishes physical input or screen-presentation coverage.

For a two-through-eight-photo slider gesture, add `--compare-images PATH_TO_PROFILE_PIPELINE` to `slider-drag`:

```sh
python3 scripts/profiling/scenarios.py \
  --binary target/release/foveonic-gui --cases CASES.json \
  --directory .local/slider-images --scenario slider-drag \
  --quality quality --mode off --trials 1 --background \
  --compare-images target/release/examples/profile_pipeline
```

Supply an explicit value for the selected numeric control in every starting recipe. Exposure also requires `exposure_auto: false`. The check verifies those initial values and checks the gesture's edit from pointer movement, separately from the rendered output. After all measured actions and any trace save, the existing image worker reads each settled frame's floating samples to `evidence/image-NN.f32`; the UI polls completion. After the app exits, the runner independently processes those sources with the exact verified settings. Diagnostic settings snapshots retain working scale, analysis tuning and other transient fields omitted from photo sidecars. The headless example accepts these through `--settings-snapshot FILE`, which cannot be combined with photographic or scale overrides.

The shared `image_samples` assertion checks every byte, complete buffer length, storage layout, color space, nominal white and view geometry. Results preserve both image paths and hashes, geometry differences and the first differing byte. A stale frame identity, missing capture or effective value that differs from the checked edit fails the trial. The runner checks GPU adapter names and records both binary hashes. Use binaries built from the same sources; exact floating results are not portable across GPU backends. Readback and fresh verification are outside interaction timing. Image comparison also supports the declared editing journeys.

### Exact peak memory

Every scenario trial records the app's whole-process peak, `process_peak`, as the kernel reports it when the app exits. No sample can miss it. Each host measures a different kind of memory, and the record names it, so compare peaks only within one host:

| Host | Peak | What it measures |
|---|---|---|
| macOS | `proc_pid_rusage` `RUSAGE_INFO_V4` `ri_lifetime_max_phys_footprint` | Largest physical footprint over the process's life, GPU allocations on Apple silicon included |
| Windows | `GetProcessMemoryInfo` `PeakPagefileUsage`, with `PeakWorkingSetSize` beside it | Largest commit charge, and largest working set |
| Linux | `VmHWM`, read through `wait4` at exit | Largest resident set, with any children the app reaped |

Discrete GPU memory is not in any of these. The render-run recorder and the [build comparison](#compare-two-builds) use the same peak.

### Memory per step

`--memory-report` with `--mode wall` logs every graph run's GPU memory to `gpu-memory.jsonl` in the trial and adds `memory` to the trial's result. It places each graph run in the step it completed in, through the trace's `graph.complete` events. For each step and for the whole run it reports:

- graphs: the largest bytes a run added beside the largest estimate, and the spread of added over estimated bytes;
- nodes, by kind, from graphs that ran alone: a window is device-wide, so a run in an overlapping graph can set a kind's peak, and graphs whose runs overlapped are only counted. Each kind comes from the graph with its largest estimate, both sides from that graph: the estimate and its basis, the largest run's peak, its scratch and its outputs until it returned them, and its outputs' peak, each with what it held at the overall peak, and estimate and run peak per megapixel of the node's input. Preparation graphs have no estimate, so their nodes have no megapixels;
- held memory: the peak and settled `memory.retained_bytes`, `memory.cpu_bytes` and `memory.gpu_bytes`, the engine's GPU total and the device's own usage and untracked figures;
- admission: each time a job was put back for lack of memory (`memory.admission_deferred`, `running` when a job already running no longer fit), jobs admitted after waiting and their wait (`memory.admitted_after_wait`), waits for released memory to retire (`memory.wait_for_released`), cache released to admit a job with its bytes by side and the photos it evicted, though not the cached images it dropped (`memory.released_for_admission`, only when something was released), runs out of GPU memory and whether they retried (`memory.out_of_gpu_memory`), and jobs run alone over the limit;
- churn: a photo or checkpoint admitted again after the scenario released it, matched by `cache.processing.evicted` and `cache.processing.entry_inserted`, or by a checkpoint's cache, role and generation. Only checkpoints carry their size.
- why jobs waited: each deferral records what the target lacked on each side and how far the device would go past the GPU limit, with the estimates and the device's usage and limit. The report counts deferrals by what blocked them (`deferred_by`: the target, the GPU limit, both, or a job without an estimate), gives the 90th-percentile wait, and for jobs admitted after waiting, their graphs' estimates beside what those graphs then added (`waited_jobs`);
- spare storage freed, by reason (`memory.spare_released`): too large to keep, over the spare limit or the running jobs' high-water mark, the target, a release to admit a job, running out of GPU memory, or no photo open;
- allocations: storage created fresh, with the host time of each creation, beside storage served from spare, and uploads, from the `gpu.storage` and `gpu.upload` scopes. GPU-side zeroing of fresh storage is not in these times;
- concurrency: the `render.admitted_jobs` counter's largest value, and its time-weighted mean over the step and while any job ran.

Settled held memory is the counter's last sample within the step, so a counter that did not change during the step has none.

The whole run also splits the process peak: the device's GPU usage peak, the counted system-memory peak, and what is left uncounted. On unified memory the GPU usage is part of the process peak. Beside a discrete GPU it is not. The component peaks can fall at different moments, so the uncounted figure is a lower bound. A graph's added bytes include anything running beside it. Its window opens and closes with the graph, so the delivered view, created after the graph, is in neither the estimate compared nor the actual.

### Cache workflow measurements

`cache-workflow` requires two to eight declared manual exposures. It starts after the ordinary initial selection at the configured processing mode. Automatic Fit sizing inherits that processing state. Shared edits apply offsets of +0.125, +0.25, +0.125 and +0.375 from each starting exposure. The test independently checks those edits, per-photo identity, rendition, demanded scale and native visible coverage. It uses direct application commands without delivery holds or timed image readbacks.

The default `--native-photo-count 1` zooms the first photo. Larger counts zoom that many photos to 200%, up to all of them, and test several Native working photos. One and two zoomed photos keep the action names `zoom-a-200` and `zoom-both-200` so earlier baselines stay comparable; larger counts use `zoom-N-200`. The declared count is checked independently against app evidence and included in workload matching. Per-photo Whole observations in this workflow occur at group settlement; use Whole admission rows for individual delivery timing.

```sh
python3 scripts/profiling/scenarios.py \
  --binary target/release/foveonic-gui --cases REGIONAL_CASES.json \
  --directory .local/cache-workflow-2g --scenario cache-workflow \
  --count 2 --quality quality --mode off --trials 3 --background \
  --folder-mode browse --memory-cache-bytes 2147483648 --disk-cache-bytes 0 \
  --compare-images target/release/examples/profile_pipeline
```

Resolve `REGIONAL_CASES.json` from the tracked `regional_cases` recipes through `prepare_inputs.py`. Repeat with 4294967296 bytes for 4 GB, and with an enabled disk budget for coverage with cached capture details and previews. Verify actual original reads in separate Wall captures. Use new output directories and `--mode wall --trace-processor PATH_TO_LOCAL_TRACE_PROCESSOR` for attribution. Existing cache namespace isolation applies.

With a trace (`--mode wall` or `gpu`), the `cache_workflow_retention` assertion fails if a warm edit (the second through fourth exposure changes) loads a native photo's file again or evicts a working photo. The multi-photo zoom case is six photos, all zoomed, at a 6 GB target: `--count 6 --native-photo-count 6 --memory-cache-bytes 6442450944`.

Each trial's `cache_workflow` report separates per-photo first-current admissions from later retained-frame observations, foreground group completion and polled Whole settlement. Returning to Fit ends measurement. The run keeps the declared processing quality throughout, and every measured frame must report it. The aggregate action duration is deliberately absent because it would include unrelated work. The Off comparison tool uses the workflow's individual milestones instead.

Wall reports associate worker `memory.snapshot` trim pairs with current action windows and newly admitted task/revision identities. They also report cache events, native-source decisions, payload reads and dispatch encoding. A source read belongs to its completion timestamp, so it may have started in an earlier action. Unattributed snapshots remain in the trace analysis. Per-image backing/texture sizes describe references that can alias other owners; only the global inventory deduplicates them. These logical boundary snapshots do not measure transient peaks, driver residency or whole-process footprint. No memory-usage UI is required.

### Coordination journeys

Traced `warm-edit`, `cached-switch`, `rapid-supersession` and `source-loading` correctness runs first perform a separate `prepare-demand-grid` exposure edit of +0.125 EV after initial selection. This primes the requested processing grids when compatible finer images were reused during layout. Preparation records actual acquisition and dispatch work. Its original reads are diagnostic, since photos decode from their originals whether or not the disk cache is on. Subsequent switches and edits retain their zero-read assertions, and unchanged switches retain their texture-identity and zero-dispatch checks. The switch baseline records the prepared images. Source-loading prepares the ready photo before holding the other photo's acquisition, and its independent exposure model includes the setup delta. Off latency runs preserve their natural first-edit sequence, including any first-use grid acquisition. Primed correctness captures therefore describe warm reuse and cannot attribute Off's first-use cost. Workload keys retain each variant's actual step sequence and geometry.

Supply two through eight photographs with explicit manual starting exposures between -3.625 and 3.625 EV. Both selection journeys first run a separate `prepare-demand-grid` edit of +0.125 EV to settle the requested working grid. This setup decodes from the originals and reports its original reads as diagnostics. Subsequent journey reuse checks remain strict. Expected exposures include the declared setup delta and are checked against the starting recipes independently. `selection-journey` uses a small independent Rust model to check each photo's exposure after edits to changing subsets. It holds one computed image at the delivery boundary while real egui clicks change the editing selection, then releases it and waits for all latest results. The hold is released on scenario failure. Once a preview matches the current exposure, it must not revert to a prior exposure unless another edit changes the desired value. Final image verification uses the same fresh-processing path as `slider-drag`.

The hold is intentional harness work, recorded as `scenario.delivery_pause`. These step durations can compare the same controlled journey across builds but do not measure natural rendering throughput. The simpler `warm-edit` scenario remains the appropriate ordinary editing baseline.

For pressure coverage, select a budget small enough to evict inactive processing state for the supplied fixture set. The driver records actual retained-source snapshots before and after changing the budget. `evicted-edit` requires its target to be present before, absent after, and to execute photographic work when edited. Failure to observe eviction fails the case rather than claiming pressure coverage. Rebuilding decodes the original. Reuse checks independently require zero target RAW payload reads and zero photographic dispatches. Unrelated background work is reported separately.

```sh
python3 scripts/profiling/scenarios.py \
  --binary target/release/foveonic-gui --cases MULTI_CASES.json \
  --directory .local/selection-pressure --scenario selection-pressure \
  --quality quality --mode wall --trials 1 --background \
  --disk-cache-bytes 0 --pressure-mib 64 \
  --trace-processor PATH_TO_LOCAL_TRACE_PROCESSOR \
  --compare-images target/release/examples/profile_pipeline
```

`background-edit` uses the existing Import worker to copy and render the first selected photograph into the trial's owned `background-output` directory. It observes a running batch that has begun executing before submitting the foreground exposure edit. UI samples record overlap with pending foreground work. A traced run additionally requires the edit marker to fall inside an actual `batch.photo` scope. The `background-finish` step waits for successful export completion after foreground settlement. This tests active background work independently of the `--background` option, which controls window placement.

Native results retain UI update timestamps during measured actions. `ui_latency` reports the maximum and nearest-rank p95 update gaps, including action transitions. `--max-ui-gap-ms N` optionally checks a caller-selected maximum. Missing samples remain incomplete. These gaps describe UI update cadence under the scenario's 20 ms repaint request, not physical input response or screen scanout. They exclude initial setup and image readback. Window size, viewport size, pixel density and per-step geometry are part of the matched workload key. Reports without complete geometry cannot establish valid latency comparisons.

### Behavioral slider checks

For `slider-drag`, supply two or more staged recipes with different starting values by default. Use `--initial-values equal` for one photo or for matching values across several photos. Select a control with its setting JSON pointer and its editing section, and select a theme with `--theme`. For example, with a two-photo case array whose exposure settings differ:

```sh
python3 scripts/profiling/scenarios.py \
  --binary target/release/foveonic-gui --cases CASES.json \
  --directory .local/slider-exposure --scenario slider-drag \
  --control-pointer /exposure --editing-section Tone --quality quality --mode off --trials 1
```

The input is dispatched through the real widget. Use `--drag-pattern scrub` for a back-and-forth gesture instead of the default forward drag. The driver moves the requested section into view and scrolls to an offscreen control before dragging; this setup is programmatic navigation, not a physical pointer test. `evidence/slider-drag.json` records the exact gesture, per-frame painted text and bounds, settings, frame times, render task identities and the controls the app drew. The check independently verifies relative changes, repeated movement, readout formatting and stable geometry before checking the delivered final settings. A missing, disabled or unreachable control fails explicitly and records the observed controls. A failure also requests a screenshot. Off timings for this case include the opt-in widget observer and scripted gesture, so compare them only to matched runs with the same observation enabled. A Wall run records the same work with Perfetto; it is not an Off latency baseline.

`--repeats N` runs N drags in one launch; the default is one. Each drag is its own step and waits until every photo shows its final value. Even-numbered drags mirror the gesture from the same handle, so the values return to about where they started and drags 1, 3 and 5 repeat approximately the same work. The first drag's evidence stays in `evidence/slider-drag.json`, and drag N is in `evidence/slider-drag-N.json`. Image comparison checks a single drag. Value travel is counted from the press, because the frames before it record wherever the real cursor was.

Each trial in `regression.json` has a `slider_drags` row per drag. It reports per-photo image update gaps (mean, p50, p90, p99, max), updates per photo, rounds, gesture frame intervals (p50, p99, max, the interval count and long frames), input-to-update latency (mean, p50, p90, max) and the time from release to the last update (p50, max). Update gaps are measured at UI frame resolution, so p50 moves in whole frames. The mean separates smaller changes.

The update window runs from the first frame that reports a busy worker through one frame after the last busy frame. Fast updates can fall outside it. To check the full count, start with the last frame before the press and follow each photo’s rendered task through the settled frame in the raw evidence. A photo updates when its shown render task changes, and consecutive deliveries that show the same change from the starting value count as one round. These times describe UI frames. Presentation can happen later.

Gesture frame intervals run from the press to the release, which is what a person feels while dragging. Every gesture frame carries scripted input and requests an immediate repaint, so the harness's idle repaint interval cannot lengthen them. Before the press and after the release, the app repaints on the harness’s 20 ms tick or on a delivery. The gesture measure excludes these idle intervals (builds on egui 0.32 repainted at every refresh while idle, so counting idle frames favoured them). A long frame took over 1.5 times the drag's median gesture interval. Input-to-update latency runs from the frame on which a photo's setting took a value to the first frame that shows a render of that value. A scrub that returns to a value is matched to its latest entry, so for scrubs the latency is a lower bound.

To pool several runs, run `python3 scripts/profiling/interaction_latency.py RUN_DIRECTORY...`. It prints one line per directory from every `evidence/slider-drag*.json` below it, counting long frames per drag. Compare the first drag with later ones before treating a single drag as representative. One drag gives too few gaps for a meaningful p99, which is then its maximum, so compare means or gaps pooled over at least five drags. Recording changed the number of rounds by about 20% in one earlier run. [Check the cost of recording](#check-the-cost-of-repeated-edits) on the workload you measure. Slider-drag runs recorded before drags followed `--repeats` carry `repeats: 5` in their workload key although they ran one drag, so they do not match newer single-drag runs.

Run a declared matrix using the maintained 90 numeric control cases and an owner-supplied fixture file:

```sh
python3 scripts/profiling/behavioral.py \
  --binary target/release/foveonic-gui --fixtures FIXTURES.json \
  --cases scripts/profiling/slider_cases.json --directory .local/slider-matrix \
  --compare-images target/release/examples/profile_pipeline \
  --family merrill --case exposure-mixed --theme dark
```

The matrix runs one app for each fixture, theme and processing quality. Each case still opens its own staged inputs and is checked against fresh renders. Reuse needs Off mode and `--compare-images`. Pass `--clean-start` to launch the app for each case instead, for example for a Wall run. Reused-session timings are invalid for latency comparisons. Only checks that depend on how the app starts or stops need a clean start; [acceptance coverage](testing-coverage.md) lists them and describes how a failed group's cases are rerun alone.

Repeat `--family`, `--fixture`, `--case` or `--theme` to select more than one value. `--list` prints the selected runs without starting the app. Use an explicit `--full` for every declared combination, such as before a release; an unfiltered run is otherwise rejected. Select relevant cases for ordinary changes. Unknown or inapplicable selections fail rather than silently passing.

The fixture file is an array such as `[{"name":"merrill-pair","family":"merrill","raw_size":"high","sources":["FIRST.x3f","SECOND.x3f"]}]`. Each fixture contains two through eight distinct source paths and each case provides a recipe for each selected photo. Camera families are `classic`, `merrill`, `quattro` and `tiger`. A fixture may describe a different RAW size in `raw_size`. The case file selects pointers, sections, optional applicable families and themes, per-photo settings, and `processing_qualities` containing `quality` and/or `speed`. The maintained cases run both modes. Each mode has separate outputs and coverage. Inputs and sidecars are staged into owned trial folders. `--compare-images PATH_TO_PROFILE_PIPELINE` compares settled slider results with fresh processing. The matrix disables its decoded disk cache by default to avoid accumulating a new cache for every staged source. Use `--disk-cache-bytes` for an explicit cache budget, or the individual native scenarios for cache-specific checks. `behavioral-report.json` identifies each run, missing families and controls that were observed but not tested. Its inventory covers only the controls drawn by the declared recipes; it does not establish coverage of hidden modes, other RAW sizes or physical mouse input. A Tiger fixture made from two aliases of the same available original tests multi-photo interaction, not two independent sensor samples.

Behavioral matrices request a background window by default. On macOS it stays below normal windows and does not request application activation. Pass `--foreground` to watch a run. Individual scenarios use a foreground window unless given `--background`. The selected window mode is recorded with the workload; compare latency only between runs with the same mode, since the operating system can schedule obscured windows differently.

### Exact render matrix

The maintained headless `profile_pipeline` example reports float-sample digests and image geometry outside its timed render. `render_matrix.py` records these results with full float buffers and checks source hashes, recipe options, effective scale and image geometry. To compare two revisions' pixels, use [render runs](#render-runs-from-any-revision); no approved images are stored.

```sh
cargo build --release --offline -p foveonic --example profile_pipeline
python3 scripts/profiling/render_matrix.py --binary target/release/examples/profile_pipeline \
  --cases RENDER_CASES.json --directory .local/render-matrix --require-coverage
```

`RENDER_CASES.json` is an array of objects with a unique `label`, camera `family`, `source`, and optional `raw_size`, `resolutions`, `processing_qualities` and `options`. Numeric resolutions are `full`, `fast`, `draft` and `thumb`. They are internal size probes, separate from the application's two processing modes. The default crosses all four resolutions with `quality` and `speed`, using Sunlight white balance and Standard color mode. For example, `{"label":"merrill-haze","family":"merrill","source":"INPUT.x3f","resolutions":["full","fast"],"processing_qualities":["quality","speed"],"options":["--dehaze","35","--haze-color","auto"]}` declares both policies at two working grids. The runner owns `--resolution` and `--processing-quality`.

The coverage gate requires three distinct source contents each for Classic, Merrill and Quattro, plus one for Tiger, with all resolutions and both modes for every case. Smaller matrices report omitted families, resolutions and modes. Family and RAW size come from the manifest and are not independently verified. A recording uses a new directory and saves per-case output and a manifest. The new schema rejects historical `qualities` fields instead of inferring their meaning.

The maintained test-input manifest retains all ten camera fixtures and adds Merrill adaptive, HDR, local-color and automatic Dehaze cases for dense-processing evaluation. Its source hashes remain unchanged. Paired Quality/Speed outputs report differing sample counts, maximum and mean absolute differences, RMS, image geometry and both hashes outside timed renders. These comparisons remain marked `visual_acceptance: unreviewed`. Any NaN or infinity fails the pair and matrix, with difference metrics withheld. Inspect representative crops before approving dense results. Their differences never become an automatic pass for photographic quality. GPU/backend changes can affect bit equality.

The [implementation plan](../plans/archived/performance-diagnostics.md) records the native scenario, smoke, numerical and overhead checks. Physical manual-control verification remains pending desktop availability. Portable tests alone do not establish native behavior or latency.

## Compare controlled Off baselines

New scenario reports include one matched-workload key derived from ordered RAW hashes, declared recipe hashes, actual initial settings/scales, case parameters, recorded host hardware and measurement setup. Staged paths, task revisions and build identities do not define the work. The runner rejects mixed trial keys and preserves a failed report. Full initial settings and per-trial build/artifact identities remain in the existing results.

Run matched baseline and candidate scenarios in separate new directories with `--mode off`, repeated trials and the monitor enabled. Compare their reports:

```sh
python3 scripts/profiling/compare.py \
  .local/baseline/regression.json .local/candidate/regression.json \
  --output .local/comparison.json
```

The command requires complete behavioral success, checked/uncontended timing for every trial, identical workload keys and matching action groups. Keys that differ are refused with the parts of the workload that differ, such as `inputs` when a change alters the settings the app first applies. It reports median and nearest-rank p95 deltas by action, with sample counts and preserved report/build/artifact identities, and each action's verdict, described in [compare two builds](#compare-two-builds). Wall/GPU runs, failed or partial trials, mixed inputs/settings and contended or unmonitored timings are rejected. Reports created before workload keys were recorded are not accepted.

A budget is a separate, optional pass or fail. An explicit `--max-regression-percent 10` checks both median and p95 against a caller-selected 10% maximum increase. `--budget warm-edit=5` overrides the limit for that action. Limits are examples, not recommended thresholds. A budget violation returns a nonzero status after emitting the comparison. Choose budgets from controlled repeated variability and review the raw trials. These samples do not establish statistical significance.

Hardware matching includes the recorded host descriptor and actual application adapter, backend, vendor, device and related hardware fields from the native result. Window size, viewport size, pixel density and per-step geometry are recorded in the workload key. Match other operating conditions separately when making a performance claim. The comparison command does not add app capture work.

## Compare two builds

[perf_compare.py](../scripts/profiling/perf_compare.py) times two app builds on the same workflows and judges each change against the spread of their trials. It is the one way to compare app latency, during work through the coordinator's [`compare`](./testing-coverage.md#compare-two-builds), which builds both revisions on a host trusted for timing, and before a release with the packaged apps:

```sh
python3 scripts/profiling/perf_compare.py --before PREVIOUS_APP --after CANDIDATE_APP \
  --cases .local/test-inputs/scenario-cases.json --directory .local/compare \
  --workflow latency-slider-drag-2
```

A workflow is a job of the [acceptance catalog](../scripts/profiling/acceptance_cases.json) whose driver its `build_comparison` names: a natural Off scenario with its photo count, quality and cache budgets. Without `--workflow` it runs that entry's `default`; `--full` runs every one; `--list` prints the selection. Each trial is one launch of `scenarios.py` with one trial, in a background window. Workflows run one after another. Each starts with one discarded launch of each build, which pays the costs only a new binary's first launch has, such as code signing checks, loading and shader caches. Then the two builds alternate: before then after in the first round, after then before in the next, and so on, so slow drift and whatever one launch leaves to the next fall on both builds alike. The trials of each build make one report, compared as [above](#compare-controlled-off-baselines). `comparison.json` is written after each workflow, so a comparison that stops keeps the ones it finished. The command exits with status 1 on a regression.

An action's change is the difference of the medians of its per-trial medians. The samples of one trial are not independent, so repeated edits within a trial do not count as more evidence. A change is a `regression` or an `improvement` only when both hold:

- it is larger than 3% of the before median (`NOISE_FLOOR_PERCENT`), for drift between sessions; identical builds on a quiet timing host agreed within about 1.3%. It is also larger than 20 ms (`NOISE_FLOOR_MS`), because milestones are seen on UI frames, which scenarios repaint at least every 20 ms.
- the trials are separated in its direction beyond chance: an exact one-sided rank test (Mann-Whitney) of the two builds' per-trial values gives at most a 0.15% chance (`SIGNIFICANCE`) that unchanged builds' trials would sit as far apart. The test assumes nothing about how trials are distributed, so slow or skewed trials do not raise the rate, and a tie between the builds counts against the change. The catalog's default comparison checks six actions; by the exact test, unchanged builds show a regression in about one such comparison in 110 with the default eight trials, one in 150 with six and one in 115 with ten, and simulations of normal, skewed and occasionally slow trials stayed under one in a hundred.

Anything else is `within noise`. A workflow's verdict is its worst action's, and the comparison's its worst workflow's. The summary gives each action's floor and the rank test's chance in the direction it moved.

Eight trials per build is the default (`DEFAULT_TRIALS`) and six the minimum (`MINIMUM_TRIALS`), and the count must be even, so each build goes first equally often. With eight, the rank test passes trials that overlap in up to five of their 64 pairs, so a slow trial that reaches in among the other build's does not hide a change, though one beyond all of them still does; ten tolerate that. With six, only trials that do not overlap at all pass, so any slow trial that reaches the other build's hides a change. A shift of about three times the trials' spread is found nine times in ten with eight trials, and one of five times with six; smaller changes need more trials, or a longer, focused measurement such as a [render run](#render-runs-from-any-revision) for processing time. A trial lasts a few seconds to half a minute, so a two-workflow comparison takes minutes. A trial whose timing is invalid, because another workload ran, stops the comparison; rerun it on a quiet host.

`--memory` also compares each workflow's [exact peak memory](#exact-peak-memory), in trials of its own. The comparison names what the host's peak measures. It uses the same rule with a 32 MiB floor (`MEMORY_FLOOR_MIB`) for allocator and driver rounding, and, until identical builds' peaks have been compared, the timing's 3%. It used to be the largest 100 ms footprint sample. On workflows under 1.5 s that took 3–10 samples and missed the true peak by a median of 51–106 MiB.

`--cache FOLDER` keeps each before-set, by the before build's hash, workflow, cases, trial count, memory setting and the measuring scripts' hashes, for a day (`CACHE_HOURS`), so comparing several changes against the same main measures main mostly once. A comparison that finds one still measures the before build twice (`DRIFT_TRIALS`), in its first two rounds alternating with the after build. When those trials' per-trial medians move past the floors from the cached set's, as when the host runs warmer or slower than when the set was measured, or they measure another workload, because the host's system, display or window size changed, the workflow is measured again with both builds alternating and its new set replaces the cached one. Only when that fresh comparison still finds different workloads does it stop, naming the parts that differ. The summary names when a reused set was measured, and `--fresh-before` measures it again regardless. A change to the scripts in `scripts/profiling` measures it again too. The folder's owner bounds it; the coordinator's is in its [host disk use](./testing-coverage.md#host-disk-use).

`comparison.json` holds each workflow's actions with both sides' medians, p95, the floor, the rank test's chances and the verdict, and `summary.txt` the text the command prints. Each trial's scenario output stays under its workflow, kind (`timing` or `memory`) and build, with the warm-up launches under `warm-up` and a workflow measured again under `measured-again`.

## Capture an existing smoke suite

Existing opt-in smoke modes also use the shared startup recorder. Add `FOVEONIC_PROFILE=wall` or `gpu` to an existing smoke invocation. After its original assertions and optional final hold complete, the driver saves to `FOVEONIC_GUI_SMOKE_DIR/capture` before closing. Off runs preserve their ordinary screenshot/check behavior without starting a recorder.

```sh
FOVEONIC_GUI_SMOKE_DIR="$PWD/.local/smoke-smart-trace" \
FOVEONIC_GUI_SMOKE_SMART=1 FOVEONIC_PROFILE=wall \
target/release/Foveonic.app/Contents/MacOS/foveonic-gui INPUT.x3f
```

Use each suite's existing fixture and setup requirements. Capture does not broaden its assertions or impose a different photo-completion order. `smoke.step` records suite, target, mode, begin and checked phases. Checked frames retain original delivered identities separately from presentation revision. The analyzer requires all declared checks and the terminal `smoke.completed` marker. It preserves intentional pending-preview checks rather than requiring every target to have an idle worker.

`smoke.tick` scopes identify driver work, with screenshot PNG encoding under `smoke.artifact.png`. These smoke intervals include existing screenshot readback and artifact work, so use the named scenarios or Off comparisons for latency measurements. A fatal assertion after App construction preserves an active smoke capture during unwinding, emits `smoke.failed` and records the failure in the manifest. This failure-only path waits for the existing background save after the measured interaction has failed. The analyzer reports behavioral failure even if no step marker was reached or trace saving completed successfully. Startup also owns a save guard before App construction. External termination can still prevent a save.

## Analyze a shared capture

Open `trace.pftrace` in the Perfetto viewer for interactive scopes, threads, task flows and counters. Use a separately acquired, explicit local [Trace Processor](https://perfetto.dev/docs/reference/trace-processor-cli) executable for machine analysis. Normal runs do not download or install it:

```sh
python3 scripts/profiling/trace_analysis.py \
  .local/native-warm-edit/trial-00/capture \
  --trace-processor PATH_TO_LOCAL_TRACE_PROCESSOR
```

The analyzer preserves its SQL, CSV results and tool stderr under `analysis/`, records the tool version/hash and attaches results to `summary.json`. `analysis/scope-hierarchy.json` retains recorded slice parents, depth, ancestor names and process/thread metadata. These are instrumented scope relationships, not sampled function stacks. The compact summary groups inclusive elapsed stages by exact task/photo lineage and GPU pass durations by node/submission/clock. Nested stage totals remain nonadditive. It checks expected photo/task/revision identities, actual scale, desired-work/progress settlement and original versus local RAW payload reads. Every current photo must also have a matching native encoding event at the requested scale, including an old task reused by cached switching. Per-photo lifecycle observations distinguish recorded queue residence, render elapsed time, request-to-UI latency and receipt-to-encoding delay without adding overlapping measures. Preview and metadata reads remain separate storage kinds. Cached image reuse can have no new receipt event, so the report does not invent one.

First-current and all-current observations, whole-group completion, per-photo median/tail values, task outcomes and counter peaks use the recorded common host clock. Original delivered task/revision/photo identities remain distinct from later presentation revisions. Draw milestones refer to native command encoding, not physical screen presentation. Node identity is present when execution knows the graph node.

A successful save sets `complete`, not loss-free validity. Incremental descriptors refresh every second so recent ring-buffer data can still be decoded after overflow. Overwritten captures remain invalid for complete-work or latency claims. The analyzer must find Trace Processor buffer statistics and inspect nonzero data-loss/error records, per-buffer overwritten/discarded data and explicit emission-transition drops. SDK service-lifetime discard warnings stay visible and cannot independently identify loss in this session. Check `validity`, `behavior_valid` and any separate GPU query status. A manual recording has no invented scenario pass/fail result.

GPU observations retain raw ticks, period, clock ID, submission and known task/node provenance. Unavailable calibration remains explicit. Query starts, resolutions, pending work, drops and failures describe GPU observation completeness separately from host trace validity. The report retains every unresolved query identity and groups status by purpose, so completed current images cannot hide an auxiliary Scopes or Navigator tail. Stopping a capture can naturally cut that tail. Aggregate GPU completeness remains false without adding a GPU wait to finish the recording. Host scopes are elapsed intervals, not CPU-active samples. Nested or parallel scopes cannot be added. Retrospective elapsed observations use their explicit `start_ns`, `end_ns` and `duration_ns` fields. GPU times are not moved onto fabricated host positions, and wall time minus GPU duration is not a measurement of queue waiting.

Use `python3 scripts/profiling/summarize.py --input-kind benchmark-json REPORT.jsonl` for a declared aggregate headless report. It summarizes that dataset without converting independent relative clocks into a shared timeline. Shared captures use `trace_analysis.py`. Run portable tool checks with `python3 -m unittest discover -s scripts/profiling -p 'test_*.py'`.

## Capture an early loading stall

Set `FOVEONIC_PROFILE=wall` on a direct native launch, or use `native.py record --mode wall`, before reproducing the loading problem. Startup capture uses the same controller. Stop and save from Settings while the app remains open. Task admission, source access and image delivery can then be queried from the shared trace. For a later loading stall, start a manual capture before opening the folder. Console redirection alone does not save a trace.

## Headless browser CPU work

Run `cargo test --release -p foveonic-gui browser_cpu_profile -- --ignored --nocapture` without concurrent measured work. The synthetic 1,000, 10,000 and 50,000-path folders report JSON lines with seven per-operation batch samples in nanoseconds after one warmup. They cover one, 100 and all selected photographs, review counts, membership, alternating import marks, index rebuilding and reverse sorting. The `_scan` operations model the former folder-wide work; they do not run an earlier binary. This isolates host-side browser operations and does not measure native input, drawing, file discovery or GPU work. Run separate trials for comparisons and retain the complete output and build context.

Run `cargo test --release -p foveonic-gui browser_discovery_profile -- --ignored --nocapture` to measure recursive discovery and `Browser::open` separately on generated empty files. The test creates and removes its own repository-local fixture. It reports five timed samples after warmup for 1,000 files in one child folder and 10,000 files across 100 child folders. `Browser::open` also starts metadata work, which may overlap its measurements. Filesystem and OS caches are uncontrolled; these local results do not establish removable-card or network-drive latency.

Run `cargo test --release -p foveonic-gui browser_snapshot_profile -- --ignored --nocapture` to measure applying an already-discovered folder on the UI thread. The synthetic paths do not exist, so background metadata failures and worker overlap may affect timings. Cloning the input fixture occurs outside each timed interval. This records snapshot installation only, not native input or rendering.

Run `cargo test --release -p foveonic-gui batch_progress_profile -- --ignored --nocapture` to compare cloning completed batch history with reading its small status summary. Synthetic records contain one imported path and two operation messages per photo, with one error per hundred photos. The test reports host-only batch samples; it does not include locking, real imports or native interaction. The UI still clones full progress once per frame for import-history replay and event collection.

## Startup host work

Set `FOVEONIC_PROFILE=wall` or `gpu` and launch the app normally. Startup starts the existing recorder asynchronously and retains early host intervals until it is ready. `startup.entry_to_arguments`, `startup.entry_to_app_creator`, `startup.entry_to_first_present` and `startup.entry_to_ready` share the process-entry origin. The first root Present records the native painter's presentation call, not physical screen scanout. OS launch work before process entry, such as loading dynamic libraries, is outside this capture.

`startup.window_options` measures native options and icon preparation. The vendored painter's optional setup observer adds `startup.graphics_instance`, `startup.adapter_enumeration`, `startup.adapter_selection`, `startup.graphics_device`, `startup.ui_renderer`, `startup.surface_create` and `startup.surface_configure`. These are host elapsed observations with explicit endpoints, including backend waits. Window/event-loop work remains inside the enclosing entry intervals rather than receiving fictitious execution slices. The manifest records actual GPU-timestamp availability once the adapter is known.

The photographic engine starts on a worker after the loading window's first root presentation. `startup.prepare_app`, individual pipeline creation scopes and `startup.prepare_workspace` distinguish compilation and remaining application setup. A recording run also waits for recorder readiness before starting this worker, so its preparation scopes are captured. This capture-only gate leaves the loading window responsive. Nested and enclosing intervals overlap and must not be added.

Closing during preparation, or native-framework setup failure, saves the capture through the existing exit path. Its manifest identifies an exit before readiness. No capture or recorder worker is created for ordinary Off startup.

## Cached multi-photo edits and host scheduling

The internal Thumb resolution uses camera-specific sizing: Classic uses one-quarter dimensions, while Merrill and Quattro use one-eighth. Explicit `--scale-divisor` requests retain their numeric divisor. Mixed-family runs report each photograph's resolved working scale separately.

Build the maintained harness once in optimized mode. Use the same executable and distinct originals for each schedule. The example below uses shell placeholders for original paths:

```sh
cargo build --offline --release -p foveonic --example profile_editing
shasum -a 256 target/release/examples/profile_editing
mkdir -p .local/editing-profile
target/release/examples/profile_editing .local/editing-profile/serial.jsonl \
  --resolution thumb --workers 1 --repeats 7 --verify PHOTO_A.x3f PHOTO_B.x3f
target/release/examples/profile_editing .local/editing-profile/concurrent.jsonl \
  --resolution thumb --workers 2 --repeats 7 --verify PHOTO_A.x3f PHOTO_B.x3f
python3 scripts/profiling/summarize.py --input-kind benchmark-json .local/editing-profile/serial.jsonl
```

Add up to the intended real photo-set size. The runner rejects repeated canonical paths and existing report files. It loads each original and warms one retained session on its own executor. Executors share compiled kernels and the ordered device queue. A fixed Rayon pool schedules complete renders with the requested host concurrency. Each measured edit alternates exposure by ±0.25 EV around the supplied base, or chroma reconstruction strength between 1 and 2 with `--edit noise`. Warmup sets chroma to zero for the latter. Optional photographic CLI controls follow `--`. Use `--sidecars` to require each saved recipe and `--gui-analysis` to match the GUI’s automatic-analysis request. Use `--sweep` for unique exposure values instead of alternating two values. Named internal resolution choices map to sensor divisors 1, 2, 4 and 8. `--scale-divisor N` accepts any positive power of two. Reports record requested and effective divisors with the exact settings.

The default mode is Off. Repeat a matched trial with `--mode wall` for attribution. GPU diagnostics require `--mode gpu --workers 1` because their timestamp resolution perturbs scheduling. Repeats share warm sessions, while separate invocations have independent warmups. Setup and first renders are reported separately from edits. Summaries also separate the first edit from later settled edits because restart-boundary cache priming may change its cost. `--verify` compares each final cached linear image byte for byte with an independent fresh render after the timed work. It also records CRC32 values for comparison across matched schedules. This checks cache/scheduling consistency for those samples. It does not establish photographic quality at reduced scales. Verification temporarily adds one fresh render's resources to the measured working set.

The default logical retained-session budget is 2048 MiB. Override it explicitly with `--cache-budget-mib N` for an intentional larger experiment. The budget is checked after each warmup and edit group, rather than reserving device memory in advance. Originals, retained final images/textures, in-flight temporaries, spare storage and driver memory add to this figure. Use settled resource sampling separately. Use the app’s actual budget for comparable photo-switching measurements.

Use `--reduced --workers 1 --cache-budget-mib 128` to measure source-free reduced working photos in the shared working set instead of independent native ones. This route prepares the recipe-declared sensor data, releases the file's decoded data and reports deduplicated GPU, working-photo CPU and engine-preparation storage. It uses one engine and a shared memory target. The photo being edited is marked visible, as in the application, so retained resources can exceed the target. `active_bytes` and `historical_bytes` split the most recently used working photo from the others. An evicted or invalidated upstream checkpoint reloads the file during the edit and records `reduced_reloaded`. Refresh preserves the remaining valid sensor data. Downstream exposure edits should keep it warm. Fresh verification reopens originals after timing. Keep whole-process memory trials separate from verification, which temporarily adds a native render. The GUI uses the same working set, with its own background loading and display resources.

Each ready-set report includes `session_resources` for retained photographs. Its fields separate immutable metadata, decoded source data, session ownership, GPU checkpoints, graph structure, shared parameter payloads and retained preparation. `output_parameters` attributes parameter payloads to graph outputs and versions. Inspect these fields when a small preview retains unexpectedly large CPU data. Shared allocations can appear in several per-photo or per-output descriptions, so use aggregate working-set totals for a deduplicated footprint.

The GUI combines native and reduced processing owners with held images, metadata, display textures, browser previews, navigator and scopes under the memory-cache preference. Budget pressure trims in the order of the [working set](./specs/render-scheduling.md#working-set) rules. Required live inputs can exceed the preference and are reported as over budget. The preference controls retained photographic data, rather than total process RSS. File bytes held by disk-cache writes, decoding scratch, GPU temporaries and spare storage, allocator overhead and driver allocations still affect application peak memory.

For application acceptance, measure an isolated native launch separately from timings. Use one active photograph, then one through eight viewport editing targets across supported families. Wait for all requested images, edit exposure repeatedly with unique values, and sample settled RSS and macOS physical footprint. Keep cold loading, switching, warm editing and fresh-output verification distinct. Retain the displayed target count, actual delivered scale and logical inventory alongside process samples. A headless retained-cache trial alone does not establish the GUI's steady or peak application memory.

The opt-in native multi-edit smoke driver uses a folder containing eight original files. Pass one file as the startup argument. Use a new capture directory for each run:

```sh
FOVEONIC_GUI_SMOKE_DIR="$PWD/.local/multi-acceptance" \
FOVEONIC_GUI_SMOKE_MULTI=1 FOVEONIC_GUI_SMOKE_MULTI_SWEEP=50 \
FOVEONIC_GUI_SMOKE_HOLD_SECONDS=30 FOVEONIC_PROFILE=off \
target/release/Foveonic.app/Contents/MacOS/foveonic-gui PHOTO_SET/FIRST.x3f
```

The driver checks selection gestures, retained texture identity, relative edits, removal and re-addition, Before/Current transitions, picks on a non-active editing photo, mixed choices and completed progress. Its JSON captures include the process ID, requested and delivered settings, delivered scale, retained inventory and edit-group durations. The optional final hold permits settled process-memory sampling after `multi-choice.json` appears. Use a separate Wall run to investigate repeated submissions. Profiling records and screenshots add overhead and are not scanout measurements.

Every photo reports its host start/end relative to its edit group. Whole-group completion and first-photo completion measure throughput and initial feedback separately. Existing device-wide completion waits may include other executors' work, so individual concurrent durations are not isolated GPU costs. Host concurrency does not implement stage-major scheduling across photographs. Use this baseline to justify any later executor/submission changes.

Use the shared native trace for a causal application timeline. Aggregate headless report timestamps retain their own group origins. They are not exported with synthetic placement between groups. GPU pass durations in aggregate reports remain isolated diagnostic measurements with their declared synchronization cost.

## Graph checkpoints

Use `profile_checkpoints` to connect processing costs with retained numerical checkpoints. It opens each decoded source once, warms compiled kernels, then gives each control/trial a fresh executor and session. Each independent sequence runs base, unchanged, edit A, distinct edit B and return A. The retained source, compiled kernels and device queue are shared. Per-photo preparation starts fresh.

Prepare the checked-in recipes using the [reproducible input procedure](./specs/performance-diagnostics.md#reproducible-test-inputs), then run a focused cell:

```sh
cargo build --release --offline -p foveonic --example profile_checkpoints
target/release/examples/profile_checkpoints \
  .local/test-inputs/checkpoint-cases.json .local/checkpoints-off.jsonl \
  --case sign-natural --control exposure --mode off --repeats 3
python3 scripts/profiling/checkpoints.py .local/checkpoints-off.jsonl \
  --output .local/checkpoints-off-report.json
```

Use new paths for each capture and report. `--scale-divisor 2`, `4` or `8` selects smaller sensor grids. `--regional` instead uses each recipe's declared native visible region. Omit the case/control filters to cover all declared recipes and edit axes. Each capture records the effective settings, source identity and adapter. The maintained recipes include Merrill color/Natural, monochrome/Natural and both noise approaches. They measure rendering directly through a source-retaining `NativePhoto`, including at reduced divisors. These cells do not measure the app's source-free reduced working photo, GUI texture creation or group scheduling.

Run separate `--mode wall` and `--mode gpu` captures for attribution. The example explicitly waits after each render in every mode to measure completed processing. GPU mode also requests timestamp diagnostics. Only unverified Off runs are ordinary latency evidence. `--verify` compares every phase's actual pixels and geometry with fresh processing after timing and marks the entire capture unsuitable for latency comparison. Readbacks are released immediately. Neither the diagnostic records nor the report retain processing buffers.

The report preserves graph topology, output allocation/generation identities, cache version ancestry, overlapping retention flags, node host/GPU timing and graph/cache boundary ownership. It deduplicates physical storage by allocation identity. CPU source, metadata, preparation and parameter resources remain separate. Boundary bytes exclude node-internal transient peaks, frontend allocations and driver residency. Optional node observation overhead is reported separately, but it does not include every trace or graph-metadata cost. Node total spans include some diagnostic work, and the observation counter includes scans before those spans. Do not subtract the entire observation counter from node totals. Compare separate Off and Wall captures to assess the broader diagnostic effect.

The analyzer reports missing controls, trials, phases and required verification. Unequal verification fails the command. Its ancestry rankings describe measured contributing GPU work per byte and must not be interpreted as marginal latency saved by a new cache policy. Shared producers and preparation outside graph execution require subsequent targeted experiments. The [checkpoint plan](../plans/archived/checkpoint-profiling.md) records those findings and follow-ups.

## Explain checkpoints in app captures

Start a Wall capture from Settings → Diagnostics and use the app normally, including Import, multi-edit, quality changes, zoom/loupe or Before. Stop and save the capture, then run the existing reader:

```sh
python3 scripts/profiling/trace_analysis.py CAPTURE_DIRECTORY --trace-processor TRACE_PROCESSOR
```

Graph `requested_roots` are the results needed for delivery, including any inputs to packaging. A checkpoint preference adds no root. For `graph.output`, `seeded` means a matching version was available at graph start and `present` means the traversal holds the value at observation time. An unused hit can still report its resource identity from the cache. The `cache.checkpoint.snapshot` event reports available hits in `cached_outputs` and hits demanded at graph start in `reused_outputs`.

`analysis/checkpoint-explanations.json` links each graph's requested outputs, dependency table, exact cache versions and observed availability with executed node costs. It identifies producers that ran for missing outputs despite cached siblings. The entry inventory describes unique referenced GPU allocations, including data retained before recording started. Task rows include existing render/queue/UI observations, actual processing route and worker budget boundaries. Native encoding observations identify command encoding rather than physical presentation.

A loss-free capture establishes validity of the recorded history, not completeness before capture started. An absent prior eviction stays unknown. Partial or cancelled graphs are explicitly incomplete, and graph observations without a retained header are listed as orphans. Cache-instance IDs distinguish native, reduced and replacement caches for one photo. Allocation aliases count once within an inventory. Do not sum per-cache inventories or eviction reference bytes into memory freed or a process peak. Existing worker totals provide the deduplicated budget observations.

This report explains actual work. It does not simulate retention policy, estimate counterfactual latency savings or track every reference lifetime. Native capture adds one scalar numerical-cache snapshot per graph and demand metadata to existing output events. It does not enable the headless profiler's per-node memory scans or retain processing buffers. Use separate matched Off runs to assess capture overhead.

The maintained warm-capture check starts recording after exposure preparation, then changes detail. Its source comes from the example release:

```sh
FOVEONIC_FIXTURE_DIR=.local/example-photographs \
FOVEONIC_CHECKPOINT_TRACE_DIR="$PWD/.local/warm-checkpoint-capture" \
cargo test --release --offline -p foveonic --lib native_checkpoint_capture_preserves_warm_edit_work_and_pixels -- --ignored --test-threads=1
python3 scripts/profiling/trace_analysis.py .local/warm-checkpoint-capture --trace-processor TRACE_PROCESSOR
FOVEONIC_CHECKPOINT_TRACE_DIR="$PWD/.local/warm-checkpoint-capture" \
python3 -m unittest discover -s scripts/profiling -p 'test_checkpoint_trace.py'
```

Choose a new capture directory. The Rust check compares activity and exact pixels with ordinary execution. The Python integration check reads the actual native metadata and validates graph completeness, version links and retained dependency tables. Portable tests separately cover partial producer reuse, allocation aliases, distinct/replaced caches, exact eviction matching and missing history.

## Capture storage

The live Perfetto ring buffer uses up to 128 MB in RAM while recording. Saving writes a capture bundle containing `trace.pftrace`, `manifest.json` and `summary.json`. Analysis adds files within that bundle.

Manual Stop/Save and orderly-exit saving retain the four most recent completed manual bundles in the same destination parent. These saves carry an explicit retention marker. Explicit scripted saves stay unmarked and are excluded, along with unmarked older bundles, unrelated folders and incomplete saves. Saving and cleanup use the recorder's existing background thread. Cleanup runs only after a successful save and always preserves that new capture.

`FOVEONIC_DIAGNOSTICS_DIR` selects a stable parent for manual saves across app launches. Without it, orderly-exit saves use the platform temporary directory's `foveonic-captures` folder. The explicit Stop/Save button otherwise lets you choose a destination. Keep using the same parent for the four-run limit to apply across launches. Copy a bundle outside that managed parent when it needs longer preservation.

For local owner reviews, use a stable project folder:

```sh
FOVEONIC_DIAGNOSTICS_DIR="$PWD/.local/foveonic-captures" FOVEONIC_PROFILE=wall target/release/Foveonic.app/Contents/MacOS/foveonic-gui
```
