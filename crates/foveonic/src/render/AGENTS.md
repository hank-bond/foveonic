---
summary: "Rendering separates shared settings, authored recipes, graph execution, and owned inspection artifacts."
---

# Rendering internals

The [public renderer](../render.rs) owns the engine and display/export entry points. Keep recipe construction separate from execution and artifact collection. Selective inspection must avoid preparing unrelated later metadata. Retained results and checkpoints stay immutable.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[recipes/](./recipes/AGENTS.md)** Photographic and DNG-base builders compose shared technical nodes before one executor runs the graph.

### Source files

- **[adjustments.rs](./adjustments.rs)** Authored choices shared across camera pipelines, independent of the nodes that use them.
- **[allocation.rs](./allocation.rs)** Estimates GPU allocations from resolved node declarations and a generic fallback.
- **[artifacts.rs](./artifacts.rs)** Collects requested graph outputs as owned images or diagnostic tables.
- **[banding_controls.rs](./banding_controls.rs)** Stores independent native-pixel widths and strengths for Merrill directional band cleanup.
- **[controls.rs](./controls.rs)** Describes every editing control: its id in the saved recipe, the camera families that offer it, the values it takes, a label and its command-line flags. Applies a map of control values to a photo.
- **[driver.rs](./driver.rs)** Drives every render through one resumable recipe execution that steps its graph traversal with a tick wait after each step.
- **[edits.rs](./edits.rs)** Builds a photo's settings from its camera's defaults, family defaults and camera-derived numeric editing values.
- **[execute.rs](./execute.rs)** Executes typed graph operations with selective outputs and guarded GPU storage.
- **[family.rs](./family.rs)** Declares what the editor, shared rendering and the disk cache ask of a camera family.
- **[image_cache.rs](./image_cache.rs)** Holds images the application may show again, so the scheduler can drop them before working photos.
- **[memory.rs](./memory.rs)** Inventories shared processing owners and trims retained memory back to one caller-set target.
- **[preparation.rs](./preparation.rs)** Reuses bounded preparation per photograph, keyed by its other inputs, independently of decoded sensor ownership.
- **[quality.rs](./quality.rs)** Separates photographic processing quality from the image's working resolution.
- **[queue.rs](./queue.rs)** Orders submitted jobs by priority tier, then by rank, then by when each target joined the line.
- **[reduced.rs](./reduced.rs)** Prepares sensor data downsampled to the working scale and renders reduced working photos.
- **[scale.rs](./scale.rs)** Describes power-of-two sensor sampling and the covered, padded working grid.
- **[scheduler.rs](./scheduler.rs)** Owns the job queue, the working set and admission, and advances admitted jobs together one step per tick.
- **[settings.rs](./settings.rs)** Defines the authored recipe and the parameters of one render.
- **[source_preparation.rs](./source_preparation.rs)** Retains the two source-derived calibration statistics without owning sensor samples.
- **[speckle_controls.rs](./speckle_controls.rs)** Defines Merrill speckle detection thresholds and compact-neighborhood support.
- **[working_set.rs](./working_set.rs)** Retains native and reduced working photos in recency order and protects each one while a render holds its guard.

<!-- INDEX:END -->
