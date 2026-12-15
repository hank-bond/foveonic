---
summary: "Pilot the render node contract on three operations before moving each node’s decisions into its own module."
---

# Self-contained nodes

**Next** — The [three-node D2.4 pilot](#production-pilot) is ready for owner testing. Review [D2.5](#d25-writes-and-delivery) next. The [D2.3 helpers](#d23-implementation) landed in `5474f849`. The [Linux render-worker workload](#allocation-coverage) remains open.

**Review goal** — The pilot covers Tone, a halo filter and a scratch user. Compare output, identity, reach, inspection and charges before deciding whether to migrate another domain.

Implements [render nodes](../docs/specs/render-nodes.md). Related: the [memory ledger](./one-memory-ledger.md), which admits work against memory learned per node, and the [general raw editor](./general-raw-editor.md) item 3, steps with methods. This plan does not authorize implementation.

The [port pilot](./refactor.md#node-ports-and-grid-inheritance) covers declarations and geometry. Pooling and phase extraction supply their own ports. The [operation match](../crates/foveonic/src/graph/ports.rs) now also forwards the three execution pilot declarations.

## Shared execution helpers

At `8d5a869d` the executor handles 116 variants in 108 match arms. A static survey followed calls into processing modules, including composite operations. The groups describe the most involved path identified for each variant. They count neither frequency nor elapsed time.

| Host control flow | Variants | Examples |
| --- | ---: | --- |
| Source transfer, imported image, alias or copy | 7 | Source can widen samples during upload. ImageRegion copies rows. |
| At most one processing dispatch | 53 | PhaseExtraction writes two buffers. Monochrome chooses a kernel by stage. |
| Several passes in an explicit sequence | 31 | PurpleFringe calls one helper three times. ChannelNoise composes filters. |
| Passes repeated across levels, batches or refinements | 24 | Local Contrast iterates over bands and axes. Adaptive Tone refines the response. |
| Solver iterations depend on GPU feedback | 1 | Color Field reads convergence between batches. |

The following patterns overlap. In the executor, 33 arms compare an inherited extent to a prepared extent, 28 forward the GPU context, first input buffer, prepared parameters and profile, 20 assemble side output values, and seven call the rewrite or last-reader helpers. Together they touch 55 arms. The four-argument call alone spans 15 single-pass and 16 multi-pass variants.

Agreed order for D2, with separate comparisons and reviews at each step:

1. **D2.3** — Share recurring mechanical work. Keep the graph, algorithms, scheduler and execution structure intact. Compare small helpers on the same callers and preserve photographic bytes, ownership, profiling and timing.
2. **D2.4** — Pilot node-owned execution with Tone, a spatial filter and a scratch user. Compare ways of supplying the context using what remains after D2.3.
3. **D2.5** — Test declarations for facts needed before execution, starting with the distinction between required outputs and unavoidable writes. Compare the simplest working imperative approach. Keep the learning rule unchanged until reviewed.
4. **Stress-test the contract** — Try nodes with different read footprints per output, rectangular storage, buffer reuse and complex control flow. Revisit the contract if migrating a node forces unrelated changes elsewhere.
5. **Migrate the remaining nodes** — Once typical migrations follow the same pattern without further design decisions, divide independent groups among agents. Keep one owner for shared engine changes.

**Later** — Test suspension within Color Field. The scheduler already steps between nodes. The solver currently reads back convergence after batches of up to 16 iterations. Let the node keep solver state and let the scheduler use the wait for another job where possible. Preserve cancellation, memory attribution and the existing arithmetic. Publish outputs and retire inputs only on completion. A wait to release reconstruction storage in ResidualRgb is a different problem.

### D2.3 trials

We used three isolated builds alongside `8d5a869d`. Each ran the same 33 focused release checks on Metal. The [seven workflows](./refactor.md#output-geometry-and-memory-estimates) ran in four blocks per build, reversing the order and rotating the starting build. Each block included one warmup and four measured photo and edit pairs per workflow.

| Trial | What worked | Limit |
| --- | --- | --- |
| Fixed bindings and one result constructor | CodeGain and ExtractBlue shared bindings despite returning different sample types. MaskImage exercised row padding. All 24 side value constructions used the same metadata. | The binding order only fits a subset. A constructor alone leaves each caller deciding when to publish. |
| One profiled dispatch with caller-supplied bindings and a side output helper | The same call worked with a single plane, two planes in PhaseExtraction and three in HlpCalibration. A common publication check handled kernels that always write sibling buffers. | A projected inspection output can cost another dispatch. Its demand check must precede that work. |
| Local extent and rewrite helpers with declared output allocation | A single comparison covered 29 checks. Color and SharpSignal already had exact lengths. | An initial mechanical edit also picked up the check of both RGB and gain extents and failed to compile. Keep compound comparisons local. The rewrite wrapper needed an indirect call to pass four different closures to an existing helper. |

All builds passed the checks. Across 1,120 renders, displayed pixel hashes, dimensions, operation order hashes and retained cache bytes agreed. Each build also matched the same 35 pooling, side output and partial hit records. In the first two blocks the initial Merrill patch was 25.2 ms slower with fixed bindings. The four-block median reversed that difference. The first Quattro Strong render stayed slower across all three trials, 179.5 ms on the baseline against 202.3, 201.2 and 192.0 ms. The largest increase on the edits was 0.69 ms. Recheck the initial render on the integrated build.

### D2.3 implementation

The [GPU context](../crates/foveonic/src/gpu/context.rs) opens and finishes a trace for one dispatch. Ten callers share the 8 × 8 input, uniform and output convention. They pass the logical extent explicitly because sensor pooling may write padded storage. Another 49 callers supply their own bindings and workgroup counts. Algorithms retain their loops, grouped traces and choices about clearing recycled storage. No shader, scheduler or cache policy changed.

The [executor](../crates/foveonic/src/render/execute.rs) builds values with the same scale and view and preserves primary image metadata. It publishes eagerly produced side buffers only when requested after cache cuts. Expensive projections remain conditional. Existing last-reader and rewrite helpers keep ownership and copy reporting. The GPU storage labels for Color and SharpSignal now come from the ports. Their profiling stage names stay the same.

**Independent review.** The reviewer found that Color still recomputed the region dimensions after validation and that the raw tile kernel could share the image helper. Both now use those shared paths. The partial cache test retains each RootDetail output in turn, requests both and verifies that the retained allocation survives and only the missing one is published. The reviewer checked the fixes and found no outstanding code issues.

**Direct comparison with `8d5a869d`.** The integrated build passed 33 focused release checks. All 1,680 renders in twelve pairs of blocks agreed on displayed bytes, dimensions, operation order and retained GPU cache bytes. All 35 additional pooling, side output and partial hit records matched. The initial Quattro Strong gap did not repeat. Pooled medians were 190.23 vs 189.83 ms, with seven pairs slower and a median paired difference of +1.66%. Initial native Merrill patches took 146.35 vs 145.70 ms. The largest increase in the pooled edit medians was 0.003 ms.

**App comparison with main.** On the M1 Pro, the harness classified all five workflows within noise in six fresh trials per build, with memory sampled separately. The quality edit took 16.6 vs 16.7 ms and foreground zoom took 322.2 vs 323.3 ms. The eight-photo edit took 30.4 vs 32.8 ms for the group and 58.3 vs 63.0 ms under pressure. Process peak changed by +26.3 and −15.8 MiB respectively. Keep watching the [eight-photo trend](./refactor.md#node-ports-and-grid-inheritance) through the migration. Initial selection of eight photos took 1049.5 vs 1082.5 ms. In twelve fresh trials per build against the preceding commit `8d5a869d`, the selection took 1058.0 vs 1055.6 ms and the edit took 33.0 vs 32.5 ms. Neither slowdown appeared in that comparison.

**Handoff.** All 62 local macOS change-gate jobs passed, including 341 core GPU tests, browser checks, original files and native GUI scenarios. The tested crate sources agree with the app comparison. Workspace Clippy, formatting and documentation checks passed. The full release matrix was outside this slice.

For owner testing, open a Merrill photo at Fit, drag exposure, switch to a native patch with sharpening and return to Fit. On Quattro inspect the blue plane, switch to RGB and back, then return to normal rendering. Watch for stale content, changed framing or a missing output after switching.

## D2.4 three-node pilot

The [render node contract](../docs/specs/render-nodes.md#ports-and-outputs) needs one answer to three questions. Which data does this operation read, how much of it does it need for a rectangle, and how does it get those values when it runs? The pilot splits those responsibilities as follows.

- **The prepared node** describes named local inputs and outputs in ordinary Rust. The graph can collect types and grids, collect read footprints, or obtain just the handles from the same method. Each handle identifies a port within a node. It holds no graph ID, image or producer.
- **The recipe** passes a prepared node and its connections to the graph. The graph validates the links and returns the outputs of that insertion. Store the prepared value once in `Operation`. Forward to it for declarations and execution.
- **The execution context** lends inputs, exposes demand and allocates typed outputs from their declared sizes. Attach the output slot at allocation. Distinguish fully overwritten buffers from packed masks that require zeros. Leave arithmetic, shader bindings, pass order and scratch within the node.
- **The engine** takes the owned results once the input borrows end. It checks for missing requested results before cache storage and learning, attaches view and scale, attributes storage, preserves cached siblings and retires inputs. D2.4 keeps the current primary and side publication rules, including [the extra RGB result](#d25-writes-and-delivery).

| Node | Declaration | Execution |
| --- | --- | --- |
| Tone | Linear RGB in the selected space, pointwise reads on a retained rectangle, one mapped image on the inherited grid | Read the image, reuse the prepared curve, upload the exposure uniform and dispatch once. The curve is prepared data. |
| SharpSignal | Linear RGB with a halo, one signed detail image | Use the same scale-dependent margin in the footprint and shader parameters. An 8 × 8 request needs 12 × 12 input at full scale and 10 × 10 at half scale away from edges. |
| Highlight Restoration | Corrected RGB, optional clipping information and unfiltered RGB together, restored RGB, coverage and optional flags | Keep the multi-pass algorithm local. Return named buffers. The node knows why clipping data exists. The engine only needs the connections. |

### What changed the proposal

Four isolated designs ran against `5474f849`. Reordering the two optional clipping inputs broke explicit slot constants and prefilled input structs at graph validation. A builder and a macro both followed the new order through a Quattro render and edit. The stored builder grew every node from 448 to 456 bytes on the M1 Pro. The macro introduced special syntax for optional groups. Reuse ordinary Rust declarations on demand. All 2,170 release render records across the comparison and repeat matched on displayed bytes, dimensions, operation sequence and retained cache bytes. Initial render differences changed direction on repeat.

Compile probes caught wrong input kinds and delivery of an image as a mask. Wrapping raw buffers only at return allowed an RGB and mask swap. Typing them at allocation caught it. Both coverage and recovery flags are byte masks, so exchanging them still compiled. The pooled-mask test caught the wrong bytes. Keep behavioural tests for same-type roles. Recipe IDs, configured colour spaces and shader bindings still need checks beyond the Rust type of a local handle.

Independent review found the first combined trial could lose side reads when a side appeared before the last input, panic on incomplete links and look up a side on an unrelated producer. The revision derives shared side reads after all inputs are known, rejects incomplete or duplicate links and resolves outputs through the insertion. It declared the masks before the optional inputs and supplied links out of order. A mask-only demand still reached all three sources. The revision also removed repeated reconstruction of Tone and SharpSignal in the central matches.

### Combined trial checks

The revised prototype passed 820 non-ignored release library tests and 44 focused checks on Metal. Against `5474f849`, all 350 render records per build across the [seven workflows](./refactor.md#output-geometry-and-memory-estimates) matched on displayed pixel hashes, dimensions, operation sequence and retained cache bytes. All 38 output probes, 43 publication combinations and both [request orders](#d25-writes-and-delivery) agreed. A separate audit at two Tone sizes and on Quattro matched six renders, ten memory plans, ten allocation records and the requested, cached and published output flags. This leaves process peaks and full profiling coverage for the integrated build.

On the M1 Pro, four timed blocks per build reversed order within each pair. Each step had 16 measured trials per build. The largest increase in median edit time was 0.013 ms. The largest initial increase was 2.11 ms on dp1 Fit. The initial Merrill patch took 155.7 vs 153.0 ms and Quattro Strong took 191.4 vs 192.9 ms. Recheck initial renders and the eight-photo edit in the integrated app.

### Pilot limits

The pilot covers whole storage with inherited grids and side outputs that share all primary reads. Test different per-output footprints and rectangular storage before expanding it. RootDetail is a useful check because only its detail output needs a halo. Keep the existing typed graph validator and diagnostics. The scratch builds used declared output names for three GPU storage labels. Kernel registration, identity, cache keys and the broader migration remain separate work.

### Production pilot

[Tone](../crates/foveonic/src/nodes/finish/tone.rs), [SharpSignal](../crates/foveonic/src/nodes/finish/sharpen.rs) and [Highlight Restoration](../crates/foveonic/src/nodes/sensor/highlight_restoration.rs) implement [PreparedNode](../crates/foveonic/src/graph/contract.rs). A declaration can produce the existing graph ports, region requirements or just the handles without allocating vectors during dispatch. The recipe wires named inputs. The graph checks completeness and types, including the runtime colour space. The algorithm receives the current buffers and returns typed results. The executor handles publication after the borrows end.

The Quattro recipe prepares restoration once. Only early reduction needs a copy for the second grid. The preview uses that copy for both clipping evidence and working-grid restoration. The GPU context sizes cleared buffers from their output declarations and preserves the original allocation labels. SharpSignal still uses the generic estimate. No shader, scheduling, retention or memory learning policy changed.

**Independent review.** A direct GPU test rejected missing evidence in its own helper and repeated the input order. The graph now exercises the failure, the GPU fixture uses the same named wiring as recipes, and the duplicate input check is independent of sample types. Tone now owns the curve and uniform estimate alongside the uploads. The reviewer rechecked both findings. A partial-hit test retains RGB and each mask in turn, checks the original buffers survive and verifies the other mask’s bytes when it is produced again.

**Direct checks against `885e27fc`.** The release library passed 819 non-ignored tests. Four GPU tests could not initialise an adapter in the sandbox and passed on the Mac with Metal access. All 40 focused checks and three additional Merrill original-file tests passed. The additional cases compared exposure and sharpening with fresh renders, and high-resolution patches with whole-image crops across edits and rotations. Swapping the two clipping input declarations in an isolated build preserved both graph tests and both affected GPU tests.

The instrumented comparison on the M1 Pro passed 44 checks per build. All 910 render records per build across seven workflows matched on pixel hashes, dimensions, executed operation sequence and retained cache bytes. All 38 output probes, 43 publication combinations and both request orders agreed, including the 11 extra RGB publications. At two Merrill sizes and on Quattro, six renders, ten memory plans and ten allocation records agreed. The three nodes kept their shared and nested GPU trace ranges, completion waits and output flags. The trace audit checked attribution and wait presence.

Each of twelve paired timing blocks ran a warmup and four measured pairs, alternating which build ran first. The initial dp1 Fit difference reversed on repeat. The native Merrill patch took 122.82 vs 124.65 ms with five of twelve blocks slower. The Tone-only edit took 1.503 vs 1.498 ms. The Strong Merrill Fit edit took 5.81 vs 6.38 ms. Ten of twelve paired block medians were higher, with a median paired difference of +0.28 ms.

The isolated Strong Fit comparison matched all 512 render records per build. Across four paired blocks the first edit took 7.94 vs 7.30 ms and sustained exposure edits took 7.56 vs 7.75 ms. The small differences did not warrant a production change.

**App comparison against main.** On the M1 Pro, `coordinate.py compare` tested the change-gate snapshot against `5d1f44bf` with `--fresh-base --trials 6 --memory`. All five workflows were within the harness’s noise thresholds. The eight-photo edit took 33.1 vs 32.0 ms for the group and 58.3 vs 58.3 ms under pressure. Peak process memory changed by +10.3 and −21.2 MiB respectively. One-photo initial selection took 151.3 vs 158.6 ms. The Quality edit took 16.6 vs 16.7 ms and foreground zoom in the two-photo cache workflow took 311.8 vs 316.4 ms.

**Handoff.** All 62 jobs in the local macOS change gate passed, including 342 core GPU tests, browser checks, original photographs and native GUI scenarios. Workspace Clippy, formatting and documentation checks passed. The release matrix and the unidentified [Linux worker sequence](#allocation-coverage) remain untested.

For owner testing, adjust exposure and sharpening on a Merrill at Fit, zoom to native detail and return to Fit. On Quattro, switch between blue and RGB inspection, then return to the photo. Check the recovery mask where available. Watch for shifted framing, stale detail or a missing mask. Review D2.5 before changing which results are published.

## D2.5 writes and delivery

A shader may write storage that a request will never consume. Distinguish the outputs needed after cache lookup, the storage the selected passes must write and the results the engine publishes. Cache retention is a separate decision.

In 43 combinations of highlight mode, requested targets and cached siblings, the current executor also published RGB in 11 requests that only needed side outputs. A separate trial filtered that RGB out. The cached siblings still shared their original storage. These are synthetic combinations, not frequencies from a real editing session.

| 96 × 64 Highlight Restoration on Metal, bytes | Current | Publish only missing targets |
| --- | ---: | ---: |
| Live graph storage after mask-only execution and input retirement | 79,872 | 6,144 |
| Cache storage at that point | 79,872 | 79,872 |
| Next uncached full request, learned estimate | 1,297,056 | 338,592 |
| Full request followed by mask only, first mask estimate | 178,848 | 178,848 |
| Measured node peak for that mask request | 258,720 | 258,720 |

The current learner divides 79,872 returned bytes by 6,144 requested bytes. It applies that factor of 13 to future output sizes. Filtering RGB shifts its cost into scratch. Reversing the request order still leaves 79,872 bytes of RGB and flags missing from the first mask estimate. The kernel writes both. Publication alone cannot fix this.

Compare a node declaration of unavoidable writes with the existing imperative calculation. Use both request orders, partial hits, scales and recycled buffers. Include NoiseBase, which already skips some work. Record requested, written and published outputs alongside actual allocation and time. The green mask is complete in the preparation pass. Measure how often it is needed alone before considering an early exit. Preserve the current learning rule and dispatch sequence until separately reviewed.

## Allocation coverage

The [per-node measurements](./one-memory-ledger.md#learned-per-node-estimates-2026-12-10) cover cache movement, supersession and switching on a Mac and a 6 GB GPU. The [mixed-camera replay](./one-memory-ledger.md#recheck-after-reducing-quattro-working-memory-2026-12-12) exercised driver retries on sensor uploads and phase extraction. Neither identifies the six render-worker tests that [failed in sequence](./one-shutdown-owner.md#open-issues) on the Linux shutdown draft. Recover the test list and order if possible. Check the sequence on the base build before attributing failures to memory or the node contract.

[Tone](../crates/foveonic/src/nodes/finish/tone.rs) requests an RGB output, a shared curve and one uniform. The initial estimate reserves all three. At 409 × 613 and 818 × 1226 the measured temporary peak above returned storage was 262,144 bytes on a fresh upload and 32 on the edit. The node returns its image, and the shared upload cache can reuse the curve while its CPU owner lives. Keep the [eight-photo edit](./refactor.md#node-ports-and-grid-inheritance) in the comparison.

## Survey (2026-12-04, code read, nothing run)

All 115 operation variants and every engine site that singles out a variant were read.

- **At the time of the survey.** Facts were spread across about a dozen methods in `graph/operation.rs`, `graph/reach.rs`, `render/allocation.rs` and the execution match in `render/execute.rs` (about 1,670 lines of arms in a 3,181-line file, 109 arms for 115 variants). Kernels are registered in one ordered list of about 338 entries in `gpu/kernels.rs`, with shared shader code attached by position. ColorField compiles its own in `gpu/field.rs`.
- **Fit.** About 18 variants fit the contract as they are and about 15 more need small changes. The rest differ in the ways below.
- **Modes.** 33 variants switch behaviour on a parameter. 19 split:
  - 9 into chained stages: Monochrome's 7, DirectionalBanding's Tiles, Window, Measure and Correct, OrderedBlueRepair, ChromaRepair, BlueDespeckle's DarkPairs and General, PackedLab, Fppd, calibrated PhaseExtraction, and Encode's resize and encode (open, see the specification). OrderedBlueRepair and Fppd have since split into one operation per stage or plane, so that memory is learned per signature ([one memory ledger](./one-memory-ledger.md#one-signature-per-node-kind-2026-12-10)).
  - 10 into methods of one output: Column, Despeckle, HighlightRestoration by camera and working scale, Multiscale and RowGuard on the native or working grid, NoiseBase, TwoScaleNoise, RawColorBlend and DehazeEstimate.
  - PerceptualGrade's mask becomes its own inspection node.
  - About 12 stay parameters, including RangeReconstruct, Color, Banding, TonalRanges, BlueGuidedReconstruct and Saturation. FixedPointColor, Texture and ColumnGain change only a port type, a layout size or optional inputs and stay single nodes (owner, 2026-12-04).
  - BlueDespeckle's NeighborRange is never a graph node and becomes a helper inside ChannelNoise.
- **Merges.** ToneMask with AdaptiveToneGuide, and PoolSignal with ReduceLayers. ChromaSmooth and CodeChromaSmooth split by algorithm, tapered or recursive, instead of by port type. Other shared bodies stay separate with a shared helper. Four composites (ChannelNoise, TwoScaleNoise, BlueGuidedReconstruct, RawColorBlend) call other nodes' functions and keep doing so through helpers.
- **Outputs.** 22 variants have side outputs, 14 can skip their main output and about 8 have outputs at a different extent from the main one. 16 pass an input through at identity. About 6 rewrite an input in place, including LumaClusters, ChromaClusters, ChromaRepair, Repair, PackedLab and ResidualRgb. The reports disagree on RgbDespeckle.
- **Context.** About 20 arms need more than inputs and parameters: metadata, the preparation store, cancellation, the submission ledger, other nodes' values. About 17 arms are inline in execution, 11 with no node module at all. Node modules make their own profiling traces in 88 files.
- **Outside the nodes.** About 20 sites single out variants: graph validation, working scale and view facts before execution, the interactive cache pivot, edit checkpoint priority, region rewrites (`take_input_windows`, `on_rectangle`), artifact copies.
- **Steps.** About 17 steps have more than one method. Pipelines pick methods five ways today: camera family, monochrome, user method settings, ISO or camera model, and working scale. Methods of one step do not always share an output name or a position: sharpening produces `sharpen.rgb` or `linear.sharpen`, and saturation `saturation.rgb` or `perceptual.rgb`.

## Waits inside nodes

- **ColorField** runs only in Color Field highlight mode. The default is Classic. It reads back several times per render. The counts size its solver buffers, skip work when nothing is clipped, and stop its convergence loops. A GPU-driven version would need about 1 GB of worst-case buffers on a full Merrill photo and tens of thousands of encoded dispatches, and would report errors only after later nodes were queued. It becomes the first several-tick node instead. Today it also yields to display motion before each batch (`before_gpu_step`), compiles its pipelines lazily on first use, and one long submission risks the Windows GPU timeout. Its tests compare against CPU equations within a tolerance, so proving the conversion byte-identical needs an old-versus-new comparison on the highlight corpus.
- **BlueDespeckle** reads back a status only in its Reject mode, which only tests use. Production uses Preserve. Moving Reject into the tests removes the wait.
- **ResidualRgb** waits for reconstruction to retire so macOS releases its scratch memory. It lowered peaks from 2,175 to 2,001 MiB on the sd Quattro and from 2,159 to 1,892 MiB on the DP3 for about 16 ms. The memory ledger takes this over.
- Encode's readback is the export's consumer.

## Identity

26 pipeline sites leave nodes out when controls are neutral, and several nodes check again while executing. The specifications require that neutral operations skip their work and preserve samples. Leaving a node out also chooses routes (the fused or split response on Classic and Quattro, the DNG bake, Merrill's tile reconstruction bypass), prunes masks, guides and whole-photo branches, moves the interactive cache's restart point, and changes reach, estimates and progress counts. This is why identity is a graph pass after building, not a skip during execution. Every node gets its own cache version today, so the passed-through identity is forwarded where versions are resolved, in `interactive::Cache::resolve`.

- **Structure encoded as values.** Section bypass and the tone method are written as neutral values in `processing_settings` and `active_tone_settings`. Pipelines gate on the enable flags and method directly instead.
- **Dead inputs.** At zero luminance cleanup, Ratio and Pattern are dropped as Texture inputs. That is an unread input, not a pass-through, and pruning covers it once Texture declares the inputs optional.
- **Missing declarations.** Dehaze, PerceptualGrade, AdvancedColor, LinearBrightness, LinearLocalContrast, LinearUniversalSharpen, PhotographicTone, Saturation, LinearWhiteBalance and ColorDq have no identity check. Several sensor nodes pass through internally with no pipeline check: directional banding, cell gain, spatial color gain, calibrated defects, red detail and pool.
- **Disagreements.** MonoSharpen stays in the graph at amount 0 and its signal stage still runs. Texture's node-level identity is broader than the pipeline's. The Color Editor node runs at identity when only Advanced Color is active. `linear_edits.rs:1083` and `finishing.rs:38` look like leftovers.
- **Inspection lists** hold a third copy of these checks.

## Defects found

- **Quattro blue memory was planned at a quarter of its size.** Fixed. PhaseExtraction's `sensor.blue` and `extraction.blue`, the blue side outputs of HlpCalibration and SparseRepair, and about ten blue-chain nodes after them were planned at the main output's extent, so the scheduler could admit concurrent Quattro jobs on that underestimate. Each [output port](../crates/foveonic/src/graph/ports.rs) now declares its geometry. Region resolution, memory planning and execution share the same grid calculation. On the synthetic 5888×3672 Quattro, `sensor.blue`, `extraction.blue` and `phase-gain.blue` were each planned at 21,620,736 bytes and rendered at 86,482,944 (`blue_plane_outputs_are_planned_at_their_rendered_size`).
- **Declared extents disagreed with real ones.** Regional demand was safe only because each sits behind a whole-image node or is requested whole. The same declaration fixed PhaseExtraction, HlpCalibration (`hlp.blue` and `hlp.scratch`), SparseRepair, DirectionalBanding and the NoiseBase, Column, Ratio, Pattern and Texture side outputs. ByteMaskDouble, whose output reported its input's extent but held twice its width and height, is gone: residual detail doubles the mask where it reads it ([defect sets](./archived/defect-sets.md)). The [engine](../crates/foveonic-engine/src/lib.rs) now inherits the first connected input’s grid, even for a skipped input or a packed mask. Every port groups its name, type and geometry together.
- **Cache keys.** Several keys leave out the colour space. TransferLinearGain's key is empty. Some parameter keys hold a build-time extent that execution overwrites.
- **Retained accounting.** 64 variants report nothing to `Operation::account`. Most of their prepared data is counted through the preparation store, so the undercount is small. The completeness flag has been discarded since `96c326b`.

Each defect gets a behavioural test before it is fixed.

## Documents to check against the accepted contract

- [Render scheduling](../docs/specs/render-scheduling.md): a job without an estimate running alone, traversal running the next uncached node, supersession seen only at the next node, and the per-tick wait being the only wait, for several-tick nodes and the ledger.
- [Processing graphs](../docs/specs/processing-graphs.md#resumable-execution): a node's own state between its ticks.
- [GPU memory limits](./archived/gpu-memory-limits.md): its GPU limit step and "better per-operation estimates" move to the memory ledger.
- The neutral-value wording in [pipeline handover](../docs/specs/pipeline-handover.md), [detail and noise](../docs/specs/detail-and-noise.md), [color editor](../docs/specs/color-editor.md) and [tonal ranges](../docs/specs/tonal-ranges.md).

## Open questions

Each is settled with the owner before the step that needs it.

- [ ] How chained instances of one node get distinct output names. Today a parameter supplies them.
- [ ] Whether inspection stage lists come from the graph after the identity pass or list every enabled step. The first changes the GUI stage list and the Difference chain at neutral values.
- [ ] How learning works for memory that depends on image data rather than output size, such as ColorField's solver buffers and the tile atlas, and how one observation splits into a per-byte part and a fixed part.
- [ ] Do [fixed scratch and discarded writes](./refactor.md#output-geometry-and-memory-estimates) expose a missing node declaration or a limitation of learning by node kind? Revisit when a node forces special handling or estimates affect a workload. Preserve the current rule pending evidence and review.
- [ ] How a several-tick node sizes its batches from the time budget.
- [ ] Whether splitting the export's resize and encode is worth its extra intermediate buffer.
- [ ] Whether recipe build cost matters once pipelines build every enabled step.

## Steps

- [x] Owner accepted the specification on 2026-12-04.
- [ ] Resolve the open questions that affect each slice before implementing it.
- [x] Fix the Quattro blue extents first, with a test, since admission underestimates them today.
- [x] Attribute each node's allocations to its owner and retag outputs on return. The [learned estimates](./one-memory-ledger.md#learned-per-node-estimates-2026-12-10) include cache, rapid supersession and cached-switch measurements on a 6 GB card.
- [ ] Verify allocation coverage and check whether those runs exercise the original failing render-worker workload. Compare learned and actual peaks for that workload if the evidence is missing.
- [x] Compare port designs and independently review a combined scratch build with Tone, SharpSignal and Highlight Restoration.
- [x] Pilot the contract in production. Check both request orders and the eight-photo workload before migrating another domain.
- [ ] Compare declarations for [unavoidable writes](#d25-writes-and-delivery) with the current imperative calculation.
- [ ] The identity graph pass, its cache identity forwarding and the structure-not-value gates, with the neutral-controls conformance test.
- [ ] Several-tick execution, with ColorField as the first user and an old-versus-new byte comparison.
- [ ] Move BlueDespeckle's Reject mode into the tests.
- [ ] Migrate nodes one domain at a time: split the mode variants, make the two merges, declare outputs and fix the extent and key defects as each node moves, and prove each domain byte-identical. Decide what retained accounting the contract keeps. Keep profile `kind` strings stable or update their readers.
- [ ] Delete the execution match, the per-variant matches and the central kernel list.
