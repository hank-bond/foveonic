---
summary: "Specifications record agreed application, graph, and output behavior independently of implementation progress."
---

# Specifications

Read the specification relevant to the work and its linked dependencies. Follow [`contributing.md`](../contributing.md) when changing requirements or their status. Acceptance records owner agreement. Implementation status records whether code and evidence satisfy the requirements.

These specifications capture the agreed scope. Detailed algorithm, format, and interface choices are discussed with the owner as implementation reaches them.

<!-- INDEX:START -->

<!-- Generated from document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

- **[adaptive-tone](./adaptive-tone.md)** _(accepted, incomplete, reference)._ Regional base responses fit useful detail visibility with shared tuning limits independently of artistic tone edits.
- **[advanced-color-range](./advanced-color-range.md)** _(accepted, conforming, reference)._ Advanced Color Range uses soft hue and saturation selections for saved HSL edits.
- **[application-workflows](./application-workflows.md)** _(accepted, incomplete, reference)._ A personal Merrill X3F app shares processing settings and one image engine between its GUI and batch CLI.
- **[browser-previews](./browser-previews.md)** _(accepted, conforming, reference)._ Small embedded thumbnails appear immediately and asynchronous cached previews follow the latest photographic render.
- **[browser-review](./browser-review.md)** _(accepted, conforming, reference)._ Three browser views share star ratings, metadata sorting and text/rating filters without changing photographic recipes.
- **[camera-pipelines](./camera-pipelines.md)** _(accepted, incomplete, reference)._ How camera families, pipelines, steps, methods and recipes relate, what crosses the shared RGB boundary, and how a camera outside X3F is decoded.
- **[capture-record](./capture-record.md)** _(accepted, incomplete, reference)._ One typed record states a photograph's family, extent, capture details and recorded choices, so shared code and the app do not read a format's own metadata.
- **[chromaticity-mixer](./chromaticity-mixer.md)** _(accepted, conforming, reference)._ The monochrome layer mixer presents preserved proportions inside a fixed dashed triangle on a CIE xy illustration.
- **[classic-rendering](./classic-rendering.md)** _(accepted, incomplete, reference)._ Classic photographic rendering uses format-selected decoding and family-authored recipes with functional GPU operations and shared engine resources.
- **[color-editor](./color-editor.md)** _(accepted, conforming, reference)._ A shared linear Color Editor adjusts eight subject-color ranges with Hue, Saturation and Lightness controls.
- **[color-field](./color-field.md)** _(accepted, incomplete, reference)._ Color-field highlight reconstruction separates brightness and color in GPU passes with immutable source reliability, bounded boundary recovery and optional local color-evidence selection.
- **[column-conditioning](./column-conditioning.md)** _(accepted, conforming, reference)._ GPU column conditioning corrects raw processing tiles after base filtering and before luminance/detail estimation, retaining native windows, cuts, ordered means, strict eligibility, and clipping.
- **[cropping](./cropping.md)** _(accepted, conforming, reference)._ A saved rectangular crop shares oriented framing across preview, navigation and exports.
- **[dehaze](./dehaze.md)** _(accepted, incomplete, reference)._ Dehaze adds automatic haze-color estimation and manual shadow-color picking in Corrections.
- **[despeckle](./despeckle.md)** _(accepted, conforming, reference)._ Full-image GPU despeckling detects channel extrema and corrects them in deterministic reference order, independently of camera-record repair.
- **[detail-and-noise](./detail-and-noise.md)** _(accepted, conforming, reference)._ Merrill GPU reconstruction separates noise cleanup from independently sized Fine and Coarse brightness detail.
- **[direct-color-editing](./direct-color-editing.md)** _(accepted, conforming, reference)._ Direct color editing selects existing color ranges from the photograph and changes their HSL sliders through dragging.
- **[disk-cache](./disk-cache.md)** _(accepted, conforming, reference)._ A bounded temporary disk LRU keeps selection records and display previews of opened photos, each used only after re-checking its original's identity; photos are always decoded from their files when shown or exported.
- **[display-color-management](./display-color-management.md)** _(accepted, incomplete, reference)._ Display colors follow each image's declared encoding and the host monitor's active profile.
- **[editing-sidecars](./editing-sidecars.md)** _(accepted, conforming, reference)._ Original X3Fs and editing recipes in a visible source-folder subdirectory are authoritative.
- **[editor-workflow](./editor-workflow.md)** _(accepted, conforming, reference)._ Editor tools share As Shot white-balance bias, scoped presets, architecture defaults and transient Before comparisons.
- **[family-controls](./family-controls.md)** _(accepted, conforming, reference)._ Family-authored editing panels share widgets and use processing-owned capabilities and defaults.
- **[gui-screenshot](./gui-screenshot.md)** _(accepted, conforming, reference)._ An explicit Cargo task refreshes a lossless WebP README screenshot using the shared local example-photograph cache.
- **[gui-workspace](./gui-workspace.md)** _(accepted, incomplete, reference)._ The GUI uses a persistent three-pane workspace with a reflowing organizer, current-buffer scopes, and reorderable editor sections.
- **[highlight-restoration](./highlight-restoration.md)** _(accepted, conforming, reference)._ Classic highlight restoration uses immutable original saturation provenance, ordered donor statistics, and clipped-neighborhood conditioning before despeckle.
- **[image-information-bar](./image-information-bar.md)** _(accepted, conforming, reference)._ A compact image information bar shows capture settings, filename, and visible-region dimensions and coordinates for photographic review.
- **[import-workflow](./import-workflow.md)** _(accepted, conforming, reference)._ Import mode reviews sources without source-side writes and carries selected originals, edits, and hidden-file decisions to a destination.
- **[interactive-rendering](./interactive-rendering.md)** _(accepted, incomplete, reference)._ Interactive editing uses per-photo render intents, immutable results, bounded worker scheduling and image-first delivery.
- **[lightness-inversion](./lightness-inversion.md)** _(accepted, conforming, reference)._ Tone, Saturation and Color Range omit the experimental lightness inversion effect.
- **[merrill-banding](./merrill-banding.md)** _(accepted, conforming, reference)._ Merrill banding correction targets sensor-aligned offsets across multiple row and column widths while retaining natural grain and real color.
- **[merrill-defringe](./merrill-defringe.md)** _(draft, incomplete, reference)._ An optional Merrill Defringe step follows Align layers and matches the layers' local position and sharpness, which reduces the color fringes that alignment leaves at edges.
- **[merrill-fast-preview](./merrill-fast-preview.md)** _(accepted, incomplete, reference)._ Merrill previews use the shared working-scale and processing-quality policies while preserving camera controls and native framing.
- **[merrill-layer-alignment](./merrill-layer-alignment.md)** _(draft, incomplete, reference)._ An optional Merrill Align layers step moves the middle and bottom sensor layers onto the top layer by offsets measured in each photo from the center to the corners.
- **[merrill-multiscale-noise](./merrill-multiscale-noise.md)** _(accepted, conforming, reference)._ Optional Merrill multiscale layer filtering combines chroma cleanup with fixed shield-based row or row-and-column correction.
- **[merrill-speckles](./merrill-speckles.md)** _(accepted, conforming, reference)._ Merrill Noise owns reference and Compact speckle detection with shared three-layer Compact repair.
- **[monochrome-rendering](./monochrome-rendering.md)** _(accepted, conforming, reference)._ Merrill monochrome rendering mixes calibrated sensor layers before dedicated GPU filtering and exports editable linear monochrome DNG samples.
- **[multi-edit](./multi-edit.md)** _(accepted, incomplete, reference)._ Independent browser and viewport selections support bounded relative multi-photo editing with viewport-only tools.
- **[native-sharpening](./native-sharpening.md)** _(accepted, incomplete, reference)._ Optional GPU sharpening uses signed high-pass before exposure/tone, with distinct color-proportional and additive monochrome applications.
- **[neutralize-shadows](./neutralize-shadows.md)** _(accepted, conforming, reference)._ Neutralize shadows selectively reduces green and magenta casts in dark, nearly neutral regions.
- **[output-strategies](./output-strategies.md)** _(accepted, incomplete, reference)._ DNG preserves editing latitude, while TIFF, JPEG, PNG and JPEG XL bake the selected rendering.
- **[pattern-conditioning](./pattern-conditioning.md)** _(accepted, conforming, reference)._ GPU pattern conditioning deterministically permutes selected near-neutral luminance ratios after native grouped min/max masking and before sensor-space texture restoration.
- **[performance-diagnostics](./performance-diagnostics.md)** _(accepted, incomplete, reference)._ Shared application diagnostics connect interaction, scheduling, caching, CPU/GPU work and delivery to reproducible correctness and performance checks.
- **[photographic-finishing](./photographic-finishing.md)** _(accepted, conforming, reference)._ Shared photographic adjustments include Universal tone, a linear Color Editor and sharpening alongside camera-derived methods.
- **[photographic-help](./photographic-help.md)** _(accepted, conforming, reference)._ Control help explains photographic effects in plain English, with reviewed A/B crops where they teach the adjustment clearly.
- **[pipeline-handover](./pipeline-handover.md)** _(accepted, incomplete, reference)._ Each camera family hands its RGB image to one shared function through one handover value, and a render resolves its settings once.
- **[pipeline-inspection](./pipeline-inspection.md)** _(accepted, incomplete, reference)._ Pipeline inspection requests named node outputs, executes their dependencies, and retains only selected artifacts and checkpoints.
- **[processing-graphs](./processing-graphs.md)** _(accepted, incomplete, reference)._ Internal processing DAGs use typed connections, camera-derived parameters, node settings, and selectable algorithms for sensor and tone processing.
- **[processing-quality](./processing-quality.md)** _(accepted, incomplete, reference)._ Quality and Speed select processing fidelity independently of automatic image resolution and regional bounds.
- **[profiling](./profiling.md)** _(accepted, incomplete, reference)._ Profiling separates ordinary completed work, synchronized GPU diagnostics, and native feedback with reproducible context.
- **[quattro-fast-preview](./quattro-fast-preview.md)** _(accepted, conforming, reference)._ An optional Quattro Fast preview reduces rendering resolution while preserving Full exports and native viewport coordinates.
- **[quattro-input](./quattro-input.md)** _(accepted, conforming, reference)._ Quattro input preserves mixed-resolution sensor codes and exposes independently sized inspection planes.
- **[quattro-rendering](./quattro-rendering.md)** _(accepted, conforming, reference)._ Quattro recipes share numerical reconstruction and finishing while preserving camera-specific calibration.
- **[quick-look-previews](./quick-look-previews.md)** _(accepted, incomplete, reference)._ macOS Quick Look shows embedded X3F thumbnails in Finder and renders space-bar previews with the shared engine, at a reduced working size unless the application's settings choose otherwise.
- **[recorded-settings](./recorded-settings.md)** _(accepted, incomplete, reference)._ Auto follows the picture settings a raw file records, mapped per camera family, and otherwise an estimate from the photo or the camera's default.
- **[reduced-reconstruction](./reduced-reconstruction.md)** _(accepted, conforming, reference)._ Metadata-selected eighth-step reconstruction uses native polyphase reduced local or whole-image fixed filtering, restores full tile geometry, and preserves explicit transposed pattern scratch provenance.
- **[releases](./releases.md)** _(accepted, incomplete, reference)._ Release tags build signed macOS and unsigned Windows archives into draft GitHub Releases without publishing them.
- **[render-nodes](./render-nodes.md)** _(accepted, incomplete, reference)._ Each render node lives beside its shaders and declares its ports, spatial requirements, identity and cache key. The executor sizes the work and measures allocations.
- **[render-orchestration](./render-orchestration.md)** _(draft, incomplete, reference)._ Render runtime goals clarify application ownership, responsive interaction and work coordination, with execution owned by the core Scheduler.
- **[render-preparation](./render-preparation.md)** _(accepted, conforming, reference)._ Interactive rendering reuses immutable preparation and compact exact step identities without retaining unnecessary native data.
- **[render-resources](./render-resources.md)** _(accepted, conforming, reference)._ Owned GPU render results separate image processing from display and export, with explicit pixel meaning and geometry.
- **[render-scheduling](./render-scheduling.md)** _(accepted, incomplete, reference)._ One core Scheduler owns the prioritized job queue and the working set, admits jobs against the user memory target and advances them together one step per tick.
- **[rotation](./rotation.md)** _(accepted, conforming, reference)._ Saved Straighten, Freehand and relative quarter turns share crop geometry across display and exports.
- **[row-banding](./row-banding.md)** _(accepted, conforming, reference)._ GPU row-banding correction fits the native geometric patch banks, rejects scene-correlated residuals, and subtracts bounded additive per-row sensor bias before reconstruction.
- **[saturation](./saturation.md)** _(accepted, conforming, reference)._ Saturation is independent of Tone and Color Range, with Reference and gamut-aware Universal processing.
- **[saved-file-migrations](./saved-file-migrations.md)** _(accepted, conforming, reference)._ Saved files carry their format version, the app reads only the current one, and separate steps bring what earlier versions saved into it when the person asks.
- **[sensor-defect-calibration](./sensor-defect-calibration.md)** _(accepted, conforming, reference)._ User cap calibration must distinguish general noise distributions from camera-specific sparse pixel defects.
- **[session-history](./session-history.md)** _(accepted, incomplete, reference)._ Portable sessions restore the workspace from disk while application undo and each photograph’s persistent history have different lifetimes.
- **[slider-test-sessions](./slider-test-sessions.md)** _(accepted, conforming, reference)._ Native correctness checks reuse an application session unless they depend on how the app starts or stops, while preserving independent case inputs and image assertions.
- **[small-previews](./small-previews.md)** _(accepted, incomplete, reference)._ Power-of-two working grids reduce corrected sensor layers before the complete camera and photographic pipeline.
- **[smart-preview](./smart-preview.md)** _(accepted, incomplete, reference)._ Smart preview chooses processing resolution from displayed pixel demand and refines native detail through supported visible regions.
- **[support-logging](./support-logging.md)** _(accepted, conforming, reference)._ Persistent support logs preserve launch context, startup progress and actionable failures for user-supplied issue reports.
- **[tiger-rendering](./tiger-rendering.md)** _(accepted, conforming, reference)._ Tiger uses its native calibrated single-frame route while sharing proven numerical operations with Quattro.
- **[tonal-ranges](./tonal-ranges.md)** _(accepted, incomplete, reference)._ Shared HDR controls use a multiscale spatial base before camera tone and bake their brightness response into DNG.
- **[view-planning](./view-planning.md)** _(accepted, incomplete, reference)._ Every viewport photo is one view whose looks, images in use and layers come from one pure planner, with one image store, one reconcile rule and no per-mode request paths.
- **[viewport-workflows](./viewport-workflows.md)** _(accepted, incomplete, reference)._ Smart overview sizing, persistent photograph views and a native-detail loupe share explicit viewport requirements.
- **[web-build](./web-build.md)** _(draft, incomplete, reference)._ The desktop interface also builds for Chromium browsers, where one platform owner supplies cooperative threads, chosen files and downloads in place of the operating system.
- **[white-balance-picker](./white-balance-picker.md)** _(accepted, conforming, reference)._ A neutral-patch eyedropper saves Custom white balance with independent Warmth and Tint fine adjustments.
- **[workspace-status](./workspace-status.md)** _(accepted, conforming, reference)._ Workspace activity separates live progress from retained launch history of file operations, tool communications and errors.
- **[x3f-input](./x3f-input.md)** _(accepted, conforming, reference)._ X3F loading distinguishes damaged originals from unsupported variants and preserves supported RAW resolution modes.

<!-- INDEX:END -->
