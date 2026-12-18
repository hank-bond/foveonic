---
summary: "Numerical fixtures record Foveonic's own stage output for small synthetic inputs and metadata-derived parameters."
kind: reference
---

# Stage output fixtures

Each fixture holds output Foveonic produced, mostly for a small synthetic input the fixture or its test supplies, and a few hold metadata-derived parameters. The tests named below recompute it and compare it exactly or within a tolerance that allows for differences between graphics adapters. [Test coverage](../../../../docs/testing-coverage.md#what-the-suite-tests) describes how to rerecord them after an intentional behavior change.

## Sensor stages

- `ordered-repair.json`: camera repair records over a 24×20 signed and headroom source, in list and reversed order. [Repair tests](../../src/render/recipes/merrill/repair_test.rs) check every sample at gains 0, 1 and 1.3. The records cover all seven layer combinations, partial masks, duplicate and adjacent records, borders and zero extremes.
- `complete-camera-repair.json`: raw and calibrated 64×64 samples, main and JPEG lists, noise model and packed clusters, with the repaired image, runtime overrides and detected records. [Camera repair tests](../../src/nodes/sensor/camera_repair_test.rs) check them at gains 0, 1 and 1.3.
- `dark-defect.json`: a 9×9 block around a dark defect and its eleven JPEG repair records, with the repaired block. Checked by [camera repair tests](../../src/nodes/sensor/camera_repair_test.rs).
- `despeckle.json`: a 64×64 source with speckles in every layer combination and its despeckled output, plus selected entries of the metadata threshold tables for gains `[2.3, 1.1, 0.8]` and adjustment `[15, 15, 5]`. Checked by [despeckle tests](../../src/nodes/sensor/despeckle_test.rs).
- `highlight.json`: calibrated samples and per-layer clipping flags, with restored output and 5×5 clipping density. Checked by [highlight tests](../../src/nodes/sensor/highlight_test.rs).
- `banding.json`: samples of the fitting basis and inverse for all three patch sizes, and per-row biases and contribution counts for a seeded 1600×640 source that [banding tests](../../src/nodes/sensor/banding_test.rs) regenerate.
- `signed-repair.json`: complete signed-code images before and after defect-list repair and both despeckle modes. Checked by [signed repair tests](../../src/nodes/sensor/signed_repair.rs).

## Color stages

- `noise-filters.json`: sampled bilateral, edge, base, diffusion and ratio outputs for an 80×72 synthetic signal, block radii, and the projection of a 2×2 tile layout. Checked by [reconstruction tests](../../src/nodes/color/reconstruction_test.rs).
- `noise-parameters.json`: metadata-derived noise parameters for six public Merrill example photographs under Sunlight white balance, and for each of the five noise choices the pattern thresholds and the recipe couplings. Checked by [noise tests](../../src/nodes/color/noise_test.rs).
- `reduced-filters.json`: global bilateral, filtered and edge planes, and restored bases and seeds at scales 0.75 and 0.5, for an 80×72 source. Checked by [reconstruction tests](../../src/nodes/color/reconstruction_test.rs).
- `column.json` and `column-presets.json`: column correction of an 80×112 striped, signed and headroom source, at gains 0, 1 and 1.3 and for all five banding positions. Checked by [reconstruction tests](../../src/nodes/color/reconstruction_test.rs).
- `pattern.json`: pattern offsets, masks and conditioned ratios at blends 0, 0.65 and 1. Checked by [pattern tests](../../src/nodes/color/pattern_test.rs).
- `chroma.json` and `chroma-recursive.json`: signed chroma output for composed-row and recursive support. Checked by [chroma tests](../../src/nodes/color/chroma_test.rs).
- `range-reduction.json`: factor-two and factor-four reduction of a 17×17 signed source. Checked by [range tests](../../src/nodes/color/range_reconstruction_test.rs).
- `log-reconstruction.json`: guided log reconstruction of four shapes. Checked by [log reconstruction tests](../../src/nodes/color/log_reconstruction_test.rs).
- `highlight-stream.json`: delayed highlight neutralization of six signed sources. Checked in [the stream module](../../src/nodes/color/highlight_stream.rs).
- `histogram-bilateral.json`: quantized histogram filtering and blending of a scalar plane for eight kernel, strength and level cases. Checked by [histogram filter tests](../../src/nodes/color/histogram_bilateral_test.rs).
- `blue-guided-filtered.json`: RGB and residual output of blue-guided restoration with a filtered blue plane. Checked by [blue-guided tests](../../src/nodes/color/blue_guided_reconstruct_test.rs).
- `monochrome.json`: directional, column, histogram, despeckle and sharpened output for a 48×48 monochrome input with sharp outliers. Checked by [monochrome tests](../../src/nodes/monochrome/tests.rs).

## Finishing stages

- `sharpen.json`: high-pass signal and final sharpening at amounts 0, 0.75 and 2, with quarter-code packing cases. Checked by [control shader tests](../../src/controls_test.rs).
- `channel-sharpen.json`: channel sharpening with wrapped sums for six normalization and amount cases. Checked by [channel sharpen tests](../../src/nodes/finish/color_sharpen_test.rs).
- `resize.json`: a 12×10 RGB crop resized at all four rotations, enlarged and anisotropically reduced. [Resize tests](../../src/nodes/finish/resize_test.rs) check the floating samples and [TIFF export tests](../../src/render/resize_export_test.rs) their RGB16 encoding.
- `resample.json`: polyphase metadata and RGB output for reduction and restoration at six scales. Checked by [resampler tests](../../src/nodes/finish/resample_test.rs).
- `root-detail.json` and `root-detail-rotated.json`: root conversion and signed detail of a cropped signed source, unrotated and at quarter turns. Checked by [root detail tests](../../src/nodes/finish/root_detail_test.rs).
- `signed-response.json`: 512 signed root RGB pixels and their detail plane, with the sRGB16 codes the signed response produces for exposure 0.6, shadows -0.2, contrast 0.4 and highlights 0.2. Checked in [the response module](../../src/nodes/finish/signed_response.rs).
