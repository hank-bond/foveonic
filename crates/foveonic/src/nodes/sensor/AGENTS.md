---
summary: "Sensor nodes prepare calibration and original-layer corrections before reconstruction."
---

# Sensor operations

Keep original samples and clipping provenance immutable. Preserve ordered repairs and stage-specific WB/noise preparation. Calibration also supplies the existing camera-color and geometry parameters. Shared RGB space definitions live in the color-space module and remain exposed through the image API.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[areas.rs](./areas.rs)** Reads the sensor rectangles a camera records, as whole coordinates on its stored samples.
- **[banding.rs](./banding.rs)** Prepares coordinate-only row-correction weights while keeping photo measurements on the GPU.
- **[blue_despeckle.rs](./blue_despeckle.rs)** Repairs immutable blue planes with paired dark-speckle, general-neighborhood, or neighbor-range equations.
- **[blue_mismatch.rs](./blue_mismatch.rs)** Repairs odd-phase blue runs, counting each column's run from zero.
- **[blue_pattern.rs](./blue_pattern.rs)** Removes directional blue phase patterns through explicit coarse masks and ordered pair corrections.
- **[blue_refresh.rs](./blue_refresh.rs)** Refreshes RGB blue from four spatial blue phases while preserving red and green.
- **[byte_mask.rs](./byte_mask.rs)** Sizes byte masks: one value from 0 to 255 per pixel, four pixels to a 32-bit word, each row starting on a new word.
- **[calibrated_defects.rs](./calibrated_defects.rs)** Repairs serial-matched persistent sensor locations before noise filtering and restores clipped defects afterward.
- **[calibration.rs](./calibration.rs)** Resolves metadata-derived calibration, white balance, camera color, and image geometry.
- **[camera_repair.rs](./camera_repair.rs)** Prepares ordered camera pixel repairs and dependency-safe batches of cluster searches.
- **[chroma_clusters.rs](./chroma_clusters.rs)** Repairs ordered RGB clusters by matching nearby valid three-by-three templates.
- **[chroma_repair.rs](./chroma_repair.rs)** Repairs ordered RGB defect records with directional and masked-neighborhood passes.
- **[clipping_layout.rs](./clipping_layout.rs)** Defines the packed clipping layout shared by sensor preparation and WGSL.
- **[color_field.rs](./color_field.rs)** Owns original evidence and working-grid GPU brightness/color recovery.
- **[column_gain.rs](./column_gain.rs)** Applies per-column affine gains while preserving triplet or six-channel sensor storage.
- **[defect_set.rs](./defect_set.rs)** Holds sparse defects as sorted pixel indices with a state of up to three bits each, searched in place or expanded on the GPU into a packed map.
- **[defringe.rs](./defringe.rs)** Reduces the color fringes that alignment leaves by matching the Merrill layers' local position and sharpness.
- **[despeckle.rs](./despeckle.rs)** Prepares camera-based thresholds and bounded dependency rounds for GPU speckle repair.
- **[dynamic_range.rs](./dynamic_range.rs)** Reconstructs near-saturated channels from GPU cell colors and ordered global color-ratio fits.
- **[estimated_iso.rs](./estimated_iso.rs)** Estimates processing ISO from camera histograms and reference metadata.
- **[fixed_point.rs](./fixed_point.rs)** Executes signed fixed-point layer correction and nonlinear matrix transforms with explicit numerical contracts.
- **[fppd.rs](./fppd.rs)** Corrects sparse RGB gains and paired mono defects with explicit numerical grids.
- **[highlight.rs](./highlight.rs)** Projects original camera clipping evidence and recovers highlights on the working grid.
- **[highlight_restoration.rs](./highlight_restoration.rs)** Preserves native highlight evidence and reconstructs saturated RGB through directional interpolation.
- **[hlp_calibration.rs](./hlp_calibration.rs)** Applies sparse blue correction and ordered shading while retaining pre-color scratch samples.
- **[layer_alignment.rs](./layer_alignment.rs)** Moves the middle and bottom Merrill layers onto the top layer along measured center-to-corner curves.
- **[layer_differences.rs](./layer_differences.rs)** Maps what still separates the lower sensor layers from the top layer after alignment: small local displacements and differences in blur.
- **[layer_offsets.rs](./layer_offsets.rs)** Measures from a photograph how far its middle and bottom sensor layers sit from the top layer, from the center to the corners.
- **[luma_cluster.rs](./luma_cluster.rs)** Repairs ordered mono clusters with parallel candidate scoring and stable source-order ties.
- **[merrill_areas.rs](./merrill_areas.rs)** States where a Merrill photograph and its image frame lie on the stored sensor.
- **[mod.rs](./mod.rs)** Prepares and corrects original camera layers before rendering-specific reconstruction.
- **[multiscale.rs](./multiscale.rs)** Filters sensor-layer color differences with scale-aware supports and a local calibration basis.
- **[noise_model.rs](./noise_model.rs)** Loads the shipped cap calibration's color basis and ISO-dependent native row priors.
- **[ordered_blue_repair.rs](./ordered_blue_repair.rs)** Groups ordered mono defect records into independent GPU batches without changing their dependencies.
- **[phase_extraction.rs](./phase_extraction.rs)** Extracts RGB and blue codes from triplets or phase cells with affine or channel-gain calibration.
- **[phase_gain.rs](./phase_gain.rs)** Resizes interleaved phase gain maps and corrects blue samples below a supplied threshold.
- **[pool.rs](./pool.rs)** Pools corrected numerical signals with complete edge cells and categorical provenance.
- **[red_detail.rs](./red_detail.rs)** Adds signed red-channel detail using a separable five-row binomial support.
- **[rgb_despeckle.rs](./rgb_despeckle.rs)** Removes isolated RGB excursions using immutable five-by-five neighborhoods.
- **[row_guard.rs](./row_guard.rs)** Bounds row offsets with scale-aware image evidence, Gaussian supports and layer covariance.
- **[shaders.rs](./shaders.rs)** Assembles the sensor shaders and their shared WGSL for kernel discovery.
- **[shield_noise.rs](./shield_noise.rs)** Predicts native green-magenta row and column errors from the original shield samples.
- **[signed_repair.rs](./signed_repair.rs)** Repairs signed RGB code values with ordered packed records or a vertically ordered despeckle sweep.
- **[sparse_repair.rs](./sparse_repair.rs)** Repairs sparse RGB defects with optional four-phase blue ghost and pattern passes.
- **[spatial_tables.rs](./spatial_tables.rs)** Prepare Merrill spatial gain grids from camera byte tables, aperture, focus, and chief-ray angle.

<!-- INDEX:END -->
