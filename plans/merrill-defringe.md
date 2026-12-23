---
summary: "Reduce the color fringes that Align layers leaves by matching the Merrill layers' local position and sharpness, as an off-by-default control for photographic review."
---

# Merrill defringe

Requirements: [Merrill defringe](../docs/specs/merrill-defringe.md).

[Align layers](./merrill-layer-alignment.md) leaves some purple and green fringing, mostly on the DP1 Merrill. This plan reduces it.

## Slice 1: control

- [x] Per-photo map on the CPU, cached with the other source statistics.
- [x] Three GPU passes for color, monochrome, full size and reduced previews.
- [x] Checkbox below Align layers, help text, `--defringe`, control table entry and change reporting.
- [x] CPU checks listed in the requirements.
- [x] Independent review. Its findings are fixed: noise taken for missing detail, the inspection channels of `defringe.layers`, exact copies where the map is zero, one shared resampling source, and tests for noise and for reading the map.
- [x] The GPU checks, on software renderers under Linux and Windows.
- [x] Full-size color renders of nine sample photos and one in monochrome, on the Windows software renderer. The [alignment plan](./merrill-layer-alignment.md#findings) has the results.
- [ ] A preview in the app with the option on, and a run on a hardware GPU.
- [ ] Speed and memory comparison with the option off and on.
- [ ] Photographic review at 200%: branches against snow and sky on DP1 Merrill photos, distant texture on DP3 Merrill photos, and subjects in front of a distant background.

## Findings

Fringes were measured as the average color across thousands of edges, where noise cancels. The numbers are the largest difference between green and the mean of red and blue, as a percentage of the brightness step, for edges that brighten outward and inward. They come from a copy of the calculation outside the app and the camera's color matrix, without the app's tone curve. Renders of nine other photos in the app gained far less by this measure.

| Photo and distance from the center | Recorded | Align layers | With Defringe |
| --- | --- | --- | --- |
| DP1M0050, inner 35% | 26 and 27 | 8 and 8 | 4 and 4 |
| DP1M0050, 35 to 60% | 50 and 48 | 13 and 10 | 7 and 6 |
| DP1M0050, 60 to 85% | 70 and 68 | 27 and 16 | 17 and 11 |
| DP3M6697, inner 35% | 10 and 7 | 6 and 7 | 2 and 3 |
| DP3M6697, 35 to 60% | 13 and 11 | 6 and 5 | 2 and 3 |
| DP3M6697, 60 to 85% | 15 and 8 | 5 and 5 | 3 and 4 |

- The bottom layer of the DP1 Merrill was softer than the top layer by 0.05 to 0.2 square pixels in the sharp photos at f/5.6 and f/6.3. On the DP3 Merrill the sign changes from photo to photo. In two photos the top layer was the softer one by 0.3 to 0.7 square pixels near the center, and in others the layers were nearly alike.
- One blur value per photo is not enough. The map was scored on blocks that were left out of it. For the bottom layer's blur the error fell from 0.146 without correction to 0.052 in DP1M0050 and from 0.370 to 0.117 in DP3M6697. One value per photo left 0.108 and 0.317.
- The displacements that remain after alignment are predictable too. In the outer frame of DP1M0050 the bottom layer's horizontal error fell from 0.112 to 0.040 px.
- The map alone is not safe. In DP3M6697 a person stands in front of distant rocks, and the map of the rocks drew red outlines around a yellow jacket. The local fit removed them. On a scene with known answers, a wrong map raised the color error at edges from 1.00 to 4.60 without the fit and to 1.08 with it. A correct map lowered it from 4.04 to 1.43 without the fit and to 1.53 with it. In another scene a wrong map still raised the error from 1.07 to 2.04 with the fit, against 10.72 without it.
- Estimating the gain first and the missing share afterwards was not enough. Its gain came out too large for a layer that was already sharp. Both must come from one fit.
- The guide's noise is also part of the lost detail, so the fit alone took noise for missing detail and copied it. In blocks that hold only noise, fine noise rose by up to 66% in one block of ten. Requiring confirmation by the softer layers limits this to 11% and costs one to two percentage points of fringe on the DP3 Merrill. The limits were chosen on one strip of DP3M6697 and held on three other strips of both photos.
- The sharpest layer can change inside the window around a pixel. What the pixels on the far side lost belongs to other layers, and mixing both left a strip of fringes. In a synthetic scene the middle layer's error was 8.0 without the step, 1.0 with it and 5.0 along such a line. Leaving out pixels with another guide brings the line to 1.0. A fixed place for each layer's lost detail only reached 2.4, because the guides also differ in gain.
- Weighing the fit by the third layer, or subtracting the expected noise from it, also stopped the noise. Both left the middle layer of DP3M6697 mostly uncorrected near the center, because its only other witness was the softest layer.
- Not built: pulling the color at an edge back between the colors on both sides. The measured causes could be corrected directly, without a risk to thin colored detail.
- Tried and not kept: wider windows, smooth window weights and a guide averaged from two layers. They changed the green result by less than one percentage point.
- The outer frame of the DP1 Merrill keeps the largest fringes, and they differ between edges that brighten outward and inward. A displacement and a round blur do not describe all of the lens's error there.
