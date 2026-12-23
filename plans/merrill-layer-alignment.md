---
summary: "Try moving the lower Merrill layers onto the top layer by offsets measured in each photo, as an off-by-default control for photographic review."
---

# Merrill layer alignment

Requirements: [Merrill layer alignment](../docs/specs/merrill-layer-alignment.md).

The question was whether the three Merrill layers can be combined for more brightness and color resolution or subpixel accuracy, mostly for the DP3 Merrill. The layers share one sampling grid, so they cannot add resolution beyond it. The lens does displace them against each other, and removing that displacement recovers contrast and color accuracy at fine detail.

## Slice 1: control

- [x] Per-photo measurement on the CPU, cached with the other source statistics.
- [x] One resampling pass for color, monochrome, full size and reduced previews.
- [x] Checkbox in Detail, help text, `--align-layers`, control table entry and change reporting.
- [x] `foveonic layer-offsets` for checking photos without a GPU.
- [x] CPU checks listed in the requirements.
- [ ] The GPU check on displaced synthetic layers. Written, not run yet.
- [ ] A render of a real photo with the option on, in color and monochrome, at full size and as a preview.
- [ ] Speed and memory comparison with the option off and on.
- [ ] Photographic review on DP3 Merrill photos at 200%: high-contrast edges and fine branches halfway to the corners, close-focus subjects, and colored edges near the corners.

## Findings

Offsets are displacements from the top layer in native pixels. The checks used a second, independent measurement of the same photos from the phase of their spectra.

- DP3 Merrill offsets are small. In 55 photos the bottom layer sat 0.12 px away in the median and the middle layer 0.07 px. At 0.3 m the bottom layer reached 0.4 px. Three DP1 Merrill photos showed 0.31 to 0.36 px for the bottom layer.
- Offsets follow focus distance, not f-number. Correlation with one over distance was 0.89, and 0.06 with f-number. For the bottom layer, one fixed curve left 0.056 px, one curve per f-number left 0.064 px and the photo's own curve left 0.039 px.
- The finished measurement was scored on 23 photos outside that study, which include close focus, blurred surroundings and high ISO. The median bottom offset fell from 0.136 to 0.038 px and the middle one from 0.085 to 0.031 px. One of 20 bottom results and two of 21 middle results were worse than no correction, by less than 0.01 px. These photos also helped to choose the block weights and the fade, so they are not a fully independent check.
- Twelve photos of the study with little sharp detail or very close focus went from 0.127 to 0.068 px and from 0.074 to 0.045 px. One of ten results per layer was worse, by up to 0.015 px.
- Weighting blocks by their uncertainty matters at close focus, where most of the frame is blurred. Without it the 90th percentile of the remaining bottom offset was 0.120 px instead of 0.096 px.
- The curve must not continue past the sharp detail. Fits limited to the inner 45 to 65 percent of the radius were scored on blocks outside it. Holding the outward factor was worse than no correction in 70 of 95 cases, and fading over a quarter of the half-diagonal in 30.
- Slopes from two neighboring samples read offsets about 10 percent too large. Slopes from four samples removed that.
- Close focus remains the weak case. At 0.3 m or closer the remaining bottom offset was 0.08 to 0.28 px.
- One blur value per photo was tried and not kept, because it changes with the colors of the scene. The [defringe plan](./merrill-defringe.md) measures blur from fine detail in each part of the photo instead.
- Tried and not kept: building a finer grid from the displaced layers, because the bottom layer has most of the displacement and shows little more than noise near the sampling limit. That second reason comes from the measured noise and was not tested in a render.
