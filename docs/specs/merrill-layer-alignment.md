---
summary: "An optional Merrill Align layers step moves the middle and bottom sensor layers onto the top layer by offsets measured in each photo from the center to the corners."
kind: reference
status: draft
implementation: incomplete
---

# Merrill layer alignment

## Scope

The three Merrill layers record every pixel at the same place on the sensor. The lens does not place every color at the same size, so detail in the middle and bottom layers sits a fraction of a pixel away from the same detail in the top layer. The distance changes from the center to the corners. It leaves thin color fringes and softens fine brightness detail, because brightness and color are both mixtures of the three layers.

Align layers is an optional correction for full-size Merrill originals, in color and monochrome. It is off by default. The default output must not change. LOW and MED originals merge samples unevenly and must stay as they are.

## Measurement

Offsets must be measured from the photo itself, on the original sensor planes, before any correction. They must not come from a table by camera, f-number or distance. The plan records why.

- Each unclipped block of 128×128 pixels is measured on its own. One layer is described as a gain times the top layer less the offset times the top layer's slopes. The remaining layer supplies the weights of that fit, so noise in the top layer does not shrink the offset.
- A block counts for a layer when that layer shows the same detail as the top layer and the offset is plausible. Each block carries its own uncertainty, and blurred or noisy blocks weigh little.
- Each layer gets one curve over the photo: an outward displacement with a linear and a cubic term, plus one constant displacement. Blocks far from the curve are dropped and the fit repeats.
- Beyond the radius that sharp detail covers, the outward displacement must fade to zero over a quarter of the half-diagonal. The constant displacement stays.
- A photo with too few matching blocks must stay as it is.

Results are kept with the photo's other source statistics. A session that no longer holds the original must reload it, as for the other statistics.

## Correction

The step must run after camera defect repair, speckle repair and Camera row correction. It must run before color reconstruction and before the monochrome mixture. Interpolation would spread an unrepaired defect to its neighbors.

- The top layer must not change.
- The middle and bottom layers are resampled with four-point cubic interpolation. Samples outside the image frame must repeat the frame's edge.
- Reduced previews must apply the same displacement in native pixels.
- A displacement is limited to two cells of the working grid along each axis.
- A photo without measured offsets must pass through unchanged, and the step must then declare that it returns its input.

Multiscale noise reduction runs earlier and sees the layers as recorded. The Camera noise methods and the monochrome noise filter run later and see the aligned layers. Directional banding correction runs before the step in monochrome and after it in color.

## Controls and persistence

`Settings::merrill_align_layers` is a boolean defaulting to false. Missing fields in older recipes must select false. The Merrill Detail section must show it as the Align layers checkbox in color and monochrome, with help text. It must be inactive while Detail is off. It belongs to the Detail section, so copying that section must copy it between Merrill photos. The control table must offer it to Merrill photos only. The CLI options are `--align-layers` and `--no-align-layers`.

`foveonic layer-offsets INPUT.x3f...` must print the measured displacements without using the GPU. The `aligned.layers` stage must be available for inspection while the step runs.

## Open questions

- Photographic review must decide whether the option stays and whether it should become the default.
- Nearly blown highlights can show bright yellow specks after the step. The step may need to leave samples next to clipped ones in place.
- At very close focus, parts of the scene at different distances have different offsets. One curve cannot describe them all.

## Validation

Check without a GPU that known center-to-corner curves are recovered through noise, that flat photos stay unmeasured, that clipped blocks are left out, that blurred surroundings neither bend nor extend the curve, and that the curve fades past its measured radius. Check the stage list, its comparisons and the reduced-grid geometry. Check on the GPU that displaced synthetic layers return to the top layer's positions at full size and on a reduced grid, that patches equal the whole view, and that the step runs between row correction and the mixing of the layers. Check persistence, its section, the CLI options, the Detail switches and the control.

Progress and findings are in the [plan](../../plans/merrill-layer-alignment.md).
