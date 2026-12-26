---
summary: "Design decisions from the refactor discussions, with proposed mechanisms and open choices separated from agreed responsibilities."
kind: explanation
---

# Architecture direction

Start with the [product priorities and four principles](../../plans/roadmap.md#product-direction). Preserve the fast paths and isolate the decisions that make them work. A useful test is how many independent decisions must change to let the loupe use the same rendering machinery as zoom.

**Agreed** describes direction from the owner. **Proposed** records a way to achieve it that still needs review. **Open** identifies a decision or experiment to revisit. Future features test the design without adding work to the current refactor. The [running application](../interactive-rendering-architecture.md), [proposed module layout](./boundaries.md) and [migration plan](../../plans/refactor.md) answer different questions.

## Hosts and photographic work

**Agreed.** Build the editor around the photographer’s own workflow. Share reliable rendering, scheduling, memory management and photographic editing capabilities with headless callers. A fork should be able to concentrate on its own workflow. Source-level extension and rebuilding with additional nodes are sufficient. Defer runtime plugins, independently packaged camera support, a general compute product and an SDK.

The host owns session organization and culling. The GUI owns gestures and presentation. For example, headless code can group photos into bursts using capture metadata. The browser decides how to collapse groups and choose thumbnails. The engine schedules independent photo requests within its memory budget without knowing what a burst is. A merge would explicitly consume multiple inputs.

**Agreed direction.** Expose controls and operations for editing, culling and organizing photos without running the GUI. Keep engine and host capabilities distinct and discoverable. A caller could query unrated photos, request pixels, set a crop and export. Entering crop mode and dragging handles belong to the GUI. A headless workflow should be able to compare focus around detected eyes in a burst and rate the keepers. Start with explicitly invoked scripts. A script could call an external classifier and save selected results as [custom metadata](../specs/session-history.md#opening-a-folder). Defer automatic event hooks.

**Proposed.** Treat a recipe as the common language of the GUI, CLI, Finder conversion and automation. Machine-readable input and results would help scripts, agents and assistive tools. Driving a live window is a separate, lower priority question. Keep the CLI syntax, transport and any agent protocol open.

**Agreed.** Core can provide efficient readers, decoders, encoders and writers. Hosts decide when to read or publish, which destination to use and what result they need. Quick Look can consume pixels in memory. A conversion can use file operations without requiring each caller to implement streaming. Keep acquisition and decoding outside the rendering graph. The graph starts from decoded data and can use metadata.

## From a gesture to a recipe

**Agreed.** Across the GUI, treat a continuous edit as [one gesture](../specs/session-history.md#two-histories). Remember the starting value, update live, then commit once if the value changed or restore it on cancellation. The interaction determines when the gesture ends. How often results refresh is a separate decision.

**Agreed.** Use typed Rust values internally and portable control identifiers at external and serialization boundaries. Keep one description of meaning, availability, limits and defaults. Hosts choose presentation and interaction. A GUI can group controls differently from the CLI. Editing one photo uses the same operation as editing a selection. Range displays and mixed choices belong to the editor.

A control can feed several nodes. Exposure can affect tone as well as gain. A gesture can change several controls. A master detail slider could adjust four values, or a contrast gesture could adjust several tonal ranges. The underlying values must remain individually editable.

**Agreed.** A preset is a partial recipe. It assigns the choices it contains and leaves other controls alone. An action is a script. It can read values, calculate relative changes, assign the results and invoke operations. Scripting language and execution are future work.

**Agreed direction.** Keep the current recipe complete. Represent the inverse of a photographic edit as a sparse partial recipe containing the previous authored values of just the controls that changed. Applying that inverse can produce the redo in the same form. Preserve symbolic choices such as Auto. The caller owns history grouping. Restoring the values requires no knowledge of the gesture, preset or script that produced them.

**Agreed.** Each photograph has an independent recipe. The host translates a relative gesture into changes for each target. A convenience slider that drives four tonal controls saves those four choices. The host reconstructs the slider from them if the mapping permits it. A contrast adjustment with its own photographic effect can instead have its own control, even when one node implements both adjustments. [History](../specs/session-history.md) can remember the action separately. Rendering needs only the source and recipe for photographic intent.

**Agreed.** The recipe stores [photographic intent](../specs/editing-sidecars.md#requirements). Processing resolves it. Model alternatives such as Auto and a manual amount as variants of the control's type, and serialize the choice directly. A control can also carry structured data. There is no need for a general binding system. A host can query a recommendation without applying it.

Resolve a choice where its inputs are available. For example, the family can interpret recorded capture compensation before processing. If a choice depends on pixels, the pipeline can connect an analysis result to a downstream operation or keep the calculation inside one node. An automatic value can depend on other edits without writing back to the recipe.

Keep prior photographic choices through [saved-file migrations](../specs/saved-file-migrations.md) when defaults change. Preserve the meaning of omissions and explicit Auto. The [current sidecar](../specs/editing-sidecars.md) saves all photographic controls after the first edit. A future sparse recipe would need a rule for earlier defaults. Algorithm improvements can change the appearance slightly under [photographic review](../specs/camera-pipelines.md#decisions). Maintaining every historical shader is outside the goal.

## Layers and multiple originals

**Agreed direction for later.** Keep processing order fixed. Use a permanent unmasked base layer and relative adjustments on additional layers. A +0.5 EV layer over +1 EV gives +1.5 EV at full coverage. Changing the base to +2 EV takes that area to +2.5 EV. The profile belongs to the photograph. Aim for familiar photographic controls wherever layering makes sense.

Each additional layer owns one mask. Copying it to another layer makes an independent copy. The application creates and edits masks, including inversion and feathering. A saved mask made from a depth map must survive loss of the map, its cache and the model that generated it. Downstream rendering consumes coverage regardless of how it was made. Keep efficient storage for masks and mask history open. Ten layers should not force ten persistent full-resolution bitmaps by design.

**Open.** Establish expected pixels at partial coverage and for neighbourhood operations before comparing independent developments, blending at affected operations and spatially varying parameters. A cheaper implementation can give a different result. Compare on photographs before committing to one. Keep HDR and panorama inputs possible. Whether a merge stores a baked image or a reproducible composition remains open. General compositing and user-editable node order are outside current scope.

## Camera capabilities and the graph

**Agreed.** Families provide their own processing and controls. Compose those with shared photographic operations. Aim to share dynamic range, adaptive tone, colour and saturation after reconstruction into suitable linear RGB. A camera-specific matrix, tone table or profile may be data for a shared operation. Preserve the [response order and geometry](../specs/pipeline-handover.md) until photographic evidence supports a change. A developed RGB input could enter at an appropriate point in working precision. Converting an 8-bit input cannot recover lost latitude.

**Proposed.** Derive the controls a host can discover from the composed family and shared steps. Test one family-specific choice and one shared adjustment across a mixed selection. Avoid requiring every family to repeat every shared control. Static Rust composition is a candidate. Exact registration, colour representation and any LUT adapter remain open.

**Agreed.** The pipeline author chooses which results belong together. The [graph](../specs/render-nodes.md) validates compatible typed ports. Sparse and dense masks require different representations. Two histograms with the same representation can connect even if choosing the wrong one produces a poor photograph. A node knows its inputs and declared outputs, never the identity of a neighbouring operation. The execution engine needs no category for finishing.

A node owns its algorithm, shaders, configuration, output geometry, dependencies, spatial reach and tests. Each output type defines the storage layout and byte length for the declared dimensions. A fixed table can have the same length at every scale. The engine provides storage through the execution context and accounts for it. The scheduler uses the estimates to decide which work fits. The [node contract](../specs/render-nodes.md#ports-and-outputs) applies to every output.

**Agreed direction.** When comparing designs, consider how a photographer and a coding agent could add a custom Rust and WGSL node in a dedicated source directory and rebuild the app. Favour the same contract as built-in nodes, with clear registration and pipeline wiring that leave engine internals and existing nodes untouched. Runtime loading of shader effects remains an option to explore later. Neither extension path adds work to this refactor.

A connected group can expose a single result. **Proposed.** Use ordinary functions to add those nodes to one flat graph. The scheduler can see reusable intermediate work without a second nested execution model.

**Agreed.** Photographic analysis uses ordinary graph nodes. A requested output can be an image, a mask, a scalar estimate, a histogram, a table or regions of interest. Requesting focus information alone should run only its dependencies. Start with ephemeral results. Revisit persistent caching when measured recomputation costs justify it, using a model-generated depth map as a test case. Reuse depends on the actual inputs and processing method, even for a small result.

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

**Agreed direction.** A photograph refers to its original and owns its authored state. The engine can supply capture metadata, pixels and analysis on demand. Editing with originals offline is outside the current requirements. Use [independent variants](../specs/session-history.md#variants) to test ownership. Defer implementing them.

**Agreed.** The [session contract](../specs/session-history.md) distinguishes portable photographic work, restored workspace state, disposable indexes and two histories. Application undo includes browser selection and choosing an earlier photographic state. The GUI restores viewport editing targets with each edit. The history panel survives reopening. Application undo starts empty.

**Agreed direction.** Keep session editing independent of GUI selection and application undo. The GUI can combine [explicitly targeted edits and selection changes](../specs/session-history.md#two-histories) in one action. Capture the information needed to reverse each successful change where it occurs, including effects on the photograph's history. Applying an inverse can produce redo. The application groups and orders these changes. A photograph owns the consistency of its state and history even when no observer is listening.

**Agreed direction.** Save the [workspace](../specs/session-history.md#session-membership) once on normal session close. Reopen it from the saved values. A headless edit can update a photograph without opening or saving a GUI workspace.

**Proposed.** Let headless editing share photographic persistence. Keep action ordering, persistent history and runtime observations distinguishable even if they share a transport. The [event stream](../../plans/app-event-stream.md) is an option for observing results in order. Test the timing problem before introducing infrastructure.
