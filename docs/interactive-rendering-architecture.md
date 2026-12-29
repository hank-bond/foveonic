---
summary: "Maps implemented editing, scheduling, cache ownership and delivery boundaries, including places where control policy is distributed."
kind: explanation
---

# Interactive rendering architecture

This is a code-based map of the current implementation, including diagnostics and background completion. Interactive photographic work runs through the core [Scheduler](./specs/render-scheduling.md), which chooses how many jobs run together from the memory target. It describes who makes each decision and who retains each resource. It does not establish conformance for every combination of interactions. Required behavior lives in [interactive rendering](./specs/interactive-rendering.md), [multi-edit](./specs/multi-edit.md), [small previews](./specs/small-previews.md) and [diagnostics](./specs/performance-diagnostics.md). The [latency investigation](../plans/archived/multi-edit-latency.md) retains earlier measurements and stabilization evidence.

The [architecture guide](./architecture/AGENTS.md) routes shared principles, vocabulary and open questions. The [orchestration proposal](./specs/render-orchestration.md) records agreed goals and provisional boundaries, separate from this implemented-code map. The [render runtime migration](../plans/archived/render-runtime.md) records the broader ownership work. The [render scheduler plan](../plans/archived/render-scheduler.md) records the move to one execution path.

The [coordination consistency inventory](../plans/archived/render-coordination-consistency.md) records the broader source audit. Its execution, completion and memory questions moved to the [render scheduler plan](../plans/archived/render-scheduler.md), and its authored-state questions to the [coherence cleanup](../plans/coherence-cleanup.md). Its findings are structural observations unless runtime evidence is stated explicitly.

## From a host to a photograph

The [editor](../crates/foveonic-gui/Cargo.toml) and [Quick Look extension](../crates/foveonic-quicklook/Cargo.toml) depend on the [processor](../crates/foveonic/Cargo.toml), whose package also builds the CLI. The two other workspace members generate documentation indexes and run build and release tasks. The profiling scripts drive built applications.

| Caller | Where the request comes from | Where it goes |
| --- | --- | --- |
| Interactive editor | [Selection and loaded recipes](../crates/foveonic-gui/src/multi_edit_runtime.rs) and each photo’s view | The view planner and coordinator below supply the [worker host](../crates/foveonic-gui/src/rendering/worker/host.rs). |
| GUI batch | [Batch](../crates/foveonic-gui/src/batch.rs) supplies frozen edits to [`plan_frozen`](../crates/foveonic/src/export.rs). Import also supplies all discovered source paths. | The worker shares the interactive scheduler. The batch thread copies originals, publishes completed files and records import history. |
| CLI conversion | [CLI](../crates/foveonic/src/main.rs) supplies a recipe source and overrides to [`plan_conversion`](../crates/foveonic/src/export.rs). | `Exporter` drives its own scheduler and releases the working photo before publishing the result. |
| Quick Look | [Extension entry points](../crates/foveonic-quicklook/src/lib.rs) choose a preview or invoke `Engine::render` | The caller receives pixels in memory. An embedded preview can bypass photographic rendering. |

Both planners reserve names with the [file planner](../crates/foveonic/src/files.rs). Each render uses the same per-photo preparation, which returns a checked export and any edits the camera declined. The worker can retry a render that needs its original. A completed result carries its own destination, and publication consumes it. Copy-only Import skips render preparation entirely.

### How sharpening reaches the editor

[ControlInputs](../crates/foveonic-derive/src/lib.rs) gives each marked recipe field its saved path and a typed reader. [Universal sharpening](../crates/foveonic/src/nodes/finish/photographic.rs) supplies its four ranges once. The recipe check, [control table](../crates/foveonic/src/render/controls.rs) and [panel](../crates/foveonic-gui/src/controls/common.rs) use those declarations. The table assigns family offers, labels and CLI flags. Camera amount limits depend on the family. The GUI narrows its track to those limits and the family resolves Auto. Render code reads the same recipe fields directly.

The [editing panel](../crates/foveonic-gui/src/multi_edit_controls.rs) keeps the ordered photo paths with their settings and camera data. The sharpening switch acts on supported photos. One selector changes the method for enabled photos. Each method’s rows use their own group for values, readiness, gesture identity and edits. A pending Camera amount can delay its own slider while Universal stays editable. Noise and Detail also group photos by support, enabled state and method. A shared row can resolve a different field for each photo based on its rendering mode or capture orientation. Automation reports a single field ID only when all participants agree. Section menus use the available camera records and carry the participating paths into each preset or reset. Picking requires full eligible metadata for the whole editing selection. Only the sampled photo needs a current image.

### What an edit writes

[Runtime::change](../crates/foveonic-gui/src/multi_edit_runtime.rs) checks target readiness, applies a change to each loaded photo and decides whether the change needs pixels. Commands commit immediately. A drag remembers each changed photo’s original recipe until the gesture ends. Escape restores those recipes. Completion sends only the changed recipes to [sidecars](../crates/foveonic-gui/src/sidecars.rs). For paste, the worker prepares any missing recipe and camera summary. The runtime applies each paste in order through the same per-photo operation for loaded and newly prepared photos. The [opening rules](../crates/foveonic/src/render/edits.rs) choose saved entries or family defaults over camera settings.

