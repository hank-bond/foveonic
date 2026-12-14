---
summary: "Compare prototypes and migrate one ownership boundary at a time, with photographic and performance checks for each handoff."
---

# Refactor sequence and verification

**Current handoff.** [D2’s first engine change](#first-engine-change) is ready for owner testing. The next investigation covers the [three geometry and allocation findings](#processing-and-engine-crate-trials) before moving execution. B1 investigates how the editor preserves controls and can proceed independently. The [current map](../docs/interactive-rendering-architecture.md#what-an-edit-writes) records the code trace at `5d1f44bf`. All checks below are proposed unless accompanied by results. The [target boundaries](../docs/architecture/boundaries.md) describe where the code should settle. [Coherence cleanup](./coherence-cleanup.md) owns the six tracks and their remaining scope.

## Migration loop

Use [tick and tock](../AGENTS.md#tick-and-tock) for each responsibility moving towards the [proposed crates](../docs/architecture/boundaries.md#direction-of-dependencies). Apply the same [design priorities](../docs/architecture/design.md#choosing-a-refactor-design) throughout.

1. Trace current owners, callers and dependencies. Name the decision to isolate, the behaviour to preserve and a dependency the compiler should prevent. Capture a baseline on a representative workflow.
2. During tick, exercise a real caller in each alternative and include a case likely to challenge the split. Compare the same inputs, edits, sampling, coverage and cache state. Check pixels and run a short performance screen for regressions. Flag noisy or missing evidence.
3. Record mechanical edits separately from changes forced on other responsibilities. If a hidden assumption blocks isolation, [reconsider both sides](../docs/architecture/principles.md#judge-a-boundary-by-what-has-to-change) and test a wider range of designs. For example, the [sensor reduction trial](#processing-and-engine-crate-trials) showed that planning and execution could disagree about the size of one output. Moving more dispatch code would have carried that assumption forward.
4. Synthesize one proposal. Explain what each trial taught us, what to discard and what remains unproven. Get owner agreement before production changes.
5. During tock, implement the smallest complete slice, migrate callers and remove superseded paths. Get independent review, address findings and run the [handoff checks](#evidence-for-each-handoff), including integrated comparison against main. Make the result available for owner testing before the next functional slice.
6. Update the owning documents with the decision, review findings, evidence, unresolved risks and next action. Repeat until the agreed responsibilities are isolated.

## Design checks for handoffs

Read the [design record](../docs/architecture/design.md) alongside the current implementation. For each handoff, name the agreed behaviour being protected, the assumption being tested and the decision the change removes. Report any conflict with an existing requirement before implementation. The examples below test the boundary. They do not schedule future features.

| Work | What to carry into review |
| --- | --- |
| B1, B2 and C | [Controls and recipes](../docs/architecture/design.md#from-a-gesture-to-a-recipe). Trace a portable ID from CLI and GUI to the same typed value. Check a gesture that changes several fields and one value consumed by several operations. Preserve Auto, per-photo limits and skipped entries. |
| B3 and E | [Sessions and observation](../docs/architecture/design.md#sessions-and-observation). Check late replies, pending saves and shutdown. Keep selection, photographic state and diagnostics distinguishable. Leave history and the event transport for their own feature review. |
| V1 and V2 | [Demand and delivery](../docs/architecture/design.md#demand-and-delivery). Keep tool placement, numerical validity and display acceptance distinct. Establish who replaces stale work before changing ownership. |
| D1 and D2 | [Camera capabilities](../docs/architecture/design.md#camera-capabilities-and-the-graph). Trace a shared and a family-specific control. Check a non-image output and a patch. Explain whether a decoded RGB input or [local adjustment](../docs/architecture/design.md#layers-and-multiple-originals) would require new scheduler knowledge. |
| A and F | [Performance and reuse](../docs/architecture/design.md#performance-and-reuse). Preserve submission overlap. Measure the last updated photo alongside visible progress. Report any regression before relaxing an existing stop condition. |
| Cross-host changes | [Hosts and photographic work](../docs/architecture/design.md#hosts-and-photographic-work). Check a caller that needs pixels without writing a file and a conversion that publishes one. Keep host workflow choices outside core. |

## Order and parallel work

Start with the engine boundary. Give each independent agent a row below, the linked contract and the evidence from its prerequisite. Agree any behaviour change first. Each row is a handoff, with smaller changes reviewed and made available for owner testing separately. Stop at a failed premise. Return the reproducer and revised decision instead of carrying a second implementation.

| Work | Starts after | Owns changes in | Separate review or reason to wait |
| --- | --- | --- | --- |
| D1. Trace camera inputs | Independent read-only audit | Family recipe and handover evidence | No graph changes until the family-specific dependencies are explained. |
| D2. Extract graph traversal | Implemented, ready for owner testing | Engine crate and library graph callers | Preserve execution, storage selection and photographic decisions. |
| D2. Pilot node ownership | Graph handoff and allocator review | One node, graph, execution, GPU registration and allocation | One agent owns central matches until the pilot establishes the contract. |
| B1. Preserve request values | Owner review | GUI field writer and tests, core control tests | Establish the meaning of an edit before merging writers. |
| V1. Plan a magnified view | Can investigate alongside B1 | GUI `rendering/view_plan`, `viewport_plan` and their tests | Preserve the current difference in background completion. |
| B2. Apply resolved edits | B1 | Core controls and edits, GUI editing runtime and field writer | Serialise with C validation work in shared control files. |
| V2. Separate delivery and storage | V1 and reconciliation review | GUI `rendering/`, worker presentation, viewport and memory accounting | Serialise with A changes to retention. Keep the texture experiment separate. |
| B3. Derive editor values | B2 and D1’s Dehaze decision | GUI worker replies, editing store and `main.rs` | Follow V2 if both change delivery. |
| E and F | Independent inventories now | [Shutdown](./one-shutdown-owner.md) and [test harness](./comparable-runs.md) respectively | Coordinate changes to startup, worker lifetime and scenarios with the owning row. |

For parallel work, one integrator updates shared indexes, the map and this sequence after each reviewed result. Each contributor supplies the local docs and tests for their change. Recheck the combined tree. A passing branch cannot establish that two branches agree on the meaning of the same request.

## B1. Preserve the request through an edit

[Multi-edit](../docs/specs/multi-edit.md) and [sidecars](../docs/specs/editing-sidecars.md) distinguish authored choices from execution parameters. Keep the existing recipe format.

1. Extend `assign_preserves_workspace_policy` in [the GUI writer](../crates/foveonic-gui/src/multi_edit_controls.rs). Construct valid non-default render parameters, including Speed, patch storage, output size and TIFF destination. Use separate valid cases where policies exclude one another. Compare the entire parameter value before and after each successful edit. Repeat for [core application](../crates/foveonic/src/render/controls_test.rs) against the target’s parameters, never the donor’s.
2. Extend `automatic_exposure_shows_and_edits_each_captures_computed_value` in [the editing runtime](../crates/foveonic-gui/src/multi_edit_runtime.rs). It already drags two Auto exposures by +0.5 from +1 and +2. Require manual +1.5 and +2.5. Repeat with optional sharpening from different automatic amounts. Verify an unrelated setting, a clamped value, a rejected edit and a no-op. Trace which non-default parameters can actually enter this store. Distinguish a writer failure from a visible failure.
3. Check [CLI flag ordering](../crates/foveonic/src/options.rs) and [Auto round trips](../crates/foveonic/src/render/settings_test.rs). Apply one Auto preset to two different captures and verify different effective EVs with the same saved Auto choice. Check sidecar contents after a drag and reopening.
4. If the discrepancy reproduces, remove the field-by-field restoration. Share the smallest existing reconstruction and validation step that preserves the target parameters. If a caller deliberately resets a field, document the requirement and leave that policy at request construction. If the two paths already agree for every supported use, report the evidence and stop.

**Exit.** Show the failing case before the change and the passing case after it, or close with the reachability evidence. No new control registry, recipe migration or change to photographic output. In the app, drag exposure across two bracketed photos, release, reopen and compare the displayed manual values. Apply Auto again and check each capture recovers its own value.

## B2 and B3. Separate writing from readiness

**B2.** Inventory the callers of `multi_edit_controls::apply` and `controls::apply`, including optional controls, nested fields, camera-dependent ranges and unloaded paste. A relative drag clamps independently. An unsupported transferred choice can be skipped and reported. Preserve that distinction. Move only proven common writes into core. Keep the slider mapping and target selection in the GUI. Remove the superseded write path and its callers together. Check [control tests](../crates/foveonic/src/render/controls_test.rs), [panel tests](../crates/foveonic-gui/src/multi_edit_panel_test.rs), [late reads and saves](../crates/foveonic-gui/src/sidecars_test.rs) and the [Quattro cases](./architecture-consolidation-remaining.md#approved-not-started) before removing validation.

**B3.** Trace a late Current reply and a photo revisited with a retained image. Separate metadata-derived values from estimates that need pixels. Reproduce a disabled editor or a wrong-photo estimate first. Check that stale feedback cannot overwrite edits and that missing sharpening defaults block only dependent actions. Verify fast photo switching and mixed-family edits. A demand for analysis must keep its own input validity even when the display reuses pixels.

## V1 and V2. Use a magnified view as the test

**V1.** Read [view planning](../docs/specs/view-planning.md) and [viewport workflows](../docs/specs/viewport-workflows.md). Feed the same settled regions to zoom and loupe. Compare requested patch, current whole, motion, native fallback and coverage. Isolate lens placement before metadata and the existing zoom-only full-size follow-up. Consolidate only duplicated decisions. If the shared `patch_for` already suffices, close the structural pass with the comparison. Decide separately whether to adopt the parked loupe overscan and background behaviour. That change needs its own specification and owner test with completion on and off.

**Reconciliation review before V2.** Trace a pan that replaces a queued patch, a late result after switching photos and a batch export that remains wanted. For each, list the view facts used by `Handle::plan`, `RenderCoordinator`, `WorkerHost::sync` and the scheduler. Compare a core reconciliation operation with host coordination over the scheduler. Identify which code goes away in each case. Bring the ownership decision to the owner before moving it. The current coordinator location and the [older orchestration draft](../docs/specs/render-orchestration.md#provisional-responsibility-boundaries) are evidence of prior choices only.

**V2.** Trace one accepted whole and patch through [matching](../crates/foveonic-gui/src/rendering/matching.rs), [collection](../crates/foveonic-gui/src/rendering/rendered.rs), [coordinator](../crates/foveonic-gui/src/rendering/coordinator.rs), [presentation](../crates/foveonic-gui/src/rendering/worker/presentation.rs) and [inventory](../crates/foveonic-gui/src/memory.rs). Label every check as numerical reuse, display compatibility or delivery order. Remove a role check only when content, geometry, precision and source identity prove it redundant. Test a file replaced at the same path, late old replies, Before, comparison, crop and rotation. Preserve the visible fallback during motion. A different result for the same photo must never replace a newer accepted one.

**A. Check the unused cache path.** The worker and core exporter supply an empty `ImageCache`. A workspace search found insertions only in tests. Check public callers and review removing the unused path against [scheduling requirements](../docs/specs/render-scheduling.md) before changing the API. Verify Before retention and memory under pressure through the live GUI.

**Later experiment.** The [parked texture work](./architecture-consolidation-remaining.md#parked) changes storage, scopes and recomposition. Revisit after V2. Check half-float rounding versus display conversion, scopes over a rotated crop and patch, full-precision comparison, retained texture lifetimes and restart cost. Measure peak and retained memory, zoom, loupe and edit latency before deciding. Do not import the parked diff wholesale.

## D1 and D2. Test a boundary with existing processing

**D1.** The [native trace](#native-handover) checks the [handover](../docs/specs/pipeline-handover.md), exposure reuse and Dehaze output selection. Review the proposal to share the estimate lookup. Preserve early exits, the order of shared edits, delivery resizing and response, and the camera’s fused path when applicable. Escalate any need to change saved recipes or pixel values.

**D2.** See the [graph traversal handoff](#first-engine-change). For the later execution change, use the [node survey](./self-contained-nodes.md), [node contract](../docs/specs/render-nodes.md) and [allocation gaps](./one-memory-ledger.md#progress). Repeat the [Tone allocation check](#tone-allocation) on the pilot. Start with Merrill’s Tone. Transfer its port, size, reach, key and execution facts to the operation, deleting the corresponding central decisions. Test one neighbourhood filter and one scratch-using operation separately before generalising. Stop if each needs another executor special case. Reject mismatched ports. Check fresh against reused pixels and dispatch counts, patch against the same whole crop, memory charges through release, and cancellation and retry. With the same inputs retained, change a control consumed by the pilot and then one consumed only downstream. Compare dispatched operations and output against fresh renders. Require the pilot to rerun only for the first change. Record evictions separately from invalidation. No new submission wait.

## Prototype evidence

These experiments used temporary copies of `5d1f44bf`. They informed the [first engine change](#first-engine-change). The measurements in this section describe prototypes.

- **Dependency direction.** The GUI and Quick Look already consume the library. A scan of explicit Rust paths found 25 of 34 library module groups linked by cycles. The scan combines platforms and misses some paths. Extracting platform services compiled on macOS and WebAssembly. Moving storage and export exposed private scheduling and encoder dependencies and a cache method on a source-owned type. Moving directories alone cannot establish these boundaries.
- **Execution.** Isolated queue ordering, tone table generation, shared layout and backward demand propagation compiled together. A concrete operation enum still selected four operations. Direct typed calls, borrowed trait objects and boxed calls shared the same planner, which still supplied geometry. At half and quarter resolution on Merrill, Classic and Quattro, 18 alternate renders matched the original dispatch in the same experimental build. Checks covered bytes, views, execution geometry and planned output sizes. Keep the existing dispatch for the first structural move. The [crate trials](#processing-and-engine-crate-trials) extend this to multiple outputs and expose gaps in allocation accounting.
- **Performance screen.** Optimised Metal builds timed new sessions and exposure edits on the same six cases, requesting 613 × 409. The four dispatch paths alternated for 16 measured trials each per case. Compared with the original dispatch in the same build, direct calls took about 5% longer for quarter-scale Merrill and 4% longer for quarter-scale Quattro on initial renders in both runs. A further 16 alternating pairs per case found direct calls slower in 12 Merrill pairs and 11 Quattro pairs. The median paired differences were +2.4% and +2.9%. In 24 more pairs with balanced order, a single geometry calculation and explicit completion waits, the median paired differences were −4.3% on Merrill and +6.5% on Quattro. Quattro was slower in 17 pairs. The screens measured retained cache bytes only. Main timings drifted. Treat the Quattro result as an unresolved risk.
- **Spatial planning.** Quattro used different RGB and blue grids at half scale. Synthetic GPU tests matched 128 pooled and resized patches across scales and rotations and 192 pooling cases covering edge cells, signed means, masks and flags. A patch entirely within replicated padding needs the nearest real edge cell. The corrected build passed all 18 focused Metal tests. The synthetic tests supplied compact sensor samples directly. The current [recipe selection](../crates/foveonic/src/render/recipes/mod.rs) clears a reduced region request.

### Processing and engine crate trials

Four isolated builds used real library callers. The first three moved existing operations across a crate boundary. The last returned to the original renderer and extracted only the graph logic.

| Trial | What moved | What it taught us |
| --- | --- | --- |
| Shared dispatch | Tone, SharpSignal and AdaptiveToneFit into processing, with a GPU command interface in engine | The crates compile independently of GUI and camera recipes. Repeated matches still scatter the facts for one operation. The interface duplicates much of the existing GPU context. |
| Multiple outputs | Graph validation and traversal into engine, Quattro phase extraction into processing | RGB and blue use different grids. The engine can follow both from typed ports. Choosing which results to publish after dispatch says little about memory actually needed. |
| Local modules | Each of the four operations groups its ports, reads, key and GPU work together, with static dispatch | Keep that locality. Discard the nested operation enum, command forwarding and dependency of every operation on adaptive tone settings. Shader registration and some execution choices still crossed the boundary. |
| Graph alone | Validation, forward sizing and backward demand into a dependency-free engine crate | The library supplies concrete port types, geometry and input footprints. Even resize shader parameters stay out of engine. Existing code still decides where to reduce sensor data and whether to render a patch. |

The local modules passed 59 focused library tests and 19 Metal checks. Across 20 Quattro requests, 28 readbacks agreed by output name for separate and combined requests, both orders and fresh and reused sessions. These requests alone do not establish partial cache hits.

**Regression screen.** On an M1 Pro, each optimised Metal comparison ran the original build, the candidate twice and the original again, or the reverse. Each block used one warmup and four measured pairs per workflow. Start a new photo on a warm device at +0.5 EV, then request +0.75 EV. Time through GPU completion, excluding readback. Use quarter scale and 613 × 409 delivery for Merrill sharpening, all three families with adaptive tone and Quattro defaults. Also request a native 256 × 192 Merrill patch at (120, 260). Inputs were `blue-parking-sign.x3f`, `dp1.x3f` and `dp2-quattro.x3f`.

Across the first 960 renders including warmups, displayed pixel hashes, dimensions, operation sequence and retained GPU cache bytes agreed per case. The largest slower median in each of the first two trials was the Quattro adaptive edit (+12.9% and +8.5%). Repeating the local modules comparison reversed a +5.0% initial Quattro default result. Across both comparisons the initial Merrill patch took 155.6 vs 147.5 ms (+5.5%) and the Classic adaptive edit 7.09 vs 6.74 ms (+5.2%). Keep those cases in integrated testing. This screen cannot establish peak memory, GUI latency, export throughput or performance under contention.

**Graph alone.** The additional 960 renders agreed on the same checks. Independent review caught eager construction of input requirements on invalid connections. The revised trial preserves the original order of validation. Native and WebAssembly library checks, engine Clippy, 59 focused library tests and 18 Metal checks passed.

We reversed build order and repeated after a noisy first comparison. Across eight pairs of blocks, each build contributed 32 measured samples per case. The initial Merrill patch went from +7.7% in the first comparison to −1.7% overall. Classic adaptive went from +6.1% to near even. The largest remaining increase in pooled medians was the initial Quattro adaptive render, 196.6 vs 191.1 ms (+2.9%). It was slower in five of eight pairs, with a median paired difference of +0.7%. Recheck that case against main with matched memory measurements. This is enough evidence to propose the boundary. Performance acceptance is still open.

**Independent review found three issues before moving execution.**

1. The prototype sized a reduced primary output correctly during planning but inherited the input size during dispatch. A 129 × 97 sensor input at divisor four planned 9,900 bytes and declared 150,156. Using the operation’s output size and the existing pool scale and view mapping matched the current shader path exactly for 33 × 25 whole and 29 × 22 windowed results. A temporary adapter supplied the mapping. Require one declaration per output for sizing, allocation, scale and view before generalising.
2. The existing planner tracks the adaptive fit table as 16 bytes per input pixel. At 1200 × 800 it counted 15,360,000 bytes for a 60-byte result. Releasing that count after the last read can understate later demand. Test a subsequent allocation, then reconcile the exact result, uniform uploads and scratch charges across estimates, learning and release. No allocation policy changed in these trials.
3. Quattro phase extraction writes both buffers even when a caller wants only RGB or blue. On this input the buffers were 64,862,208 and 86,482,944 bytes. Supply demand per output before dispatch. Charge unavoidable writes even if discarded. Verify single outputs, both, partial cache hits and triplets against the ledger before changing retention.

### First engine change

The owner approved moving graph traversal into a dependency-free engine crate. The [implemented map](../docs/interactive-rendering-architecture.md#from-a-host-to-a-photograph) describes the split. The graph builder now records dependencies from the same declarations it validated. The reverse walk borrows each output’s reads. Neither operation needs an extra copy of those declarations.

The library retains sampling transforms, window selection, recipes and dispatch. Preserve early sensor reduction, native patch eligibility, whole fallback at reduced scales, checkpoint choices, memory accounting, retry and submission overlap.

**Verification against main at `5d1f44bf` on an M1 Pro.**

- All 32 processor graph tests passed before and after simplification. Two new engine tests check rejection of invalid reads and demand on different grids. Independent review found that editing only the new crate could leave the build marked clean. The new build identity test reproduced it. Watching the engine source fixed it and all six identity tests passed.
- All 62 jobs in the macOS change gate passed, including the browser, GPU, original-file and native GUI checks. Fifteen additional Metal tests passed, including authored rotations, regional versus whole output, exposure reuse and TIFF export. Formatting, Clippy for the two affected crates and documentation checks passed.
- Repeated the [six workflows](#processing-and-engine-crate-trials) in temporary release builds with identical measurement hooks. Across 12 pairs of blocks, all 1,440 renders including warmups agreed on displayed bytes, dimensions, operation order and retained cache bytes. The largest increase in pooled medians was Classic adaptive tone at 52.55 vs 50.93 ms (+3.2%). The initial Merrill patch went from +8.1% in the first four pairs to −1.7% overall. Quattro adaptive was 134.78 vs 134.96 ms on the first render.
- `coordinate.py compare --memory --trials 6` passed against main for `latency-initial-1`, `latency-warm-edit-quality-1`, `latency-cache-workflow-2` and `latency-warm-edit-8`. All peak memory differences were within 1.5%. Editing eight photos took 33.0 vs 27.1 ms. A repeat with `--fresh-base --trials 12` measured 32.4 vs 30.4 ms. Both increases were below the harness’s 20 ms floor. Recheck that workflow on the next engine change.
- The full release inventory and Windows and Linux runs remain outside this macOS slice.

**Owner check.** On a Merrill or Quattro photo, edit exposure at Fit, zoom to native size, pan, move the loupe and return to Fit. Compare the crop, detail and response with main. After owner testing, review output geometry and allocation before moving node execution. Review the [spatial change](#proposed-first-spatial-change) separately before changing which work runs.

### Merrill reduced patches

The [regional contract](../docs/specs/processing-graphs.md#regional-demand) needs both the working scale and the origin of the first complete cell. In the rotated Merrill fixture `blue-parking-sign.x3f`, dividing the shown width of 3,136 by eight predicts 392 samples. The camera window starts four native pixels inside a cell on that axis. Keeping whole sensor cells yields 391 samples. Map coverage using the family’s actual grid and orientation.

Two temporary Metal paths kept early sensor reduction. One framed a patch from the full reduced RGB frame. The other propagated demand backwards and used the existing patch storage plan on the reduced grid. For a 97 × 83 displayed patch at quarter scale, the second ran colour conversion, sharpening and tone on 89 × 103 stored samples including support, compared with 1,200 × 800 in the first. A warm exposure change ran Tone alone. Initial calibration and repair still covered the native sensor. This demonstrates less downstream work, with no timing claim.

At half, quarter and eighth scale under Quality, all 90 displayed patches and 12 whole continuations matched their whole-render counterparts byte for byte. The checks included edges, pans and exposure edits. Of the patches, 60 used retained reduced inputs with zero retained source bytes, with reconstruction both off and on. The two existing family patch and working-scale checks also passed. Scope was one colour original with its recorded orientation. Authored transforms, Speed, requests entirely outside surviving cells and compact upstream execution remain unverified.

### Comparing the three families

Classic pools signed samples from the photograph’s edge. Merrill and Quattro keep complete cells on the sensor grid. On `dp2-quattro.x3f` the four-pixel offset at eighth scale leaves 451 rows, one fewer than division alone predicts. On that normal-resolution original the RGB and mask grids have half the blue grid’s width and height at half scale and match it at quarter and eighth scale. A fixed ratio would address the wrong samples.

The Classic original’s crop aligns to multiples of eight. It cannot distinguish the two conventions. A synthetic Classic window of 261 × 187 starting at (3, 5) separated them. Across four rotations and three scales, all 96 mapped rectangles agreed with enumerating intersecting whole cells, including rectangles that missed every cell. The host behaviour for those misses remains open. Quattro LOW uses equal component grids even at half scale and still needs its own original-file check.

One mapping from oriented native coverage to the family’s complete cells worked for all three. Classic reused Merrill’s framing. Quattro could narrow its final crop or cut all five inputs before reconstruction, preserving alignment and filter support. Both kept the existing sensor reduction. The combined Metal run passed seven tests. It repeated the Merrill checks above and added 60 Classic patches on `dp1.x3f`, 90 Quattro patches and 30 whole continuations. All matched the displayed bytes of ordinary whole renders. Both additional cameras used retained reduced inputs and tested default and Universal sharpening.

An optimised M1 Pro Metal screen alternated strategies over eight measured rounds after warm-up. Each started with a fresh prepared reduced photo. Timers included GPU completion and excluded preparation, display and readback. Each result was checked against the matching whole pixels. These are median milliseconds for half-scale Quattro with a 97 × 83 patch, a move from quarter-frame to centre, an exposure change from +0.50 to +0.75 EV and a return to the whole photo.

| Execution | First | Pan | Edit | Whole again | Median sequence |
| --- | ---: | ---: | ---: | ---: | ---: |
| Whole request at every step | 120.2 | 3.8 | 5.0 | 5.4 | 133.8 |
| Frame the patch on whole storage | 116.5 | 2.9 | 2.7 | 2.8 | 124.8 |
| Narrow the final camera crop | 107.1 | 86.0 | 2.4 | 11.1 | 205.2 |
| Cut before reconstruction | 48.0 | 19.0 | 2.4 | 97.9 | 166.8 |

The late cut repeated whole-grid reconstruction on a pan. Median retained GPU cache after returning to the whole rose from 182 to 275 MiB. The early cut deferred work until the return. At quarter scale the median sequences for whole requests and compact storage were 60.6 and 75.8 ms on Quattro, 16.7 and 19.1 ms on Merrill and 9.1 and 12.4 ms on Classic. These are isolated engine requests in one experimental build. The control resubmits even when a GUI could just move a texture. No peak memory, concurrent scheduling or comparison with main is implied.

A separate run made a patch view at delivery from the unchanged reduced render. It reused the GPU buffer and set the crop and sampling offset on the result. All four cases matched the whole pixels and retained cache sizes. Median sequence times for whole requests and this view were 141.1 and 141.9 ms on half-scale Quattro. Compare within runs because the timings drifted. The view experiment used interior rectangles and the recorded orientations.

### Native handover

A Metal trace on the same three originals covered 36 native requests. It compared `linear.base`, a fresh final and a retained final after the exposure edit, each with default or Universal sharpening, whole or requesting a 256 × 192 patch. Merrill and Quattro returned patches. Classic returned the whole photo. All named bases stopped before the response. Each warm edit executed only the response and any output alias. This checked execution and view dimensions. The [handover](../crates/foveonic/src/render/recipes/handover.rs) already owns the shared edits, optional delivery resize and response order.

| Family | Input to shared edits | Response after an exposure edit |
| --- | --- | --- |
| [Merrill](../crates/foveonic/src/render/recipes/merrill/photographic.rs) | Linear frame, nominal white 4095, guide white 4096. Working density or unit density on a native patch. | Tone in both cases. |
| [Classic](../crates/foveonic/src/render/recipes/classic.rs) | Photograph alone, signed signal unit for both whites, working density. | Fused signed photography by default. Linear signed response with Universal sharpening. Saturation belongs to the response. |
| [Quattro](../crates/foveonic/src/render/recipes/quattro.rs) | Cropped codes, linear code white for both whites. Density follows actual output relative to native, or one on a native patch. | Code response by default. Linear code response with Universal sharpening. |

The shared path builds a Dehaze basis on demand from monochrome or the family response’s matrix and common luminance weights. The Classic and Quattro probes checked colour and monochrome under Quality and Speed. Asking for an Auto estimate at zero preserved final pixels. Freezing the estimate at amount 35 preserved the corrected pixels. Explicit analysis agreed with the estimate. Disabling Corrections suppressed the optional estimate.

On Classic, requesting `dehaze.analysis` alongside `final` selected the shared path. It stored 2,640 × 1,760 instead of 2,688 × 1,792. The 2,640 × 1,760 displayed samples matched exactly in both Quality colour and monochrome. Check view and storage separately. Keep ordinary final requests on the fused path when the estimate needs a companion graph.

**D1 proposal.** Resolve the optional estimate output in [recipe construction](../crates/foveonic/src/render/recipes/mod.rs) once per built graph. Use the same selection in sensor preparation and [artifact planning](../crates/foveonic/src/render/artifacts.rs). A patch rebuild must resolve its own IDs. Keep explicit output order, duplicate rejection and access to the estimate when it is also an explicit target. Recheck native, reduced and regional requests before moving any camera dependency.

### Tone allocation

The [allocation estimate](../crates/foveonic/src/render/allocation.rs) calls the [executor](../crates/foveonic/src/render/execute.rs) for the RGB output, curve and uniform sizes. The [GPU context](../crates/foveonic/src/gpu/context.rs) charges allocations, transfers the returned buffer to `tone.rgb` and caches the immutable curve upload. Keep those ownership transfers in the engine. Move the size declaration with the operation. Preserve the key’s curve and exposure inputs and the graph’s input identity.

On a fresh Metal device a 128 × 96 linear RGB input and 65,536-entry curve reserved 147,456 output bytes and 262,176 temporary bytes. Both dispatch paths reported 409,600 bytes of peak node charges on first use and 147,488 on repeat. Live buffer and ledger charge counts changed together through output release. This synthetic check measured node charges only. It does not settle the [mixed-camera allocation retry](./one-memory-ledger.md#recheck-after-reducing-quattro-working-memory-2026-12-12) or justify changing admission.

### Proposed first spatial change

Move the calculation of covered cells into one shared function. Each family supplies the complete cell window it already computes. Derive the first complete cell’s offset in oriented native pixels from this window and the photograph. Subtract it before [Scale::bounds](../crates/foveonic/src/render/scale.rs). Keep padding in working pixels on `WorkingGrid` and the patch storage origin on [Sampling](../crates/foveonic/src/image.rs). Use that same coverage calculation to plan demand and frame results. Keep filter reach and alignment on the operation. The execution planner can satisfy a rectangle from valid whole storage without changing the requested samples.

Preserve current native eligibility, reduced whole fallback and checkpoint policy in the structural move. Discard the prototype switches. The compact strategies slowed pans or the return to whole. Before enabling reduced patches, test authored transforms, Speed, requests outside surviving cells and repeated motion under memory pressure. Include return to whole and measure the full workflow against main. Complete the D2 allocation review before changing execution.

## Evidence for each handoff

| Change | Focused evidence | End-to-end evidence |
| --- | --- | --- |
| B | GUI field, editing runtime, panel and sidecar tests. Core controls, settings and CLI options. | Mixed-family selection, drag, paste and reopen. Compare `latency-slider-drag-2` and `latency-warm-edit-8`. |
| V | [Photo plan](../crates/foveonic-gui/src/rendering/view_plan_test.rs), [viewport plan](../crates/foveonic-gui/src/rendering/viewport_plan_test.rs), [image retention](../crates/foveonic-gui/src/rendering/rendered_test.rs) and [late replies](../crates/foveonic-gui/src/rendering/coordinator_test.rs). | Zoom and loupe pans, switching views and scopes. Compare `latency-cache-workflow-2` and affected interaction workflows. |
| D and A | [Patch comparisons](../crates/foveonic/src/render/recipes/patch_test.rs), original-file render checks and [scheduler retries](../crates/foveonic/src/render/scheduler_test.rs). | Matched whole, region and export outputs. Measure cold and warm work, time until the last photo updates, progress during continuous edits and peak memory. |

Use the [test inventory](../docs/testing-coverage.md) and its pinned fixtures. Run focused tests and lints on the integrated implementation. Get independent review and address its findings before long checks. Follow the [comparison procedure](../docs/testing-coverage.md#compare-two-builds) against main on one trusted host for affected workflows. Include `--memory` on macOS for memory changes. A scheduling change needs evidence of work in flight and waits. The [event observation gap](./app-event-stream.md#why) can make retained-memory samples one trim early.

Report the base and candidate, inputs, commands, results, removed decisions, owner test and any unavailable checks. Compare failures against the [known baseline](./architecture-consolidation-remaining.md#failures-that-predate-the-round). Keep structural changes pixel-identical under the existing checks. Bring any intentional visual difference or measured trade-off back for review. Run the integrated change gate and broader native and original-file suites at the checkpoints in [contributing](../docs/contributing.md#run-checks).
