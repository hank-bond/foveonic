---
summary: "Merrill monochrome rendering mixes calibrated sensor layers before dedicated GPU filtering and exports editable linear monochrome DNG samples."
kind: reference
status: accepted
implementation: incomplete
---

# Monochrome rendering

This specification describes the Merrill monochrome recipe. Classic uses its [reference-derived monochrome route](./classic-rendering.md#monochrome-rendering).

## Processing

- Color and Monochrome must select distinct authored GPU recipes using the original Merrill X3F. Monochrome must mix calibrated sensor layers before its dedicated noise, column, despeckle, and detail operations. It must not desaturate the color reconstruction.
- Preserve immutable original provenance through shared calibration, camera repairs, highlight correction, speckle correction and row correction. Apply camera repairs automatically and keep highlight, speckle and row correction independently adjustable.
- The monochrome route must implement reference-style directional filtering, column-offset correction, histogram filtering, mono despeckling, signed detail, gain application, final mono sharpening, and mono tone. ColorDQ, color residual reconstruction and saturation must not affect its technical base. The monochrome pipeline applies Fine and Coarse Detail to the cleaned monochrome signal, with a separate size for each band. Neutral amounts bypass their spatial filters.
- Mixing must support the entire nonnegative R/G/B triangle, including isolated layers. Barycentric coordinates represent actual proportions and sum to one. White-balance gain normalization must account for gains already applied to the layers. Original reference sequential weight normalization is not required.
- Photographic arithmetic must remain on GPU. Host code may resolve camera parameters and prepare filter/tone tables. Necessary numerical or scheduling departures must be documented and tested against independently evaluated arithmetic.
- Preserve linear samples and headroom until the selected operation requires clipping or encoding. Match supported reference boundaries explicitly. Estimated ISO above 6400 currently has no established reference column-correction table and must report an unsupported request rather than substitute another algorithm.

## Interaction

- A Merrill or Quattro capture shot in the camera's monochrome mode must initially open with Monochrome rendering. Its As Shot color mode resolves to the color mode it recorded when the camera offers that mode for Color, and otherwise to Standard, the camera's normal look; this holds for the GUI, CLI and exports, so switching it to Color with As Shot renders. Capture mode must not disable saturation when Color rendering is selected. Saved edits and explicit color-look choices remain authoritative. Classic files carry no monochrome mark.
- A Color/Monochrome toggle must switch pipelines. Inactive mode-specific settings must survive switching, sidecar saving, and reopening.
- Monochrome must provide a Color Mix selector with labeled layer proportions and pure-layer corners. The Merrill camera recipe starts with equal proportions. The [adjustment reset rules](./editor-workflow.md#resetting-adjustments) also honor any saved family override. The [chromaticity mixer](./chromaticity-mixer.md) defines its presentation.
- Monochrome must support the shared native [multiscale noise](./merrill-multiscale-noise.md) and [banding](./merrill-banding.md) selections independently of its dedicated brightness noise amount.
- Show only controls relevant to the selected mode. Hide color mode, saturation and chroma reconstruction controls in Monochrome. Keep the disabled Saturation heading. In a [mixed selection](./multi-edit.md#participation-and-feedback) show Saturation for the color photos. Fine and Coarse Detail amounts and sizes remain available. See [family editing controls](./family-controls.md#requirements) for the planned sharing of the Detail switch, amounts and sizes. Hide the layer mixer and mono noise/column-banding controls in Color. Preserve all hidden values. White balance, exposure, tone, corrections, output sizing, and sharpening remain available in both modes.
- GUI, CLI, sidecars, inspection, interactive caching, TIFF, and DNG must use the same interpretation. Mode/mix changes must invalidate the appropriate cached stages without overwriting retained images. Inspection must list only supported outputs for the selected mode.

## Shared finishing

[Photographic finishing](./photographic-finishing.md) may request an independent color-guide branch for the eight-range [Color Editor](./color-editor.md). The native monochrome mixture and filtering remain authoritative for the detailed base. Guide generation must not depend on that mixture, creative saturation or tonal edits. Color Editor Lightness uses a cleaned linear color guide to derive a spatially stabilized brightness correction before tone. Neutral Lightness is an exact bypass. Hue and Saturation remain inactive in Monochrome. The same Lightness gain is used for Merrill Color and Monochrome, and active Lightness is baked into DNG linear samples. Independent monochrome reconstruction Detail is technical processing and applies to DNG samples.

## DNG

- Monochrome DNG must bake the selected layer mix, technical mono reconstruction and active pre-curve Color Editor Lightness, HDR, Local Contrast and Universal sharpening into linear samples. Exposure and global tone presentation must remain separate metadata, retaining tonal editing latitude. Spatial edits use the same gain as photographic rendering and preserve equal RGB channels.
- Changing the layer mix or restoring color requires regeneration from the original X3F and sidecar. Exported metadata documents the baked processing.
- Storage may use equal neutral RGB channels for reader interoperability. No source color can be recovered from that rank-one sample content. Single-channel container optimization is not required.

## Conformance

Checks cover pure-layer isolation, normalized mixtures, filter/column/detail arithmetic, neutral equal-channel output, mode-specific UI and persistence, cache switching and ownership, selective inspection, TIFF encoding, and DNG sample/presentation separation. Existing color rendering retains exact float and TIFF goldens.

GPU histogram columns initialize independently and use bin-major GPU scratch reused across fixed strips. Reference Float32 residual history across adjacent columns is not preserved. The column-parallel optimization preserves the original filter arithmetic within its modeled range. The histogram filters brightness up to 4095 camera codes and carries excess signal through per pixel. Histogram sums use that same bounded base, preventing recovered highlights from collapsing into one averaged bin or contaminating lower-valued neighbors. The arithmetic fixture's maximum difference is below 0.003 camera codes. Mono tone removes tiny Float32 Bezier plateau inversions with a prefix maximum, preserving a monotone DNG curve. Neither departure changes color rendering.

Seven original photographs produce finite neutral mono output. Adobe SDK 1.7.1 validates mono exports and independently decodes all tested stored samples exactly. The owner accepted the implemented photographic results. External-reader appearance and editing latitude remain unverified, as does broader high-ISO photographic quality. Details and known boundaries are in the [implementation plan](../../plans/archived/monochrome-rendering.md). Reader acceptance remains tracked in the [DNG export plan](../../plans/archived/dng-export.md).