The [widget crate](../crates/foveonic-widgets/src/lib.rs) orders the Tone rows. It requests controls by name through a narrow editor interface. The [number widget](../crates/foveonic-widgets/src/number.rs) sees the range and Auto state. The editor keeps the individual values, applies the gesture and supplies feedback for the participating photographs. Other sections still use their existing layouts.

[Tone](../crates/foveonic-gui/src/controls/tone.rs), Noise and Detail use the same [section and row helpers](../crates/foveonic-gui/src/controls/sections.rs). The switch addresses every photo offering the section. The rows use the enabled photos, grouped further by method where needed. If all are bypassed, the controls display their saved values disabled. For Auto, the [control declaration](../crates/foveonic/src/render/controls.rs) supplies a recommendation when its inputs are available. A relative drag or a switch to manual uses the [effective value](../crates/foveonic/src/render/edits.rs).

| Exposure case | Who makes the decision | What survives |
| --- | --- | --- |
| Drag two photos by +0.5 EV | The [GUI](../crates/foveonic-gui/src/multi_edit_controls.rs) captures each effective value at press, adds the total drag distance in control coordinates and limits each result for its photo. | Starting at +1 and +2 gives manual +1.5 and +2.5. Reversing the drag restores the spacing even after both values clipped. |
| Type +5 EV or set CLI `--exposure 5` | The [shared writer](../crates/foveonic/src/render/controls.rs) validates the amount and mode together for each photo. | Merrill accepts the manual value. Quattro keeps its previous mode and amount. The CLI leaves source sidecars untouched. |
| Transfer Auto | [Recipe::effective_exposure](../crates/foveonic/src/render/settings.rs) resolves the chosen compensation against the target capture. | The recipe retains Auto and its compensation choice. The resolved number belongs to that capture. |

The GUI prepares assignments for the controls touched by the gesture. Core accepts or refuses each complete value and preserves the photo's render request parameters. A turn updates rotation and crop together, even without a camera summary. The [conversion planner](../crates/foveonic/src/export.rs) resolves the starting recipe before applying overrides so a refused override leaves the saved choice intact.

### From a recipe to pixels

[Recipe construction](../crates/foveonic/src/render/recipes/mod.rs) resolves requested settings and dispatches to a family. [Classic](../crates/foveonic/src/render/recipes/classic.rs), [Merrill](../crates/foveonic/src/render/recipes/merrill/photographic.rs) and [Quattro](../crates/foveonic/src/render/recipes/quattro.rs) already call [handover::finish](../crates/foveonic/src/render/recipes/handover.rs) on their shared RGB paths. That function builds linear edits and the family response. Further edits follow in `build_photographic`. The [export graph](../crates/foveonic/src/render.rs) resizes the composed view during encoding. A requested Dehaze estimate missing from the graph can cause another camera graph to be built and appended.

The [Merrill layer builder](../crates/foveonic/src/render/recipes/merrill/native_layers.rs) owns the order of sensor corrections through highlight recovery. At native resolution Row Guard and Multiscale precede Calibration and Repair. On a reduced grid they follow pooling of the calibrated, repaired layers. The builder prepares the filters and recovery as it reaches them and can return earlier inspection outputs. The engine still validates the supplied settings at entry.

The Merrill recipe [reads white-balance gains](../crates/foveonic/src/render/recipes/merrill/layer_color.rs) after learned defect correction and before Shield Noise. Aperture-dependent shading waits for Calibration. [Merrill defect preparation](../crates/foveonic/src/render/recipes/merrill/repair.rs) decodes ordered pixel lists and selected clusters. [Repair](../crates/foveonic/src/nodes/sensor/camera_repair.rs) builds the processing batches and exposes an iterator over the recorded pixel indices in its immutable table. The recipe passes that iterator to [Color Field](../crates/foveonic/src/nodes/sensor/color_field.rs), which maps locations to the working grid before removing duplicates. An empty list keeps Repair enabled. An absent iterator means Repair is off.

[Graph::add](../crates/foveonic/src/graph.rs) gives [foveonic-engine](../crates/foveonic-engine/src/lib.rs) the [typed ports](../crates/foveonic/src/graph/ports.rs) and earlier outputs for connection checks. Each output declares a name, data type and geometry. The engine walks forward to resolve each grid, then backward to combine the samples requested by all consumers. [Region requirements](../crates/foveonic/src/graph/reach.rs) describe which input samples each output reads and which input windows it accepts. [Regional planning](../crates/foveonic/src/graph/regions.rs) combines demand before choosing storage. A regional candidate carries its actual bounds and whether the next view needs the inputs again. The graph checks reuse first for the candidate and then for the whole result.

[Operation](../crates/foveonic/src/graph/operation.rs) marks variants that store a [PreparedNode](../crates/foveonic/src/graph/contract.rs) with `#[node]`. [Operations](../crates/foveonic-derive/src/lib.rs) generates conversions and the common match arms for ports, support rules, execution, label, profiling name, key and retained storage. The processor supplies the behaviour of each match. Other variants still have explicit arms.

