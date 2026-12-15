---
summary: "Design decisions from the refactor discussions, with proposed mechanisms and open choices separated from agreed responsibilities."
kind: explanation
---

# Architecture direction

Start with the [product priorities and four principles](../../plans/roadmap.md#product-direction). Preserve the fast paths and isolate the decisions that make them work. A useful test is how many independent decisions must change to let the loupe use the same rendering machinery as zoom.

**Agreed** describes direction from the owner. **Proposed** records a way to achieve it that still needs review. **Open** identifies a decision or experiment to revisit. Future features test the design without adding work to the current refactor. The [running application](../interactive-rendering-architecture.md), [proposed module layout](./boundaries.md) and [migration plan](../../plans/refactor.md) answer different questions.

## Hosts and photographic work

**Agreed.** Build the editor around the photographer’s own workflow. Share reliable rendering, scheduling, memory management and photographic editing capabilities with headless callers. A fork should be able to concentrate on its own workflow. Source-level extension and rebuilding with additional nodes are sufficient. Defer runtime plugins, independently packaged camera support, a general compute product and an SDK.

The GUI owns interaction, selection, culling and presentation. Core supplies photographic facts and operations. For example, the browser can infer bursts from capture metadata, collapse groups and choose thumbnails. The engine schedules independent photo requests within its memory budget without knowing what a burst is. A merge would explicitly consume multiple inputs.

**Agreed direction.** Photographic work should be accessible without operating the GUI. A headless caller should be able to discover controls, change a photo’s saved settings and request pixels or an export. This is a design constraint for shared capabilities. Adding CLI commands is separate work.

**Proposed.** Treat a recipe as the common language of the GUI, CLI, Finder conversion and automation. Machine-readable input and results would help scripts, agents and assistive tools. Driving a live window is a separate, lower priority question. Keep the CLI syntax, transport and any agent protocol open.

**Agreed.** Core can provide efficient readers, decoders, encoders and writers. Hosts decide when to read or publish, which destination to use and what result they need. Quick Look can consume pixels in memory. A conversion can use file operations without requiring each caller to implement streaming. Keep acquisition and decoding outside the rendering graph. The graph starts from decoded data and can use metadata.

## From a gesture to a recipe

**Agreed.** Use typed Rust values internally and portable control identifiers at external and serialization boundaries. Keep one description of meaning, availability, limits and defaults. Hosts choose presentation and interaction. A GUI can group controls differently from the CLI. Editing one photo uses the same operation as editing a selection. Range displays and mixed choices belong to the editor.

A control can feed several nodes. Exposure can affect tone as well as gain. A gesture can change several controls. A master detail slider could adjust four values, or a contrast gesture could adjust several tonal ranges. The underlying values must remain individually editable.

**Proposed.** Treat a convenience gesture as a producer of ordinary changes. Decide whether to expose it to other hosts when a second caller needs it. A pipeline can pass typed values to nodes directly. A subscription system and a second dynamic settings store are unnecessary for those examples.

**Agreed.** Preserve the difference between a relative drag, an absolute assignment and transferring an automatic choice. Core interprets photographic values. The GUI supplies gesture and target context. In a bracket, Auto exposure can undo each capture’s compensation for viewing. Saving the computed EV would lose the choice. Metadata can resolve some values immediately. Others depend on image analysis.

Keep prior photographic choices through [saved-file migrations](../specs/saved-file-migrations.md) when defaults change. Preserve the meaning of omissions and explicit Auto. The [current sidecar](../specs/editing-sidecars.md) saves all photographic controls after the first edit. A future sparse recipe would need a rule for earlier defaults. Algorithm improvements can change the appearance slightly under [photographic review](../specs/camera-pipelines.md#decisions). Maintaining every historical shader is outside the goal.

## Layers and multiple originals

**Agreed direction for later.** Keep processing order fixed. Use a permanent unmasked base layer and relative adjustments on additional layers. A +0.5 EV layer over +1 EV gives +1.5 EV at full coverage. Changing the base to +2 EV takes that area to +2.5 EV. The profile belongs to the photograph. Aim for familiar photographic controls wherever layering makes sense.

Each additional layer owns one mask. Copying it to another layer makes an independent copy. The application creates and edits masks, including inversion and feathering. Downstream rendering consumes coverage regardless of how it was made. Keep efficient storage for masks and mask history open. Ten layers should not force ten persistent full-resolution bitmaps by design.

**Open.** Establish expected pixels at partial coverage and for neighbourhood operations before comparing independent developments, blending at affected operations and spatially varying parameters. A cheaper implementation can give a different result. Compare on photographs before committing to one. Keep HDR and panorama inputs possible. Whether a merge stores a baked image or a reproducible composition remains open. General compositing and user-editable node order are outside current scope.

## Camera capabilities and the graph

**Agreed.** Families provide their own processing and controls. Compose those with shared photographic operations. Aim to share dynamic range, adaptive tone, colour and saturation after reconstruction into suitable linear RGB. A camera-specific matrix, tone table or profile may be data for a shared operation. Preserve the [response order and geometry](../specs/pipeline-handover.md) until photographic evidence supports a change. A developed RGB input could enter at an appropriate point in working precision. Converting an 8-bit input cannot recover lost latitude.

**Proposed.** Derive the controls a host can discover from the composed family and shared steps. Test one family-specific choice and one shared adjustment across a mixed selection. Avoid requiring every family to repeat every shared control. Static Rust composition is a candidate. Exact registration, colour representation and any LUT adapter remain open.

**Agreed.** The pipeline author chooses which results belong together. The [graph](../specs/render-nodes.md) validates compatible typed ports. Sparse and dense masks require different representations. Two histograms with the same representation can connect even if choosing the wrong one produces a poor photograph. A node knows its inputs and declared outputs, never the identity of a neighbouring operation. The execution engine needs no category for finishing.

A node owns its algorithm, shaders, configuration, output geometry, dependencies, spatial reach and tests. Each output type defines the storage layout and byte length for the declared dimensions. A fixed table can have the same length at every scale. The engine provides storage through the execution context and accounts for it. The scheduler uses the estimates to decide which work fits. The [node contract](../specs/render-nodes.md#ports-and-outputs) applies to primary and side outputs alike.

A connected group can expose a single result. **Proposed.** Use ordinary functions to add those nodes to one flat graph. The scheduler can see reusable intermediate work without a second nested execution model.

**Agreed.** A requested output can be an image, a mask, a scalar estimate, a histogram, a table or regions of interest. For example, requesting focus information alone should run only its dependencies. A small result still needs correct input identity. Its storage cost can differ greatly from a photograph’s. Defer particular analysis features and retention rules.

**Agreed.** Every node accounts for regional demand. Propagate the requested area backwards through pointwise operations, filter margins and transforms. Declare genuinely global inputs explicitly. A local patch can need a reduced whole image for analysis. Test matching pixels against a whole render and verify bounded work where possible. The same principle applies to a loupe, a zoomed region and a future eye crop.

## Demand and delivery

**Agreed.** The host describes wanted images, coverage and priorities. Changes to that declaration drive work. For zoom, it can declare a visible patch and lower-priority whole image together and composite results as they arrive. The engine chooses execution order. Durable exports survive view changes. A consumer’s name has no effect on the photographic computation.

**Proposed.** A single reconciliation operation could compare current demand with queued work, running jobs and available results. Reuse or reprioritise useful work, retire obsolete work and request missing inputs. The GUI retains placement, workflow and the final decision to display a result. A stale completion may contain useful pixels without settling the latest request.

**Open.** Where should reconciliation live? Today the GUI coordinator does much of it. Test whether core can own the work decisions without acquiring view concepts. Compare that with keeping the coordinator host-side over existing scheduler operations. Trace replacement during a pan, a late reply after switching photos and an export continuing alongside both. Require one owner for each decision. Decide before moving code. Declaring both requests together does not require starting both immediately. Preserve existing refinement eligibility until separately reviewed.

**Agreed.** **Agreed.** Share delivered images by content and geometry across tools. Include source version, edits, calibration, sampling and requested precision in compatibility. Keep presentation and delivery order distinct from pixel identity. An unplaced lens still needs geometry. Core defines crop and rotation for accurate rendering and export. The GUI handles gestures, texture transforms and composition.

**Agreed.** Keep a shared GPU device and ordered queue. Core can produce a texture directly. The GUI controls how long displayed textures live. Account for external use without double counting shared allocations. Engine checkpoints can be discarded and recomputed without changing the result. The exact accounting interface and treatment of optional retained images remain open.

## Choosing a refactor design

**Agreed.** The return on this work is faster feature development. Start by completing and isolating the responsibilities in the existing design. Preserve the behaviour and performance that matter to callers. [Simplify both sides of a boundary](./principles.md#test-an-abstraction-by-simplifying-its-callers) as part of the same slice. Internal steps, including how a node computes its results, can change. Before dropping a result, check downstream users, inspection, automation and documented requirements. Resolve any change to a supported result with the owner. Keep larger independent redesigns in their own slices.

Judge a design in this order.

1. Preserve photographic behaviour. Keep structural moves pixel-identical and apply existing rounding tolerances only where the relevant checks allow them. Review any intentional visual change separately.
2. Protect latency, throughput, GPU utilisation and memory on the workflows that change. Investigate a repeatable regression before accepting a trade-off. A gain elsewhere cannot cancel a regression in an important workflow.
3. Among designs that meet those constraints, prefer the simplest ownership and dependency direction. Check how many places a future feature would have to change.
4. Welcome incidental speedups. A migration needs no speedup to justify it. Avoid extra machinery whose only benefit is winning a benchmark.

Use the [migration loop](../../plans/refactor.md#migration-loop) for each responsibility we move. A lightweight prototype comparison can expose risks. Validate the integrated implementation against main before closing the slice.

## Performance and reuse

**Agreed.** Core supplies generic priority tiers. Each host maps its workflows to those tiers. Choose the number of tiers and fairness policy from measurements. Preserve GPU saturation and overlap. A scheduling decision need not add a completion wait. For multi-edit, minimise time to the last updated photo and show results as each arrives. During continuous edits preserve visible progress and converge on the latest request. Measure fairness and cancellation on actual workflows.

Keep the graph GPU-oriented. CPU preparation and decoding can share worker capacity across photographs. The right division of CPU work and any need for CPU nodes require evidence. Avoid a worker pool per operation.

A change invalidates a computation through its effective inputs, including the control values it uses, upstream results and relevant geometry. The change propagates to consumers of changed results. A saturation edit should leave unchanged sensor reconstruction reusable without a special rule for saturation. A UI label change can require saving without changing any pixels. Eligibility for reuse is independent of whether memory policy kept the result.

Prefer simple checkpoint rules. Use measured recomputation expense and actual use on the device when assessing retention. Node authors should not need to tune eviction. Consider contained regions when coverage and sampling agree. Defer stitching partial overlaps and new cross-scale reuse. A simple implementation may justify a small measured latency cost. Report the trade-off for review. There is no preapproved regression threshold.

**Proposed.** Keep scheduling, waiting and retention decisions local enough to change one policy without changing photographic algorithms or GUI features. Compare cold and warm work, memory pressure, throughput and interaction latency before replacing a working policy.

## Sessions and observation

**Agreed.** The [session contract](../specs/session-history.md) distinguishes portable photographic work, restored workspace state, disposable indexes and two histories. Application undo includes selection and choosing an earlier photographic state. The history panel survives reopening. Application undo starts empty.

**Proposed.** Let headless editing share photographic persistence. Keep action ordering, persistent history and runtime observations distinguishable even if they share a transport. The [event stream](../../plans/app-event-stream.md) is an option for observing results in order. Test the timing problem before introducing infrastructure.
