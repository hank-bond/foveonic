---
summary: "Merrill GPU reconstruction separates noise cleanup from independently sized Fine and Coarse brightness detail."
kind: reference
status: accepted
implementation: conforming
---

# Detail and noise processing

This specification describes Merrill color reconstruction. [Monochrome rendering](./monochrome-rendering.md) and Quattro retain their own algorithms and settings. The [family control requirements](./family-controls.md#requirements) describe how Merrill Fine Detail spans modes. The owner accepted the neutral portrait rendering and selected this approach to replace the earlier reference residual-gain restoration.

## Requirements

- Noise filtering and texture restoration must run on GPU through the shared GUI/CLI engine, including native TIFF/DNG export, reduced working grids and regional refinement.
- New Merrill photographs opened in the GUI without a saved recipe must start with Noise and Detail enabled independently. Existing explicit off selections remain authoritative. CLI selection remains explicit through reconstruction options.
- Chroma and Luma noise must control cleanup independently of texture contrast. Fine and Coarse detail must offer separate amounts and sizes. Broad shading must remain available at zero detail amounts.
- Native processing and inspection must retain native framing. [Merrill previews](./merrill-fast-preview.md) honor Noise and Detail on the requested working grid, independently of processing quality and regional bounds.
- Retained images and original sensor samples must remain immutable. Inspection must compute requested outputs without changing the photograph.

## Reconstruction

The horizontal recursive mean uses transposed RGB and edge layouts so neighboring GPU lanes access contiguous samples. It preserves each line's original arithmetic order and restores native tile layout before the vertical scan. RGB workspaces are reused, with one additional scalar edge buffer. Every coefficient consumed by the recursive mean must be converted from a gradient to a bounded filter weight, including the outer local-context columns. Finite source samples must not acquire nonfinite border values that spread into the image when Fine or Coarse support is enlarged.

The camera-derived noise base retains the reference implementation's bilateral/edge filtering, recursive means, diffusion and pattern conditioning at the middle noise selection. Metadata still selects full-resolution, reduced local or global filtering as described in [reduced reconstruction](./reduced-reconstruction.md). [Column conditioning](./column-conditioning.md) retains its separate five Banding noise presets. Shared calibration, repair, despeckle, [row correction](./row-banding.md), and [highlight restoration](./highlight-restoration.md) retain their positions.

Luma noise blends original column-conditioned brightness toward cleaned brightness. The stabilizing epsilon in the conditioned ratio is undone before restoration. Chroma noise blends original and filtered sensor-layer color proportions at a common camera-weighted brightness. Both choices run from 0 to 4, starting at 2. Luma cleanup is linear in that choice. Chroma cleanup uses `1 - (1 - choice/4)^2`, removing three quarters of chromatic residual at the middle setting. These edits do not change base filtering, pattern selection, automatic ColorDQ, or texture gain. Zero cleanup with unit detail must reproduce the column-conditioned sensor samples exactly, including signed shadows. Other selected sensor corrections still apply.

Fine and Coarse amounts act on log-luminance residual bands over a range from zero through three. Zero suppresses a band, one restores it neutrally, and higher amounts enhance it. Four separable binomial steps start with native strides 1, 2, 4 and 8. The first pair separates Fine from Coarse. The last pair separates Coarse from broad shading, which is always restored at unit strength. Fine size and Coarse size independently dilate these pairs from 0.5× to 2×, starting at 1×. Fractional taps interpolate between samples. The bands share their boundary, so changing Fine size also changes the smaller-scale edge of Coarse. Maximum support is 60 pixels inside the existing 64-pixel processing-tile context. Reduced previews scale the default strides to their working grid before applying size multipliers.

With Fine Amount away from one and Coarse Amount at one, restoration and inspection need only the first pair of blur steps. The broad shading and Coarse terms recombine at the Fine boundary.

Both detail amounts start at one. At those values, the bands recombine neutrally and the spatial pyramid is skipped, including for the neutral change map. One effective-control resolver treats disabled and neutral detail identically for recipe construction, inspection availability and GPU preparation. Saved enable choices and sizes remain unchanged. With Noise off and Detail neutral, the recipe bypasses the entire optional filtering foundation. When luminance cleanup is zero, photographic texture processing must not depend on luminance diffusion or pattern conditioning. Explicit inspection of those stages may still run them. Column-only cleanup must not require the filtered base. Lower amounts deliberately soften their bands. These frequency bands cannot distinguish hair from pores at the same scale.

Restoration stays in calibrated sensor tiles. The tiles are stitched into one layer image before camera color conversion and ColorDQ, which each run once on that image. ColorDQ uses its camera-derived amount with the middle-preset cap unless manually set. [Final sharpening](./native-sharpening.md) remains a separate edit using the actual reconstructed RGB. Merrill color Auto sharpening uses the camera noise-table base. Manual sharpening retains its meaning.

### Weak-reference chroma safeguard

When chroma cleanup is selected, texture restoration must protect weak filtered color estimates from coloring extra restored brightness. The safeguard uses the existing filtered layers, conditioned input and noise model in the texture pass. It must not add a separate image pass, neighborhood search or mask buffer.

The accepted gain transition is 1–2. The weak-reference signal-to-noise proxy fades from full correction at 0.5 to none at 2. Input/reference disagreement uses a 0.20–0.45 transition between camera-weighted color fractions. These factors multiply with the active chroma cleanup weight. The noise scale comes from the unfiltered model and is a conservative selection proxy, not calibrated uncertainty for the filtered reference.

Only extra restored brightness is made neutral. Reference color at its own brightness remains. Neutrality and preserved linear RGB luminance must use the same sensor-to-RGB conversion as the following technical color stage. DNG uses its technical, unselected color conversion. The correction must remain inside the active sensor rectangle on native and reduced grids. Nonpositive or unreliable denominators bypass it. Zero chroma cleanup and disabled Noise must bypass the correction. Monochrome retains its independent reconstruction.

The safeguard must share GUI, CLI, TIFF, DNG, native, reduced and regional processing. Its variance model and color couplings must participate in cache identity. `texture.change` continues to describe the selected Fine/Coarse brightness bands, independently of chroma cleanup. No new setting or sidecar field is introduced.

## Controls and inspection

`Settings::reconstruction` stores shared `noise::Controls`. Merrill has independent Noise and Detail section checkboxes, styled with the same subdued text as other section headings. Noise contains a Method dropdown followed by Chroma, Luma and Banding rows. Reference remains the default method. The optional [multiscale methods](./merrill-multiscale-noise.md) add joint layer filtering with Rows or Rows + Columns shield correction through the same Noise section. Detail contains Fine and Coarse amounts, each paired with a Size row inside its linked group without additional indentation. Unchecked sections keep their controls visible but disabled so the layout remains stable. Each section sizes its own compact label column. Slider tracks and numeric fields remain aligned within each section. Numeric fields should fit normal signed values without an extra em of unused width. ColorDQ gain remains under Noise → Advanced with its existing automatic/manual toggle.

Disabling a section must preserve all its values. Disabled Detail uses unit Fine/Coarse amounts and skips the spatial detail pyramid. Disabled Noise bypasses chroma/luma cleanup and column correction. Detail can still use the filtered sensor base to separate its frequency bands. Disabling both groups bypasses their tile processing. An enabled neutral Detail section with Noise off takes the same bypass. Automatic ColorDQ follows Noise independently of Detail. Explicit ColorDQ gain remains authoritative, including zero. Shared sensor corrections remain independently selectable. Reduced overviews honor both groups and ColorDQ under either processing-quality policy.

CLI controls are `--reconstruction` and `--no-reconstruction`, `--noise` and `--no-noise`, `--detail-restoration` and `--no-detail-restoration`, `--merrill-noise-method`, `--chroma-noise`, `--luma-noise`, `--banding-noise`, `--fine-detail`, `--coarse-detail`, `--fine-size`, and `--coarse-size`. Any of them except `--no-reconstruction` enables reconstruction, starting from the camera family's defaults. `--no-reconstruction` turns Classic processing off. Merrill and Quattro turn noise and detail off with `--no-noise` and `--no-detail-restoration`, and refuse `--no-reconstruction`. `--smooth-crisp` belongs to Quattro. They come from the engine's [control table](../../crates/foveonic/src/render/controls.rs).

Useful inspection roots include:

| Output | Meaning |
| --- | --- |
| `noise.layers` | Filtered calibrated sensor base. |
| `noise.edges` | Recursive smoothing weights, nominal 0–1. |
| `column.layers` | Column-conditioned sensor input. |
| `detail.raw-ratio` / `detail.ratio` | Brightness ratios before/after pattern conditioning, neutral 1. |
| `pattern.mask` | Pattern-conditioning selection, independently of camera defects. |
| `texture.change` | Combined Fine/Coarse gain relative to neutral detail, excluding denoising and later color/sharpening. |
| `color.rgb` / `color-dq.rgb` | Restored sensor layers converted to working RGB before/after ColorDQ. |
| `reconstruction.rgb` | Working RGB after reconstruction, color conversion and ColorDQ. |
| `detail.signal` | Signed high-pass of reconstructed RGB for optional final sharpening. |

`texture.change` is a scalar multiplicative brightness map. One displays as middle gray, lighter means increased and darker means decreased brightness. Both amounts at one produce flat gray. Set an amount away from one to inspect the effect of its size. Individual Fine/Coarse inspection maps are retired. `reconstruction.rgb` names the image after color conversion and ColorDQ, so it has no before/after comparison pair of its own.

## Saved settings

The independent enable flags, four texture amounts and sizes persist with the recipe. Omitted fields use the shared defaults. Reconstruction controls and texture controls deserialize directly into the current schema. Retired override tables and experimental enable fields have no reader. Quattro retains its independent Smooth/Crisp field. Merrill does not apply or rewrite that inactive field. Loading alone must not rewrite sidecars.

The old linked-control UI, residual-gain kernels, core-only detail projection and comparison generator are removed. Pattern preparation uses camera metadata and processing geometry independently of cleanup controls. The camera-derived base algorithms and their attribution remain.

## Validation

Checks cover fixed camera-base parameters, independent cleanup endpoints, signed identity, spatial band response, size bounds, exact combined-change mapping, neutral pyramid bypass, independent group toggles, selective inspection, and retained ownership. Native-resolution checks cover cached/fresh edits, regional seams and corners, all four orientations, Fast behavior, Full continuation, TIFF and DNG geometry. Sidecar checks cover current defaults, strict schema handling and save/reload. The earlier filter-layout optimization was validated with exact sensor-base and final floating-point replay. The weak-reference safeguard intentionally changes eligible restored color. Cross-platform photographic/runtime checks remain unperformed.

Weak-reference checks cover false-color repair, noisy but correct color, supported detail, active bounds, zero cleanup, nonneutral texture, matrix neutrality and cache dependencies. Seven Merrill photographs across all five Chroma choices compare the fused output with the approved standalone correction. Final photographic continuation is checked separately. Completed texture timings compare the fused pass with the pre-adoption baseline. Appearance-cache revision changes invalidate older rendered previews without discarding decoded source bundles.

Merrill speckle controls belong to Noise as specified in [Merrill speckles](./merrill-speckles.md). Camera-record pixel repair retains its Corrections scope.
