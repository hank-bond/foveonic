---
summary: "Merrill recipes share sensor corrections and technical color before photographic or editable DNG output."
---

# Merrill recipes

Keep Merrill preparation and composition here. Technical construction stops when all requested intermediate outputs exist. Color and Monochrome supply their code scale and tone context to the parent shared linear-edit recipe. Photographic rendering then adds the camera curve and saturation. Keep Merrill calibration and dedicated reconstruction here. The parent DNG recipe transfers the shared edit gain onto the technical base and leaves camera appearance to metadata.

Monochrome branches after the same sensor corrections, then uses its dedicated mixing, filtering and detail operations. Numerical operations stay beside their shaders and receive functional parameters.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[appearance.rs](./appearance.rs)** Resolves Merrill camera coordinates and selected photographic appearance for DNG.
- **[controls.rs](./controls.rs)** Answers what Merrill offers the editor and fits recipes to it.
- **[dng_base.rs](./dng_base.rs)** Composes Merrill technical DNG samples independently of shared photographic edits.
- **[inspection.rs](./inspection.rs)** Lists the Merrill stages that can be inspected and what each is compared against.
- **[layer_color.rs](./layer_color.rs)** Reads Merrill white-balance factors and the sensor color inputs for highlight recovery.
- **[layer_noise.rs](./layer_noise.rs)** Prepares native layer noise and shield correction in camera color coordinates.
- **[monochrome.rs](./monochrome.rs)** Authors sensor-layer monochrome filtering and finishing without the color reconstruction path.
- **[native_layers.rs](./native_layers.rs)** Composes Merrill native layer corrections before Color and Monochrome diverge.
- **[photographic.rs](./photographic.rs)** Hands Merrill's linear RGB to the shared edits with its camera tone table as the response.
- **[preview.rs](./preview.rs)** Prepares pooled calibrated sensor grids and frames the photograph on its whole cells.
- **[reconstruction.rs](./reconstruction.rs)** Composes Merrill tiled noise, directional conditioning and texture reconstruction.
- **[region.rs](./region.rs)** Describes the Merrill image frame, or a requested rectangle of it, as a buffer with a window.
- **[repair.rs](./repair.rs)** Selects camera-derived cutoffs and preserves ordered camera records for masked GPU correction.
- **[technical.rs](./technical.rs)** Coordinates Merrill native layers, tiled reconstruction and technical RGB finishing.

<!-- INDEX:END -->
