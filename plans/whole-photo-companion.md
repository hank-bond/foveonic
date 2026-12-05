---
summary: "Let a node declare that it needs the whole photo at a fraction of its input size, and have the engine supply it once per render, starting with Adaptive Tone on Merrill."
---

# Whole-photo companion

Owner approved the design and the first step on 2026-11-27. Based on `release/0.10.0`. On 2026-11-28 the owner moved the engine-served companion to the [coherence cleanup](./coherence-cleanup.md), after its prerequisites. What this plan built and what that work must keep is in [handoff to 0.10.0](#handoff-to-0100).

## Problem

[Adaptive Tone](../docs/specs/adaptive-tone.md) needs a small version of the whole photo, as it looks at its own input, for its scene fit and brightness guide. Tonal Ranges, Dehaze and the Color Editor guide need the same kind of image. Today each consumer copies the settings, edits a few fields and builds the camera recipe at the size it wants in the [shared linear-edit recipe](../crates/foveonic/src/render/recipes/linear_edits.rs). The graph merges identical steps, so consumers that want the same size share one build. A different size is a separate build, and the graph never pools an image it already holds.

## Measurements

Glossy Leaves and Buds on an M1 Pro with Universal tone, fresh whole-photo renders, median of five warm runs. The cost is the difference from the same render with Camera response.

| Whole-photo view | Camera | Natural | Strong |
|---|---:|---:|---:|
| Native, Quality | 451 ms | +115 | +127 |
| Native, Speed | 442 ms | +134 | +165 |
| Quarter, Quality | 108 ms | +37 | +46 |
| Quarter, Speed | 108 ms | +42 | +28 |

Speed costs more than Quality on whole-photo renders because it builds the camera recipe at one or two extra sizes. Native Speed ran 374 dispatches against 193 in Quality. In one synchronized GPU profile per case, Natural built an eighth-size image for the fit (about 29 ms of node time) and a half-size image for the guide (about 106 ms). Strong built a quarter-size image for the fit (about 45 ms). Adding Tonal Ranges added no camera build because it shares the half-size one. Its extra 55 ms was applying Adaptive Tone to that image and building a second guide.

Rendering the whole pipeline in Quality at native, half, quarter and eighth size on five Merrill photographs, and comparing the gain Adaptive Tone applied on a common eighth-size grid, moved overall brightness by at most 0.033 stops from native. Local differences reached 0.19 stops at the 95th percentile at eighth size. They were largest at strong edges, where the coarser guide differs.

Building the half-size image with the Noise, Detail and Sharpening sections off moved the guide by 0.02–0.03 stops on three ordinary photographs and 0.07–0.14 stops on two dark ones, measured in the central 80% of the frame. All five differed more near the frame edges, for a reason not yet found.

## Owner decisions

- A node declares that it needs the whole photo at a target fraction of its input size, with a minimum. It names no step, family or cache.
- The fraction is relative to the node's input, which follows the resolution on screen. The minimum is included so its value can be compared in the app.
- On a whole-photo render the engine pools the main image for the node.
- On a patch render the engine supplies one companion whole-photo image for all consumers. Each consumer pools its own size from it. The companion does not change size partway through the graph.
- The companion always runs the same recipe as the photograph. Reconstruction changes brightness and color, so no step is skipped.
- Quality builds the companion at the patch's resolution. It matches export exactly at native zoom. At reduced working sizes it is the reduced render, as it is today.
- Speed builds the companion at the largest size any consumer requests. It may differ slightly from Quality.

## Design

- **The declaration.** An operation input states a whole-photo demand on the same upstream output as its main input, with a target fraction and a minimum. The graph already distinguishes a regional demand from a whole one in [graph regions](../crates/foveonic/src/graph/regions.rs). It lacks the size.
- **Pooling.** The existing [pooling node](../crates/foveonic/src/nodes/sensor/pool.rs) provides the RGB area mean.
- **The fit as its own result.** The scene fit is a separate operation from the application in the [Adaptive Tone node](../crates/foveonic/src/nodes/finish/adaptive_tone.rs). The fit reads only whole-photo samples, so panning a patch reuses it. An earlier diagnostic measured pans at 114 → 99 ms in Speed and 119 → 65 ms in Quality with identical output, recorded in the [graph-node performance plan](./graph-node-performance.md).
- **Later consumers.** The companion passes through each node as the patch does, so a consumer after Adaptive Tone sees the whole photo with Adaptive Tone applied.

## Open questions

- Target fraction and minimum for the Adaptive Tone fit and guide in Speed. Earlier owner review found that a guide from a half-size image was the smallest without visible problems.
- Whether Quality's fit reads the full-size companion directly, as it reads the working grid today, or a pooled copy. A pooled copy would change Quality exports slightly.
- Whether camera steps upstream of the node's input read finishing settings such as the base response. If they do, the companion's cache identity differs from the main render's and the [shared linear edits cleanup](./coherence-cleanup.md) must come first.
- Whether Quattro and Classic need anything beyond what Merrill needs.
- How this relates to [cross-scale reuse](./cross-scale-reuse.md), which is held. This plan pools a node's own input and does not search the cache for finer buffers.

## Steps

- [x] Owner review of this design.
- [x] Split the Adaptive Tone fit from its application, with identical output.
- [x] Pool the main image for Adaptive Tone's fit and guide and for the Tonal Ranges guide on whole-photo renders, in every family.
- [x] Build one whole-photo image per patch render for Adaptive Tone and pool its fit image from it.
- [x] Use one analysis reader in both policies and stop the guide filter's residual pass reading beyond its reach.
- [ ] Express these as a sized whole-photo demand the engine serves, in place of recipe code. Adaptive Tone, Tonal Ranges and Dehaze each repeat the choice between pooling the main image and building from the camera, and each works out its pooling divisor from two scales. Moved to the [coherence cleanup](./coherence-cleanup.md) on 2026-11-28. A shared recipe helper was considered and dropped, because its main input, the settings each branch resets, disappears once the companion passes through the same nodes as the patch.
- [x] Pool the main image for Dehaze's analysis on whole-photo renders, and build the Tonal Ranges guide through the same whole-photo path. The Color Editor guide is a second render of the same patch, not a whole-photo image, so it stays as it is.
- [x] Profile the Color Editor guide.
- [ ] Independent review, maintained GPU checks, and timing on the Intel and Windows machines.

## Progress

### Scene fit split

`AdaptiveToneFit` produces the selected, shadow-reference and initial global responses as one 60-byte result named `base-response.fit`. `AdaptiveTone` applies it and no longer takes the analysis image or its parameters.

Forty-two fresh renders gave the same float-buffer digest before and after the split. They cover three Merrill photographs, the DP2 Quattro and the SD14 in Quality and Speed, native and quarter size, Natural and Strong, plus one Monochrome case and one with Tonal Ranges, Dehaze and Exposure. Dispatch counts matched in every case but the last. There the half-size Tonal Ranges branch now shares the main render's fit, and the render went from 454 to 439 dispatches and from 726 to 669 ms. The pooling slice below replaces that branch on whole-photo renders.

The fit has an audited GPU allocation contract: its 60-byte result plus its sample buffer and fixed tables. Without it the scheduler would cost the fit as a full image with generic temporaries.

A new GPU check renders one native patch, moves it and confirms that the move applies the response without repeating the fit, in both policies. An Exposure change still refits. The fit's cache identity still includes the profile caps, so a cap change refits as before. The fit kernels do not read the caps, so that identity could be narrowed later.

`photographic_shadow_limit_sweep` failed on `release/0.10.0` before this change. In Speed the guide it requested came from the half-size branch, expanded for inspection, while its direct node call needs a compact guide on the input's grid. The check now takes its node inputs from a Quality render and packs the guide into cells.

### Pooled whole-photo images

One chain now supplies Adaptive Tone on every render. A whole-photo render area-averages its main image to the application guide's grid. A patch render builds that grid from the camera. Both area-average it again to the fit's grid, so one render has one fit. The sizes are unchanged: the guide's image at half size in Speed, and the fit's image at an eighth for Natural and a quarter for Strong on Merrill and Quattro. On whole-photo renders the Tonal Ranges guide pools the main image the same way. Its camera branch remains for patches.

Pooling covers the border beside the photo. A first version stopped at the photo's edge and moved brightness across a broad band around the frame, because the guide's wide filter reads that border in the main image. Owner image comparison prompted the check that found it.

Fresh whole-photo renders on the M1 Pro, median of three warm runs, release build against this build. Quality kept the same float-buffer digest in all 27 cases, including Tonal Ranges on Merrill, Quattro and Classic.

| Speed render at native | Dispatches | Time |
|---|---:|---:|
| Glossy Leaves, Natural | 374 → 226 | 573 → 467 ms |
| Glossy Leaves, Strong | 387 → 239 | 593 → 476 ms |
| Glossy Leaves, Natural with Tonal Ranges | 445 → 281 | 628 → 489 ms |
| Glossy Leaves, Camera with Tonal Ranges | 247 → 172 | 533 → 447 ms |
| DP2 Quattro, Natural | 376 → 251 | 745 → 581 ms |
| DP2 Quattro, Natural with Tonal Ranges | 447 → 306 | 823 → 612 ms |
| SD14, Natural | 275 → 211 | 206 → 171 ms |

Speed at native is now faster than Quality, which measured 589 ms on the leaves.

A Speed patch and a Speed whole render of the same pixels no longer match exactly, because the patch's whole-photo image comes from the camera at half size. The owner compared twenty patch and whole pairs and saw no difference (2026-11-27). Frame corners differ most. A half-size camera render keeps about 96 native pixels of border where the native image keeps 128, so the two guides see different surroundings there. The specifications now require a region to match its Whole continuation in Quality only.

Reduced camera grids pad the sensor with a replicated filter halo. On Hazy Coast that halo rendered about 0.66 stops darker than the sensor edge beside it, and a patch's half-size guide read it where a whole render's pooled guide stops at the sensor. Every whole-photo image Adaptive Tone reads now keeps only the cells on the sensor, so neither guide nor fit reads the halo. This leaves native renders and exports unchanged. Reduced previews change in both policies, by a mean of 0.1–1.1 8-bit codes and at most 13 codes at the frame edges on three Merrill photographs and the SD14. The DP2 Quattro's reduced grids have no halo. Keeping the halo in whole renders while dropping it in patches would have given a Speed patch with Tonal Ranges two fits, because Tonal Ranges' own whole-photo branch is a whole render. On thirty patch and whole pairs across five Merrill photographs, the largest corner mean difference fell from 2.4 to 0.25 8-bit codes in all but one photograph. Rocks and Tree Shadows rose at its top-left corner from 0.6 to 2.0 codes. Its masked sensor margin pools to about −8 stops at native and renders about 1.2 stops brighter in the half-size camera grid, and the halo had partly offset that. Removing that remaining difference would mean keeping the guides off the sensor margin entirely, which also changes Quality's edges.

Camera recipes declare the on-sensor cells of a padded grid on their built recipe, taken from the working grid, and the crop reads them there. A partial last cell holds real sensor pixels and stays. The Tonal Ranges guide still reads the halo on reduced grids; moving it to the same whole-photo chain belongs to the Dehaze and Color Editor step below.

Each Speed working grid now pools its own analysis image, so a Speed fit can shift slightly between zoom levels and is not shared across them. The specification asks for a stable fit only at a fixed working grid. The owner's comparison covered patch against whole at native, not changes across zoom levels.

A pooled grid keeps only cells wholly inside the photo as its valid bounds, while the pooled image's display view rounds outward. The fit and the guide's edge clamp use the inward bounds so they never read a cell mixed with the sensor border.

Quattro with an explicit output size pools from that output grid, not from the native grid, so its pooled images can be smaller than the grids the specification names. This follows from the open [sample density item](./coherence-cleanup.md).

### One analysis reader and the guide filter's reach

Quality's fit read every working pixel through its own summary code. Letting it use Speed's lattice of 256 midpoint samples per axis on the same full-size image moved the rendered result by a mean of 0.00–0.34 8-bit codes on five Merrill photographs, with a largest change of 3 codes and no measurable share of pixels beyond 1 code. The owner approved removing the dense reader (2026-11-27). That deleted its summary code, its sample buffer of up to 236 MiB and the histogram's overflow word, and the fit's working memory now has a fixed size. Speed kept the same float-buffer digest in all 28 cases. Quality renders on the M1 Pro went from 561 to 521 ms on the leaves at native and from 145 to 125 ms at quarter size, and from 757 to 701 ms on the DP2 Quattro at native.

The guide filter's residual pass looped over its full radius but used only half of it. Limiting the loop kept every digest and saved about 10 ms on a native Quality render.

### Dehaze and Tonal Ranges

A Speed whole-photo render with Dehaze built a separate half-size camera image for the haze analysis. It now area-averages the main image before Dehaze, as Adaptive Tone does. Patches still build that image from the camera. Before this change Dehaze added 93 ms and 79 dispatches to a native Speed render of Glossy Leaves and 151 ms on the DP2 Quattro, against 31 and 48 ms in Quality.

Measuring the patch and whole difference this introduced found a Quattro error. Dehaze analysed the region given by the camera's crop parameters, which on Quattro are sensor coordinates offset from and larger than the RGB grid, so its analysis window ran off the image. It now reads the recipe's declared RGB bounds. Merrill and Classic declare the same bounds as before. On the DP2 Quattro the Speed patch and whole renders then differ by a mean of 0.08 8-bit codes, down from 2.8. The native Quality haze color barely moves, from [0.166, 0.218, 0.304] to [0.166, 0.220, 0.315], while the half-size Quality estimate moves from [0.086, 0.121, 0.179] to [0.143, 0.203, 0.265], close to native.

Tonal Ranges builds its guide through the same whole-photo path. A whole render pools its main image. A patch asks the camera for the whole photo just before Tonal Ranges, with every earlier edit, and builds the guide from it. Both crop the reduced-grid halo, so reduced previews with Tonal Ranges change slightly at the frame edges in both policies.

### Color Editor

The Color Editor's guide is a second camera build of the same patch in the camera's Standard look, whose mode matrix is the identity. With Standard selected it shares the main image and costs nothing. Another mode reruns the camera's color steps, about 66 ms at native on Glossy Leaves. The editing node itself was the larger cost: four full-image passes taking about 71 ms of GPU time at native and requesting about 965 MB of new storage on Glossy Leaves and 1.2 GB on the DP2 Quattro.

The map pass now stores the guide's log brightness beside each adjustment, so smoothing no longer rereads the guide, and the apply pass does the vertical smoothing for its own pixel. Output stayed bit-identical in 84 renders across four cameras, both policies, native, reduced and patch renders, and Lightness, chromatic and Monochrome edits. A native Speed render with a Hue or Saturation edit went from 557 to 537 ms on Glossy Leaves and from 688 to 663 ms on the DP2 Quattro, whose peak memory fell from 2749 to 2224 MiB. Lightness-only edits now store 8 bytes per pixel instead of 4 and were 4–18 ms faster. The node's two scratch buffers grow by about 118 MB at native Merrill size, though the render's measured peak did not change; the release memory comparison should confirm it.

A Monochrome patch with the Color Editor failed with a guide framing error. The guide covered the whole photo, and on Merrill a Monochrome patch also reserves more filter context than a color one. The guide now renders the same patch with the main render's filter context and is cropped to the main grid.

## Handoff to 0.10.0

Owner, 2026-11-28: the engine does the resizing. A patch render has one low-resolution companion of the whole photo that renders beside it, and every node that needs the whole photo uses that single image. This restates the owner decisions above. This plan did not reach it.

What exists now, in the [shared linear-edit recipe](../crates/foveonic/src/render/recipes/linear_edits.rs):

- **Whole-photo renders** pool the main image through `WholePhoto` for Adaptive Tone's fit and guide, the Tonal Ranges guide and Dehaze's analysis. They build no extra camera image.
- **Patch renders** still build one whole photo per consumer from the camera, each with its own settings changes and size:
  - Adaptive Tone: at its application size, with Dehaze applied and before the base response. Its fit image is pooled from it.
  - Tonal Ranges: at its guide size, with every edit before Tonal Ranges.
  - Dehaze: at its analysis size, from `linear.base` plus white balance, before Dehaze and the base response.

  A patch can therefore build three whole photos at three sizes.
- Each consumer works out its own pooling divisor from two scales.

Why a single companion waits: a companion that passes through each node beside the patch gives every consumer the whole photo at its own input, so the per-consumer settings changes go away. That needs shared edits to run after the camera family and camera stages to stop reading finishing settings. Both are coherence-cleanup items. [Cross-scale reuse](./cross-scale-reuse.md) tried serving these branches from the main render's camera stage and found nothing to reuse for the same reason.

What the engine version must keep:

- **Sensor cells only.** Crop reduced grids to the cells on the sensor (`WorkingGrid::sensor_cells`) before pooling or building a guide. The replicated halo rendered about 0.66 stops darker than the sensor edge on Hazy Coast. Dehaze's analysis does not crop yet and will change slightly in reduced previews when it does.
- **Pooled edges.** A pooled image keeps only cells wholly inside the photo as valid bounds, and still pools the border beside the photo, because the guide filter reads it (`pooled_frame`).
- **Valid bounds from the recipe.** Consumers read `BuiltRecipe::rgb_bounds`. Quattro's encode crop is in sensor coordinates. Reading it shifted Dehaze patches from Whole by 2.8 codes.
- **Quality is exact.** A Quality patch matches Whole exactly, and at native a consumer at the working scale reads the main input itself, not a copy. Reduced grids first copy out the sensor cells, an extra small copy per render. Tests: the Dehaze, Tonal Ranges and Adaptive Tone region checks in `linear_edits_test.rs` and `finishing_test.rs`.
- **Speed may differ slightly.** Dehaze's pooled and camera-built analyses differ by at most 0.01 (`SPEED_HAZE_DIFFERENCE`). Since the Adaptive Tone Speed change, Hazy Coast Speed patches differ from Whole by a mean of 0.3 and at most 25 8-bit codes at one spot. The owner accepted that.
- **One sample density.** Quattro's RGB grid is not at the working scale's density. That keeps size-based branches in Adaptive Tone until the coherence item settles it.
- **The Color Editor guide is not a companion consumer.** It is the same patch rendered in the Standard look. It reserves the main render's filter context through `Settings::context_rendering`, because a Merrill Monochrome patch reserves more context than a color one, and is cropped to the main grid.

## Not in this plan

- Adjustable whole-photo sizes. The owner kept the current sizes fixed and saw no need for users to change them (2026-11-28).
- Merging the fit's two refinement rounds into one wider round. Each pass's time follows its loop length, not its candidate count, so this could save an estimated 5–8 ms per fit. It changes output slightly in both policies and should be checked on other GPUs first.
- Leaving the profile caps out of the fit's cache identity. The fit does not read them, but caps change only during tuning.
