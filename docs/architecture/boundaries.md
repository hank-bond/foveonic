---
summary: "Proposed crate and module boundaries separate photographic intent, view demand, pipeline construction and execution."
kind: explanation
---

# Proposed ownership boundaries

Read the [implemented paths](../interactive-rendering-architecture.md#from-a-host-to-a-photograph) first. The [design record](./design.md) distinguishes agreed responsibilities from suggested mechanisms. This layout is a proposal for review. The [roadmap](../../plans/roadmap.md) gives the priorities.

## Direction of dependencies

**Proposed crate direction.** Move existing code in steps. Use the compiler to protect the dependency directions that survive the [migration loop](../../plans/refactor.md#migration-loop). Package names and the exact split remain open to evidence.

| Proposed owner | Responsibility and dependency rule |
| --- | --- |
| Platform | OS and browser capabilities. Independent of photographic code. |
| Recipe | Typed controls, portable identifiers and edit semantics. Usable without a GPU or GUI. |
| Engine | Graph traversal, regional planning, admission, memory, reuse and GPU execution. Can use platform services. Builds without camera or photographic operation definitions. |
| Processing | Shared operations and camera family modules. Uses recipe and engine contracts. Owns concrete operations, their spatial requirements and the pipeline builders that connect them. |
| Foveonic library | Integrates processing, recipes and execution into workflows shared by hosts. |
| GUI, CLI and Quick Look | Depend on the library. The CLI can remain a binary in the library package. |

Test this placement when extracting the builders. The GUI and CLI should be able to request a photograph from the same edits without wiring nodes. Check that display and export can share the photographic pipeline and that Engine still builds without camera definitions. Revisit the split if those callers need to duplicate pipeline decisions.

The diagram below shows responsibilities. A box need not become its own package.

```mermaid
flowchart TD
    GUI[Editor] --> Edit[Core photographic controls and recipes]
    CLI[CLI conversion] --> Edit
    GUI --> Views[GUI view planning and presentation]
    Views --> Host[Demand reconciliation · location open]
    Host --> Schedule[Core scheduler]
    GUI --> Export[Core export]
    CLI --> Export
    Export --> Schedule
    Quick[Quick Look] --> Render[Core rendering]
    Render --> Schedule
    Edit -->|requested values| Pipeline[Family and shared pipeline builders]
    Host --> Source[Core acquisition and decoding]
    Source -->|decoded samples and metadata| Pipeline
    Pipeline --> Graph[Typed graph]
    Schedule --> Execute[Execution and resource accounting]
    Execute --> Graph
    Graph --> Nodes[Node declarations and implementations]
```

Arrows show use or supplied inputs, not a sequence of calls. A worker can reuse a result without opening a source. The scheduler can advance several jobs before the UI paints. A returned texture can remain alive after a job ends.

## Where code belongs

Paths below are relative to the respective crate’s `src` directory. Proposed groupings describe where a changed responsibility should settle. Move callers with the responsibility. Keep a file in place when a visibility change is enough.

| Owner | Starting files | Proposed home and interface |
| --- | --- | --- |
| GUI workspace | `main.rs`, `browser/`, `viewport_selection.rs`, `application_settings.rs` | Keep selection, layout, user actions and preferences in the GUI. The application root wires components. Browser membership and editing targets remain distinct. |
| GUI editing | `multi_edit_runtime.rs`, `multi_edit_controls.rs`, `sidecars.rs`, `editor/` | Keep target selection, gestures and coordination of background work in the host. Move the rules for changing a photograph behind the [shared editing boundary](#editing). |
| GUI views | `rendering/views.rs`, `viewport_plan.rs`, `view_plan.rs`, `view_images.rs`, `rendered.rs` in `rendering/`, plus `viewport.rs` | Keep planning and image selection together in `rendering/`. Tools supply placement and visible geometry. The viewport draws chosen layers. |
| Demand reconciliation | `rendering/runtime.rs`, `coordinator.rs` and `worker/` in `rendering/` | The GUI declares demand and accepts results. Core schedules work. [Review where replacement and cancellation belong](./design.md#demand-and-delivery) before moving coordinator or worker code. |
| Core edits | `render/settings.rs`, `render/controls.rs`, `render/edits.rs`, `sidecar.rs` | Keep a typed recipe and one definition of each portable control. Keep flag spelling and help generation separate from applying entries. Share validation and recipe writes. Core handles encoding and file operations. Hosts choose when to save. |
| Core originals and output | `source.rs`, `x3f/`, `disk_cache/`, `export.rs`, `output/` | Retain efficient acquisition, optional disk use, encoding and publication. Decoded samples and metadata enter rendering. Consumers can ask for pixels without a file. |
| Core pipelines | `render/family.rs`, `render/recipes/` | Family modules supply reconstruction and family data. Shared builders compose compatible operations in photographic order. A pipeline chooses outputs and connects nodes. |
| Core graph and nodes | `graph/`, `graph.rs`, `nodes/`, `render/execute.rs` | Keep typed connections, dependency traversal and regional propagation in the graph. Put the facts about each operation beside its shader. Keep execution generic. |
| Core resources | `render/scheduler.rs`, `render/queue.rs`, `render/working_set.rs`, `render/memory.rs`, `gpu/` | Jobs carry priority and demand. The scheduler admits and advances them. The device owns submission order and completion accounting. Hosts account for memory they retain. |

## Checks on the proposed layout

### Editing

**Proposal for review.** Start with ordinary functions in the existing library and GUI. Use Rust module privacy to protect the owners below. Test a crate boundary when the types it needs can move with it. The first useful dependency check is whether a headless caller can change a recipe without constructing a window, device, scheduler or history stack.

| Owner | Decision it makes | What crosses the boundary |
| --- | --- | --- |
| Recipe, shared library | Which absolute assignments this photo accepts and how they change its authored choices | Current recipe, control values and the relevant camera facts in. Updated recipe and reasons for skipped entries out. No file or selection access. |
| Photograph, shared library | Which values are current for one target, what changed at commit and later how to reverse it | Apply the recipe operation to live state. Commit yields the previous values of changed fields for this target. A rating changes the same photograph without touching its recipe. |
| Storage, shared library with host scheduling | How to read and atomically replace a sidecar | Load a record or save a committed snapshot. The host decides which photos persist and when. A write completion can report success or failure but cannot supply a new edit. |
| Workspace, GUI | Which photos the user sees and targets, what a gesture means and which changes form one application action | Resolve explicit targets, translate relative input to absolute assignments, group the results and request any needed views. A headless host can supply its own targets directly. |

The [render path](#display-and-execution) reads the current recipe and request parameters whenever a consumer needs pixels. A displayed recommendation may arrive later. Only operations that require it wait. A render completion cannot commit an edit. Conversion can apply the same recipe operation to a temporary value and export without changing a photograph.

**Live editing, commit and save.** The host remembers the targets and starting values at press. It translates total movement into an absolute value per photo and decides when to finish. At commit the photograph compares authored choices with the starting choices once. The host can now queue a save and group the results for undo. Escape restores the starting choices without creating a commit. A single assignment can go straight to commit. Search shares the [gesture rules](./design.md#from-a-gesture-to-a-recipe) without becoming a photographic control.

**Lifetime.** The host keeps one live record per loaded target. A photo with temporary or unsaved work can outlive its viewport tile. The writer can keep an immutable snapshot for an outstanding save. Import and export freeze the current choices at submission. A change can need a save without needing pixels, as when renaming a colour range. Use that case to check that scheduling and saving can proceed independently.

Keep the [two histories](../specs/session-history.md#two-histories) independent. Per-photo history must work headlessly. The application groups changes by target and captures workspace changes it owns. Moving through photo history can itself be undone, including restoring a redo branch displaced by a later edit. A list of previous control values alone cannot represent that case. Prove it before settling the history representation.

Editing, camera defaults and photo persistence accept a [Recipe](./concepts.md). The caller pairs it with RenderParameters to make a RenderRequest. Only a diagnostic recording needs to preserve both for replay. Review equality by purpose before excluding any parameter from matching. A rejected change must preserve unrelated fields. A missing analysis value should delay only actions that need it. See [the gesture and recipe distinction](./design.md#from-a-gesture-to-a-recipe).

### Display and execution

| Question | Owner | Evidence needed |
| --- | --- | --- |
| Where is the lens or zoomed area? | Tool and viewport | Visible rectangle in core photographic coordinates, including crop and rotation |
| Which pixels are needed? | View planner | Whole scale, settled region, coverage, quality, current edits and optional refinement |
| Can existing pixels answer? | Image collection for display, graph for numerical reuse | Source version, effective content, calibration, precision and geometry. A contained region must have the same sampling. |
| May this reply replace what is visible? | GUI at application time | Task generation, delivery order and latest demand. A usable placeholder need not settle current work. |
| Who keeps the result alive? | Host for displayed textures, engine for processing checkpoints | Count shared allocations once. A retained view must stay valid across engine eviction. |

Check [demand and delivery](./design.md#demand-and-delivery) with amplified differences, which can require more precision than a single photograph. Pass that requirement explicitly. Preserve existing eligibility for speculative work until measured separately.

### Nodes

Use [the node contract](../specs/render-nodes.md) and [camera and graph direction](./design.md#camera-capabilities-and-the-graph). For a shared operation, check that the same node can participate in two pipelines without adding dispatch policy to either. Keep existing checkpoint policy until [performance evidence](./design.md#performance-and-reuse) supports a simpler replacement.

The [first engine change](../../plans/refactor.md#first-engine-change) isolates graph validation and traversal. The [implemented map](../interactive-rendering-architecture.md#from-a-host-to-a-photograph) identifies which declarations remain in the library. Keep each sampling transform with its calculation of the input area it needs. A new camera grid or resize kernel should require no new case in the traversal.

Before moving execution, make planning and dispatch use the same declaration for each output. For an image it must give the storage extent, working scale and view mapping. A table can have a fixed byte count. Distinguish what a caller needs, what a shader must write and what the engine retains. The engine owns allocation, reuse, submission and waits.

## How to judge the result

Try changing one control through two hosts, placing a patch under two tools and adding one shared operation to two pipelines. Count the decisions a developer had to make twice. A file count alone includes tests, evidence and documentation. If a choice still has to be repeated in two production owners, identify why before migrating the next domain.