The Rust fields name the ports locally. The name passed to `Builder::output` identifies the result in the graph. A node has one input list. Each input declares a `SupportRule`. For a requested render region, the rule determines which samples the node needs from that input. An output can replace the rules for all its inputs with `output_with_support_rule`. [The data type](../crates/foveonic/src/graph.rs) defines the exact logical length for each output grid, including optional outputs. The planner and GPU allocator share that length. The engine predicts peak usage separately. PhaseExtraction gives blue its own grid. RootDetail declares a two-sample halo for detail while RGB reads pointwise. [Banding](../crates/foveonic/src/nodes/sensor/banding.rs) reads full rows around the requested image region. Its separately requested table needs the entire input and can skip applying the offsets to an image. Recipes connect these local handles to earlier graph values through `Graph::connect`. The graph checks the supplied IDs and data types through `Graph::add`. During execution the node borrows typed inputs and returns the buffers it allocated for its outputs. The traversal publishes only outputs still required after cache lookup, including when the request only needs a mask. It preserves cached siblings, attaches the view and scale and accounts for the returned storage. Extra buffers count towards the node’s peak while it runs.

[Pooling](../crates/foveonic/src/nodes/sensor/pool.rs) uses separate prepared types for corrected signals and triplet layers. Both run the same algorithm. The layer constructor checks the grid and sample layout together. A unit grid without padding or a window can forward its input. Planning uses that same decision to keep the shared allocation alive. The pooling divisor maps the view. The recipe supplies the working scale even when the grid forwards its input.

The traversal counts a consumer once even when several ports read the same buffer. The cache orders checkpoints admitted together by the existing recipe priorities. This keeps an eviction tie independent of the order in which a producer declared its outputs. Trace records include the dimensions of each output. The node reports common dimensions when the grids requested for execution agree.

In [Classic](../crates/foveonic/src/render/recipes/classic.rs), range reconstruction, logarithmic reconstruction and CodeGain all supply an `OutputId<LinearCodeRgb>`. The recipe can connect the result to chroma smoothing or directly to RootDetail. Rust checks the kind and the graph validates the connection. The ID belongs to its graph and carries no buffer or cache identity. [Signed response](../crates/foveonic/src/nodes/finish/signed_response.rs) shares a prepared lookup table across sharpening edits. The fused path applies detail itself. When linear editing or DNG needs detail first, a separate operation applies it and the downstream response depends on the resulting image version.

In [Quattro](../crates/foveonic/src/render/recipes/quattro.rs), the direct photographic path feeds unsigned RGB codes into the [response](../crates/foveonic/src/nodes/finish/code_response.rs). After linear edits the same lookup accepts linear RGB in the declared color space. Both publish `tone.rgb`. Their input types select separate operation identities, stage labels and parameter keys. The recipe asks for the same authored tables on either path. DNG branches off before that lookup and samples the response separately for its appearance profile.

[Brightness and contrast](../crates/foveonic/src/nodes/finish/photographic/tone.rs) each read one RGB pixel for each output pixel and keep the input window. Brightness measures exposed luminance in the linear image before the camera response. Universal contrast acts on the mapped image afterwards. Each node keys the effective amount and luminance weights. The graph supplies the grid at dispatch. [Interactive reuse](../crates/foveonic/src/interactive.rs) also checks the output type, view and upstream versions.

A regional choice can replace the prepared operation. The next grid calculation uses the replacement’s ports. Once storage is settled, [the traversal](../crates/foveonic/src/render/execute.rs) keeps one extent per output for admission and dispatch. Inheritance follows the first connected input even when a cache hit skips its producer or the buffer has no display description. The [Quattro recipe](../crates/foveonic/src/render/recipes/quattro.rs) supplies the original cell dimensions so retained cells keep their grid after the source is released.

For admission, the traversal walks required operations backwards to find the last reader of each buffer. A declared alias extends its input’s lifetime through the alias’s consumers. Cached inputs and retained outputs earn no release credit. A joint request can share one output with an input while allocating another, as neutral Texture does with its layers and diagnostic image.

[Allocation](../crates/foveonic/src/render/allocation.rs) and [execution](../crates/foveonic/src/render/execute.rs) also carry operation-specific decisions. The [node survey](../plans/self-contained-nodes.md) inventories those decisions.

## Request and delivery flow

```mermaid
flowchart TD
    Edit[Selection, controls, tools or Smart refinement] --> UI[App and multi-edit runtime author requests]
    UI --> Commands[Typed commands and immutable view context]
    Commands --> Coordinator[Coordinator thread: desired targets and generations]
    Coordinator --> Plan[One replaceable WorkPlan]
    Plan --> Worker[Render worker: Scheduler queues, admits and ticks jobs]
    Worker --> Reuse[Reuse presentation, reduced session, or native source]
    Reuse -->|Missing source| Loading[Source loader: disk access and CPU decode]
    Loading --> Ready[Coordinator publishes source readiness]
    Ready --> Worker
    Reuse --> Numeric[Engine: author graph and step required dependencies]
    Reuse --> View[Prepare or reuse display texture]
    Numeric --> View
    View --> Reply[Bounded image reply channel]
    Reply --> Handler[Coordinator result handler: settle, classify, retain and admit]
    Handler --> Frames[UI applies active, detail or overview updates]
    Handler -->|Completion and optional continuation| Coordinator
    Frames --> Draw[Native drawing consumes immutable textures]
    Frames --> Aux[Browser previews, navigator and image-matched scopes]
```

