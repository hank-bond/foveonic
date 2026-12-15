---
summary: "Pilot the render node contract on three operations before moving each node’s decisions into its own module."
---

# Self-contained nodes

**Next** — Check [allocation coverage and the render-worker workload](#before-piloting-tone) before moving Tone execution.

**Review goal** — The pilot covers Tone, a halo filter and a scratch user. Compare output, identity, reach, inspection and charges before deciding whether to migrate another domain.

Implements [render nodes](../docs/specs/render-nodes.md). Related: the [memory ledger](./one-memory-ledger.md), which admits work against memory learned per node, and the [general raw editor](./general-raw-editor.md) item 3, steps with methods. This plan does not authorize implementation.

The [port pilot](./refactor.md#node-ports-and-grid-inheritance) covers declarations and geometry. The execution pilot above remains separate. Pooling and phase extraction now supply their own ports. Other declarations share one [operation match](../crates/foveonic/src/graph/ports.rs).

## Before piloting Tone

The [per-node measurements](./one-memory-ledger.md#learned-per-node-estimates-2026-12-10) cover cache movement, supersession and switching on a Mac and a 6 GB GPU. The [mixed-camera replay](./one-memory-ledger.md#recheck-after-reducing-quattro-working-memory-2026-12-12) exercised driver retries on sensor uploads and phase extraction. Neither identifies the six render-worker tests that [failed in sequence](./one-shutdown-owner.md#open-issues) on the Linux shutdown draft. Recover the test list and order if possible. Check the sequence on the base build before attributing failures to memory or the node contract.

[Tone](../crates/foveonic/src/render/execute.rs) requests an RGB output, a shared curve and one uniform. The initial estimate reserves all three. Check a fresh curve and a reused curve against the run’s attributed bytes at two scales. Record which storage the node owns and what stays live across runs. Keep the [eight-photo edit](./refactor.md#node-ports-and-grid-inheritance) in the comparison.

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
- [ ] Pilot the contract on Tone, a halo filter and a node with scratch buffers. Review it before migrating more.
- [ ] The identity graph pass, its cache identity forwarding and the structure-not-value gates, with the neutral-controls conformance test.
- [ ] Several-tick execution, with ColorField as the first user and an old-versus-new byte comparison.
- [ ] Move BlueDespeckle's Reject mode into the tests.
- [ ] Migrate nodes one domain at a time: split the mode variants, make the two merges, declare outputs and fix the extent and key defects as each node moves, and prove each domain byte-identical. Decide what retained accounting the contract keeps. Keep profile `kind` strings stable or update their readers.
- [ ] Delete the execution match, the per-variant matches and the central kernel list.
