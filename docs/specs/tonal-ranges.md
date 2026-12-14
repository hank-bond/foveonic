---
summary: "Shared HDR controls use a multiscale spatial base before camera tone and bake their brightness response into DNG."
kind: reference
status: accepted
implementation: incomplete
---

# Tonal ranges

## Experiment

Classic, Merrill and Quattro Color and Monochrome must offer Blacks, Shadows, Highlights and Whites controls. After rejecting the first darktable-inspired response, the owner selected a replacement grounded in spatial HDR research. The owner reviewed Global/Spatial and selected the spatial approach. Global must be removed from the UI and processing choices.

Controls range from -1 to +1. Positive values brighten the selected range and negative values darken it. Values are normalized amounts rather than stops. Zero adjustments must preserve the selected base appearance exactly and skip the additional HDR work. Camera remains the default base. The optional [regional adaptive](./adaptive-tone.md) response remains active when HDR amounts are zero. Input fields must fit the controls' complete range without resizing the editor panel when values change or the pointer moves. Settings serialize normalized amounts directly. Percentage-based experimental readers and per-control schema versions are removed.

HDR must derive a multiscale edge-preserving brightness base and preserve local detail through the coordinated response. Its tonal pivot must follow our selected camera curve and Exposure. Blacks must account for the shadow response and Whites for the highlight response. Existing camera-curve settings must remain available without silently changing saved recipes.

Photographic pixel arithmetic must run on the GPU. Inspection must expose the brightness base and adjusted linear RGB. Amount changes must reuse unchanged inputs and the spatial base through the existing bounded render session. Quality and Speed must preserve framing and use consistent spatial support on each selected working grid. Source samples and retained outputs must remain immutable. The mathematical response may follow the researched HDR operation without claiming complete application appearance or bitwise spatial-filter equivalence.

## Export boundary

DNG must bake active HDR into its linear samples using the same brightness gain as native photographic rendering. The selected camera curve and Exposure still determine the HDR pivot, while the camera appearance itself remains in DNG metadata. The shared pre-curve recipe also includes sensitivity, Local Contrast and Universal sharpening, so export applies their combined gain once. Neutral controls, Reference tone and the Tone section bypass must preserve the established DNG sample recipe.

The original X3F and sidecar remain the editable source. DNG is an edited derivative and cannot recalculate a baked spatial adjustment. Control help must identify this boundary. Camera adapters must preserve their technical sample basis and required reconstruction. Dehaze remains outside this work.

## Evaluation

Review portraits, bright skies, textured objects and deep shadows. Check exact neutral output, range selectivity, native response samples, finite signed/headroom samples, region/full consistency, cached/fresh equality, and completed rendering cost. The spatial response has owner photographic approval. Further tuning remains possible.

### Processing guide policy

[Quality](./processing-quality.md) derives Dynamic Range guidance from complete working-grid RGB through the shared half-grid brightness filter and gain anchors. Speed may use a smaller guidance input after the preceding edits. The photographic image retains its requested working resolution in both policies. The selected policy applies equally to Whole, native-detail regions and their continuations. Regional bounds must not select an approximation. Each policy must preserve sampling alignment and cached/fresh equality. Quality must also preserve overlapping pixels between a region and its Whole continuation. In Speed a Whole render area-averages its own pixels for the guide while a region prepares it from the camera, so those may differ slightly. Photographic and DNG exports use native Quality processing.

The earlier regional-only half-resolution guide experiment and its pending photographic comparison remain recorded in the [loupe investigation](../../plans/archived/loupe-motion-diagnostics.md#separate-reduced-dynamic-range-guide). The selected Quality/Speed contract now controls approximation independently of regional bounds.

Implementation, source-study findings and measured limitations are recorded in the [experiment plan](../../plans/archived/tonal-ranges.md). Further work needs a new plan.