The processing and presentation paths are alternatives. Reframing compatible pixels can skip photographic execution. A reduced-session hit can skip source loading and reuse graph dependencies, while still executing a changed finishing operation. A decoded disk hit skips original-file access and entropy decoding but can require all native preparation before pooling.

[App](../crates/foveonic-gui/src/main.rs) receives replies and synchronises the editing selection. [submit_photos](../crates/foveonic-gui/src/rendering/views.rs) reads each viewport photo. [ViewImages](../crates/foveonic-gui/src/rendering/view_images.rs) holds views and completed images. The [viewport planner](../crates/foveonic-gui/src/rendering/viewport_plan.rs) resolves placement and motion, then the [photo planner](../crates/foveonic-gui/src/rendering/view_plan.rs) derives whole, patch and optional full-size demand.

Zoom and loupe already share the patch coverage check. A lens without geometry first needs a placement image. Only zoom asks for speculative full size after the patch and whole are current and background completion is enabled. A current native whole can satisfy either view. These differences matter when comparing the parked loupe change with main.

[Runtime::plan](../crates/foveonic-gui/src/rendering/runtime.rs) suppresses unchanged declarations. The coordinator reconciles tasks independently of UI paints. On delivery, [handle_result](../crates/foveonic-gui/src/rendering/coordinator.rs) distinguishes current work from admissible pixels. In `App::receive_image`, a current reply for the Current rendition can supply editing values, an accepted frame can enter the collection, and publishing the Dehaze estimate also checks the selected path. Those are separate decisions.

[request.rs](../crates/foveonic-gui/src/rendering/request.rs) owns the immutable request data, consumer-purpose classification and preview geometry policy. The coordinator derives target identity from the request's purpose. The worker applies its preview policy after resolving camera controls and chooses the corresponding execution resources. Preview resolution uses camera-aware scale selection through processing capabilities. Reusing a framing plane can still preserve an already-rendered grid instead of applying a new preview scale.

The photo runtime loads settings for the editing selection and every viewport photo, and keeps recent photos as history within the editing limit. Layout supplies the viewport photos. A viewport photo whose settings have not loaded is loading: it keeps its work and images until they arrive.

Completed photographic frames remain in the existing photo owner while inspection is active. Returning to the photograph restores a compatible owned frame directly and still publishes current demand normally. Source, settings, calibration and scale checks are shared with cached selection. A new presentation revision preserves the original processing-task identity.

## State and ownership

| Concept | Current owner | Boundary |
| --- | --- | --- |
| Browser membership | `Browser` | Derives the viewport group and the visible targets for browser commands from the same highlights. Search filters only the command targets. A rating can advance the view in the order shown when the user rated the photo. |
| Viewport editing subset | [viewport_selection.rs](../crates/foveonic-gui/src/viewport_selection.rs) | Holds the ordered group for display and the bounded editing subset. New membership initializes the subset. Reordering preserves its members. Pointer interaction changes the editing targets. |
| Requested edits | [Runtime](../crates/foveonic-gui/src/multi_edit_runtime.rs), `sidecars::Session` | The editing runtime is the one owner of loaded photos' settings. Controls, shortcuts, menus and pick tools send changes through `Runtime::change`. Clipboard paste uses `Runtime::apply` because its targets can include unopened photos. Both paths use `Edited::replace` to update loaded recipes and decide if they need rendering. The session keeps committed edits available after a photo leaves the viewport. |
| Desired render work | [RenderCoordinator](../crates/foveonic-gui/src/rendering/coordinator.rs), run by [runtime.rs](../crates/foveonic-gui/src/rendering/runtime.rs) | Owns task identity, replacement/coalescing, settlement and admitted revision order per photo and purpose on the coordinator thread. |
| Request purpose and preview policy | [request.rs](../crates/foveonic-gui/src/rendering/request.rs) | Describes requested work independently of worker execution. Consumer purpose, nominal scale, camera-resolved scale and actual reused grid remain distinct. |
| Numeric editing values and reset values | [render/edits.rs](../crates/foveonic/src/render/edits.rs) | The processor derives snapshots from camera metadata and requested settings. The worker adds render-produced estimates and publishes them. Multi-edit retains/applies them without owning camera interpretation. |
| Execution order and admission | [Scheduler](../crates/foveonic/src/render/scheduler.rs) and its [queue](../crates/foveonic/src/render/queue.rs) | The queue orders jobs by priority tier, then first submission. A replacement keeps its place. A job waiting for its source holds back lower tiers without settling. The Scheduler admits jobs within the memory target and steps them together one tick at a time. The worker's [host](../crates/foveonic-gui/src/rendering/worker/host.rs) syncs the plan into the queue and gives each job its application meaning. |
| Requested source acquisition | [source_loader.rs](../crates/foveonic-gui/src/rendering/source_loader.rs) | The coordinator retains wanted loads and admits one active or unconsumed decoded source. A separate I/O thread decodes the original. Decoding uses the existing shared CPU pool. The renderer consumes the bounded handoff, then builds its processing session. |
| Recipe and numerical validity | [recipes](../crates/foveonic/src/render/recipes/AGENTS.md), [graph](../crates/foveonic/src/graph/AGENTS.md), [interactive.rs](../crates/foveonic/src/interactive.rs) | Recipes describe operations. Effective operation keys and dependency versions determine reuse. The executor runs required missing work. |
| Visible image | [ViewImages](../crates/foveonic-gui/src/rendering/view_images.rs) and [RenderedImages](../crates/foveonic-gui/src/rendering/rendered.rs) | One whole and one patch slot per path, rendition, output, comparison and framing key. Source and request compatibility are checked separately. |
| Shared retained-memory policy | [render/memory.rs](../crates/foveonic/src/render/memory.rs), [image cache](../crates/foveonic/src/render/image_cache.rs) | The UI inventories visible images. The worker gives the Scheduler an empty `ImageCache`. The editor retains Before images in `ViewImages`. The worker combines the UI inventory with the working set for admission and trimming. Visible photos can exceed the target. |
| Cross-worker priority | [priority.rs](../crates/foveonic/src/priority.rs) | Shared demand counters and interruption epochs govern participating I/O, CPU and GPU checkpoints. It is not a hardware GPU priority queue. |

