---
summary: "An optional Merrill Defringe step follows Align layers and matches the layers' local position and sharpness, which reduces the color fringes that alignment leaves at edges."
kind: reference
status: draft
implementation: incomplete
---

# Merrill defringe

## Scope

After [Align layers](./merrill-layer-alignment.md) two differences between the Merrill layers remain. Small displacements change from place to place in ways that a smooth center-to-corner curve cannot describe. The lens also does not focus every color equally sharply, so one layer can be softer than another. Both leave green, purple or orange fringes at edges.

Defringe is an optional correction for full-size Merrill originals, in color and monochrome. It is off by default. The default output and the output of Align layers alone must not change. LOW and MED originals must stay as they are.

## Measurement

The remaining differences must be measured from the photo itself, on the original sensor planes, after moving the lower layers by the offsets of Align layers.

- The photo is divided into blocks of 128×128 pixels. Each unclipped block is measured on its own from fine detail only. Broad detail also differs between layers because of the colors of the scene.
- One layer is described as a gain times the top layer, less the displacement times the top layer's slopes, plus half of the extra blur times its curvature. The remaining layer supplies the weights of that fit. The blur is a variance in square pixels. It is negative where the lower layer is the sharper one.
- Interpolation during alignment moves and softens the finest detail a little. The measurement must use the same interpolation, so that its result includes this.
- Each block takes an average of its neighborhood, weighed by uncertainty. Blocks that differ strongly from their surroundings count little. Places without a usable block nearby take the photo's median.
- A layer with too few usable blocks must stay as it is. A photo without measured alignment offsets must pass through unchanged, and the step must then declare that it returns its input.

The map is kept with the photo's other source statistics.

## Correction

The step must run directly after alignment.

1. The middle and bottom layers move by the map's displacement, limited to one cell of the working grid along each axis. The top layer does not move.
2. At each pixel the layer with the least blur is the guide. For each other layer, the guide is blurred by the difference in blur. What this removes is the detail that the layer lost.
3. Around each pixel the layer is described as a gain times the guide, less a share of the lost detail. That share is added back, less one standard deviation of the fit and never more than the gain allows. Only surrounding pixels with the same guide count.
4. The guide's noise is part of the lost detail and must not be copied into the other layers. The added share therefore counts only as far as the lost detail correlates with what the same blur removes from the sum of both softer layers.

The fit in the third step must decide on its own whether detail is missing. The map describes whole blocks, so it is wrong for a subject at another distance than its surroundings. Such a subject must not get false outlines or false sharpening.

Reduced previews must apply the same native displacement and blur. Samples outside the image frame must repeat the frame's edge.

## Controls and persistence

`Settings::merrill_defringe` is a boolean defaulting to false. Missing fields in older recipes must select false. The step must run only while Align layers runs. The Merrill Detail section must show it as the Defringe checkbox below Align layers in color and monochrome, with help text, and inactive while Align layers is off. It belongs to the Detail section, so copying that section must copy it between Merrill photos. The control table must offer it to Merrill photos only. The CLI option `--defringe` also selects Align layers, and `--no-defringe` leaves Align layers as it is. The `defringe.layers` stage must be available for inspection while the step runs.

## Open questions

- Photographic review must decide whether the option stays, whether it should join Align layers as one option and whether it should become the default.
- Fringes in the outer frame of the DP1 Merrill shrink least. The plan has the numbers.

## Validation

Check without a GPU that known displacements and blurs are recovered through noise, that blocks with clipping or without shared detail give no reading, that neighbors fill gaps and outweigh outliers, and that too few blocks leave a layer alone. Check the stage list, its comparisons and the reduced-grid geometry. Check on the GPU that known displacements and blurs are undone whichever layer is sharpest, that a wrong blur in the map leaves sharp layers alone, that noise in a smooth area is not taken for lost detail, that detail returns where the sharpest layer changes, that reduced grids give the same result, that each place reads its own part of the map, and that cells outside the frame keep their values. Check persistence, its section, the CLI options, the dependence on Align layers and the control.

Progress and findings are in the [plan](../../plans/merrill-defringe.md).