`sidecars::Session` owns asynchronous recipe restoration and persistence policy. The session shares one immutable recipe snapshot per commit with the background writer. Pending writes coalesce by path. Completion acknowledges only the snapshot that was written. Import keeps its commits in memory.

## Data representations and caches

```mermaid
flowchart LR
    Original[Original RAW bytes] --> Decode[CPU decode and metadata]
    Disk[Decoded disk bundle] --> Source[Immutable native Source]
    Decode --> Source
    Source --> Native[NativePhoto]
    Source --> Cut[Graph-declared corrected sensor and analysis dependencies]
    Cut --> Reduced[Source-free ReducedPhoto]
    Native --> Graph[Complete selected recipe]
    Reduced --> Graph
    Graph --> Pixels[Owned photographic GPU image]
    Pixels --> Texture[Display texture and logical framing]
    Texture --> Display[UI frame and comparison tiles]
```

Tone, RootDetail, LumaClusters, Repair, PhaseGain and ExtractBlue use [`#[derive(NodeParameters)]`](../crates/foveonic-derive/src/lib.rs) to visit their prepared fields. The [processor](../crates/foveonic/src/recipe.rs) uses those visits independently for exact parameter keys and retained CPU storage. RootDetail and Repair build tables locally, then share each immutable table and its fingerprint with the keys. Repair writes detections and mask updates to separate GPU uploads. Equal values can occupy separate allocations. The inventory counts each shared owner once across preparation, graph and keys. The [interactive cache](../crates/foveonic/src/interactive.rs) also checks the output role, data type, view and upstream versions.

[ColorDQ](../crates/foveonic/src/nodes/color/color_dq.rs) and [spatial shading](../crates/foveonic/src/nodes/color/spatial_color_gain.rs) share their prepared tables with their keys through `NodeIdentity`. The key stores each table directly to preserve the existing field order and boundaries. [Merrill noise context](../crates/foveonic/src/nodes/color/reconstruction.rs) prepares its whole-sensor grid before key construction so regional consumers can reuse it across tile windows.

Disk and memory caches retain different representations. They cannot be treated as equivalent hits.

| Retained data | Owner and validity | Release or admission policy |
| --- | --- | --- |
| Selection metadata and disk previews | [disk_cache](../crates/foveonic/src/disk_cache/AGENTS.md). Verified file identity and format version. Preview validity also includes its recipe. | Separate disk budget, neighborhood preference and file recency. No decoded samples are stored. |
| Decoded CPU samples for a live native photo | `NativePhoto` holds an `Arc<Source>`. | Native working photo lifetime. A reduced working photo releases its source after sealing. A pending cache write may temporarily share it. |
| Immutable CPU preparation and scalar source statistics | `Engine` preparation caches and session-pinned preparation. | Bounded owners. Metadata, source and effective parameter identities govern reuse. These are separate from GPU checkpoints. |
| Graph checkpoints | Each working photo's cache. | Retains each edit's restart inputs, stamped with when the edit was last used, and optional alternatives. The working-set trim removes them. |
| Native and reduced working photos | The Scheduler's [WorkingSet](../crates/foveonic/src/render/working_set.rs). The library’s [acquisition module](../crates/foveonic/src/acquisition.rs) maps verified originals to keys. A decoded source supplies its own identity before reuse. | At most one working photo per resolution and verified photograph, sharing one memory target in recency order. Use moves a photo to most recent. Speculative work does not count as use. A guard protects a photo while a job runs. |
| Whole-image presentation snapshots | Worker `Presentation`, plus coordinator-delivered `Snapshot` seeds. | Reuse compatible photographic pixels and display textures across reframing and retained target requests. These are budgeted image owners, not numerical dependency keys. |
| Delivered frames, queued replies, browser and navigator textures | GUI owners plus worker pending-image reservations. | The shared inventory counts distinct allocations. These references can keep storage alive after a processing entry is evicted. |
| Recycled storage | [gpu/storage.rs](../crates/foveonic/src/gpu/storage.rs), one recycler per device. | Storage is recycled after its last owner drops it, in submission order, while a render job runs. Retained immutable checkpoints keep an owner, so they are never recycled. |

The photo cache resolves version identities and checkpoint preferences after region planning. At graph start [input binding](../crates/foveonic/src/interactive.rs) walks back from the results needed for delivery, stopping at available versions. Only reached hits acquire handles and refresh their age. The [traversal](../crates/foveonic/src/render/execute.rs) carries the selected checkpoint IDs across ticks. It uses them both when storing results and when withholding release credit in the allocation forecast. The graph can let go after its last reader while the cache keeps a separate handle.

The [graph executor](../crates/foveonic/src/render/execute.rs) holds selected outputs until submitted work retires successfully. Only then does the [checkpoint cache](../crates/foveonic/src/interactive.rs) receive completed results in sibling groups. The same boundary protects shared table uploads. Cancellation and allocation refusal can leave successfully written checkpoints in place. A [sensor refresh](../crates/foveonic/src/render/reduced.rs) prepares its own plan and restores the previous edit’s plan if it cannot complete.

The shared memory target is an accounting and retention policy, not a hard process or driver allocation limit. It is one combined total on unified memory and a CPU and a GPU total beside a discrete GPU, where a shortfall releases only from its side. Trimming drops cached images, obsolete and optional checkpoints and preparation no retained photo owns first. One recency pass then drops whichever was used longest ago: an edit's restart inputs or a whole working photo that is not visible. Ordinary trimming preserves visible photos and their latest edit’s restart inputs and reports any excess. After a [device allocation refusal](./specs/render-scheduling.md#gpu-out-of-memory) for non-speculative work, idle photos can also give up restart inputs. The scheduler retries the render alone with only sensor checkpoints. A refused display texture can retry directly from the completed image. Explicit clearing releases both resolutions. Temporary source loading and reconstruction still require peak headroom.

Every render uses one [execution](../crates/foveonic/src/render/driver.rs): a prepared recipe and its graph traversal, borrowing its input for each call. Fresh sources, borrowed photos, sealing graphs, exports and working-set photos all step through it. A step runs at most one required node. A node can still wait inside a step. For example, [Color Field](../crates/foveonic/src/nodes/sensor/color_field.rs) reads GPU convergence state before submitting another solver batch. A tick that submits waits through prior work and any finishing jobs. Later submissions can remain in flight. Progress publishes after the tick. Synchronous entry points run one job alone, one tick per step.

The [registry](../crates/foveonic/src/gpu/registry.rs) imports shader groups. Each group lists its modules, shared helpers and private parts, as in [color](../crates/foveonic/src/nodes/color/shaders.rs). The [build](../crates/foveonic/bindings.rs) discovers the compute functions in each assembled module. A function’s qualified name identifies the GPU work in profiles and scheduler measurements. For example, `finish::adaptive_gain::main` and `finish::adaptive_gain_same_grid::main` share an implementation and keep distinct measurements. The build generates handles for every entry and typed calls or layout checks for selected modules. Nodes supply the buffers and sequence the calls. The [device](../crates/foveonic/src/gpu/pipelines.rs) compiles the same WGSL, with [Color Field](../crates/foveonic/src/gpu/field.rs) compiled separately on first use.

Tone, SharpSignal, CodeGain, PhaseExtraction and RootDetail use named Rust calls generated from each entry point’s active WGSL bindings and workgroup size. A generated call covers the inherited input grid by default. [CodeCrop](../crates/foveonic/src/nodes/finish/code_crop.rs) dispatches over the rotated output extent from its port declaration. The [Quattro recipe](../crates/foveonic/src/render/recipes/quattro.rs) still selects the source rectangle, and the executor records that the crop and camera orientation are baked into the pixels. [PoolSignal and ReduceLayers](../crates/foveonic/src/nodes/sensor/pool.rs) dispatch over the logical cells. Each edge cell also fills its share of the padded output. Forwarding an input spends no timestamp queries.

Graph reads and allocated results carry their sample kinds until the shader call borrows them by element type and access. [RootDetail](../crates/foveonic/src/nodes/finish/root_detail.rs) reads the source once for a joint RGB and detail request. Detail uses its destination for the initial mono signal and one scratch plane for the first filter axis. RGB alone skips both filter passes. Only declared outputs have slots for publication. [RawColorBlend](../crates/foveonic/src/nodes/color/raw_color_blend.rs) alternates between a scratch plane and its declared output. Neutralized RGB and then YUV occupy scratch. The response and then chroma-limited RGB occupy the output. Only the last result reaches the graph. The compiler checks uniform layouts in the owning modules, including the two RawColorBlend shaders that share parameters.

The [GPU context](../crates/foveonic/src/gpu/context.rs) opens a timestamp group on the first timed dispatch. It keeps each batch intact and closes the last group when the node finishes. The [device](../crates/foveonic/src/gpu/diagnostics.rs) resolves each group once for both headless reports and native capture. Its unary helper supplies slots 0–2 for an input, uniform and output on an 8 × 8 workgroup. Unit-test builds check these assumptions when the helper runs. Nodes choose the sequence, dispatch extent and storage initialization. The [executor](../crates/foveonic/src/render/execute.rs) publishes the buffers needed after cache hits, including results produced alongside an already cached output.

The Scheduler starts each job through the worker host. The host reuses compatible visible images, asks for a missing source, prepares a reduced working photo or resolves settings, then describes the render. The first job in a tick runs even beyond the memory target, but it must fit the live GPU limit: admission releases GPU-side cache to make room when that could, and a job that cannot fit even then runs alone. Further jobs of the same tier run only when their memory estimates fit the target and the GPU limit beside retained memory without evicting a working photo. Cached images may be dropped to make room. Speculative work runs only in free memory. Between ticks, higher-tier work returns lower-tier jobs to the queue, and the newest admitted jobs return when memory no longer fits. Color picks and scopes are exclusive jobs that start only when nothing else is admitted. The host delivers finished images through the same view preparation and reply path.

Foreground source loads are coalesced by path independently of authored edits. Presentation and processing-session reuse are checked before requesting a source. Only the render job that actually found missing input waits for loading. A replacement request can still reuse GPU data. The coordinator receives source outcomes even when UI image delivery is full. Removed loads are discarded, and a ready source waiting for the renderer is included in retained-memory accounting. In-flight source reads can finish after their request becomes obsolete.

## Identities are for different decisions

| Identity | Meaning |
| --- | --- |
| `SourceOrigin` / verified file identity | Which immutable source the data belongs to. A path alone is insufficient. |
| `Target { path, purpose, patch }` | Which requested result is being coordinated. Current, Before renditions and inspection have different purposes. |
| `TaskId` | A coordinator generation for pixel work. Compatible presentation changes can retain it. |
| Task revision | Requested delivery/presentation version. It is used for exact settlement and admission ordering. A compatible older completion can still provide feedback. |
| Working photo key | A worker-local lookup handle for one photo at one resolution. It does not establish numerical validity or replace source identity. |
| Graph version and effective operation key | Which numeric result can be reused, including upstream ancestry and working geometry. |
| Calibration signature and view context | Compatibility of a completion with the current processing and display context. |

Source identity, cache validity, task settlement and display acceptance are separate decisions. For example, a superseded completion can contain reusable compatible pixels without settling the newest request. A valid cached result can also belong to a photograph no longer visible.

[matching.rs](../crates/foveonic-gui/src/rendering/matching.rs) owns the shared settings and request comparisons used by Smart, presentation reuse, worker continuation, coordinator coalescing and delivery. Authored-edit equality ignores transient processing requests and range labels. Pixel-settings equality also ignores crop and rotation. Geometry equality checks crop, rotation and output size. Request comparisons add consumer context and quality/region requirements. They do not establish source identity, graph validity or permission to update a view. Those decisions remain with their existing owners.

## Scheduling and completion boundaries

One interactive host thread owns the Scheduler. The GUI batch uses that scheduler. The UI, navigator and preview persistence also use the shared device queue. Compiled kernels and GPU storage mechanisms are shared through the engine/device interfaces. The CPU processing pool is separately sized from host logical CPUs.

Each worker loop applies memory, stop and clear commands, syncs the coordinator's `WorkPlan` into the queue, and runs one Scheduler tick. Nothing decodes or prepares a photo ahead of use. When nothing can run, the worker releases viewport demand and waits for new work.

The shared gate orders viewport demand, navigator/scopes, browser thumbnails, capture summaries, requested batch processing, then optional background work. Full-image continuation is a speculative job. It runs only in free memory and yields when any higher tier has demand. It does not count as foreground busy state or restart foreground progress. Turning off “Complete full images while idle” disables this continuation while preserving explicit whole-image requests and compatible cached results. Optional continuation does not initiate source acquisition. Missing retained sources leave it unserved until useful work restores them.

A paused batch keeps its progress. Disk cache writes yield to foreground work at their checkpoints. These policies share the gate while retaining their distinct lifecycles.

[App::ui](../crates/foveonic-gui/src/main.rs) looks up the active whole image in `ViewImages` and passes it to preview updates. The navigator also uses that whole image when editing a single photo. Each checks its own priority gate. Browser thumbnails follow usable held images. Viewport scopes can read a covering patch and otherwise use the navigator source.

| Boundary | Implemented behavior |
| --- | --- |
| Recipe preparation and required graph operation | Advisory cancellation checks stop obsolete work at safe boundaries. The worker's compatibility predicate can allow useful same-edit continuation. |
| Graph step and tick | A step submits at most one required node. A tick that submitted waits through prior work and the last submission of any finishing jobs, then progress publishes ([gpu/scheduling.rs](../crates/foveonic/src/gpu/scheduling.rs)). Early errors wait for everything submitted. |
| Every engine submission | One admission before it is submitted, in the device's [submission ledger](../crates/foveonic/src/gpu/ledger.rs): Viewport work keeps the predicted queued GPU time within 8 ms, lower tiers keep one submission ahead of their own. Nothing waits after a submission. |
| Required photographic CPU readback | Waits for mapped data. The shared background readback helper polls cooperatively with foreground priority. |
| Main display preparation | The interactive worker publishes a frame once its display texture pass is submitted. The UI draws the texture on the same ordered queue, so no completion wait is needed. |
| Reply publication | Worker-to-coordinator and coordinator-to-UI image queues each hold 32 updates, so a tick that finishes every photo of an edit of up to 16 does not block the worker until the next UI frame. The coordinator can hold one result between them. Crossbeam channel selection lets it keep processing commands while UI delivery is full. Status reads use immutable snapshots with a nonblocking UI read. |
| Navigator | The UI coalesces/defer requests while busy and briefly delays enqueueing so the main image can submit first. Auxiliary demand covers that delay through submission. Its separate worker waits below viewport priority, submits ordered texture work without a CPU completion wait, and releases demand on submission or cancellation. |
| Browser preview persistence | Immediate GPU thumbnails are retained separately from optional background downsampling/readback for disk persistence. Disk policy is checked before the optional handoff. |

GPU work already submitted is not preempted. These boundaries limit backlog and define when priority takes effect. They do not establish a fixed interruption deadline under arbitrary load.

Guarded ownership and ordered-queue reuse provide storage correctness independently of these completion waits. Waiting after an operation is currently a scheduling, cancellation and temporary-overlap policy. It is not what makes an immutable cached image safe.

## Where policy is distributed

These are source observations and review targets. They are not all demonstrated runtime defects.

| Decision | Current locations | Review concern |
| --- | --- | --- |
| Requested edit state | `App`, multi-edit `Runtime`, sidecar `Session` | Synchronization establishes precedence across three mutable representations. A new interaction must follow that precedence correctly. |
| Result handling | Coordinator `handle_result` settles the task, admits it by source and order, retains reusable pixels and accepts it when its target is still in use. `App::receive_image` hands accepted images to [view images](../crates/foveonic-gui/src/rendering/view_images.rs), the one owner of each viewport photo's view and rendered images. It keeps them by photo, look and output unless a newer image of the same kind is stored, and a displayed photo keeps its previous image until the new one arrives. What is drawn follows its layer rule. See [view planning](./specs/view-planning.md). | Each photograph has independent graph state. The worker groups supported warm jobs. |
| Effective execution request | `App::submit_photos` publishes every viewport photo's images in use from its view. `PreviewRequest` owns purpose, preview-scale application and reduced-session selection. The enclosed `RenderRequest` carries the recipe and render parameters, including the chosen quality. Presentation reuse can retain the actual existing grid. | Request policy now has one home. Camera/default resolution and actual retained representation remain separate boundaries. |
| Cancellation | Host interruption (continue, cancel or yield), graph `Execution::check`, gate epochs and source/cache checkpoints | Request obsolescence and priority interruption are distinct. The Scheduler applies both at tick boundaries. If GPU retirement fails, an obsolete job cannot consume its replacement's retry. |
| GPU completion policy | The [tick](../crates/foveonic/src/gpu/scheduling.rs) waits through the last finishing submission and, if it submitted work, the preceding tick. | Ongoing work can overlap preparation. Admission and display use the shared queue. |
| Memory admission | Scheduler admission and trimming, with the GUI inventory of visible images | The executor reports live buffers and remaining graph demand. Node estimates come from declarations, audited formulas or a generic fallback. The allocator measures actual use and recycles exact sizes. |
| Priority for auxiliary work | Shared gate, worker ordering, navigator enqueue policy and GPU facade | Not every GPU producer participates in the same gate. Request deferral and submission backpressure currently supply different parts of the priority behavior. |
| Preparation cost | Recipe authors, lazy descriptions, executor materialization and engine preparation caches | Graph reuse cannot suppress eager work done while authoring a graph. The row-correction fix moved materialization behind execution without changing its arithmetic. |
| Busy and progress | `App::busy`, coordinator settlement, `Pending::activity`, worker execution and progress tracker | These mean different things. Optional completion, pending foreground work and a displayed timer must not be inferred from one another. |

The numerical layer has clearer boundaries: camera recipes author graphs, operation identities determine validity, the executor selects dependencies, and processing nodes implement arithmetic. Ordering and admission live in the Scheduler. The worker host still holds the application side of each job: reuse, source requests, settings resolution and delivery.

`Request::uses_reduced_photo` checks explicit preview mode, final output, comparison and regional demand. It does not enumerate cameras or photographic option combinations. Recipes and dependency cuts decide which native inputs are required, and shared post-reconstruction nodes consume explicit working geometry. This is an existing structural boundary to preserve during orchestration cleanup.

The current deterministic behavior checks are concentrated in [request-policy tests](../crates/foveonic-gui/src/rendering/request_test.rs), [coordinator tests](../crates/foveonic-gui/src/rendering/coordinator_test.rs), [view planning tests](../crates/foveonic-gui/src/rendering/view_plan_test.rs), [rendered image tests](../crates/foveonic-gui/src/rendering/rendered_test.rs), [presentation handling and tests](../crates/foveonic-gui/src/rendering/worker/presentation.rs), [graph cache tests](../crates/foveonic/src/interactive.rs), and [reduced ownership/output tests](../crates/foveonic/src/render/reduced_test.rs). [Native scenarios](../crates/foveonic-gui/src/smoke/scenarios.rs) exercise the application composition. Their work counts, timing results and output-equality checks are separate kinds of evidence.

## Using the map

For each remaining bottleneck, identify the governing decision and resource owner first. Use the trace to establish whether work was required, where it waited, and which result was admitted. Add a behavioral check at that boundary before changing its implementation. Keep timing comparisons separate from detailed attribution and numeric equality checks.

The refactor should preserve source identities, graph validity, immutable results, per-target service and completion rules. Further cleanup should be driven by observed work or ownership problems. Input/cache transactions and file publication remain distinct adapters around the shared numerical lifecycle. A new actor runtime, universal job graph or concurrent GPU scheduler is not required by the current evidence.
