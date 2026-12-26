---
summary: "Every viewport photo is one view whose looks, images in use and layers come from one pure planner, with one image store, one reconcile rule and no per-mode request paths."
kind: reference
status: accepted
implementation: incomplete
---

# View planning

## Why this design

Six-photo zoom testing on 2026-11-19 showed edits refreshing only the native patch while the image behind it kept older edits, and a patch for a dragged-past position delaying the one at the final position. Two attempts followed.

1. A planner that returned the renders still needed. The coordinator kept its own retirement rules, so a cache of the last plan with reset rules and separate withdrawal logic were needed, and each disagreement between those owners was a bug.
2. A planner that returns every image in use, adopted photo by photo. Zoom, loupe and fit view moved; Before, inspection, comparison, the crop and rotation plane and the active photo's own store and request path did not. Every remaining failure sat on the seam between the planner and those paths: clearing the worker, restoring the photograph after inspection, Before photos losing work, and full-size images pinning memory. None was a planner bug, and native scenarios found each one because no specification recorded the behavior.

The lessons are that each question needs exactly one owner, that every case belongs in the tables below before code, and that a migration must never leave one photo with two owners. The owner set the bar on 2026-11-19: nothing is off limits as long as the result is simpler, more consistent and has less sprawl.

## Before this design

| Concern | Owners before this design |
|---|---|
| What is displayed | Editing render paths, the loupe's photo, the excluded active photo, Before's photo rendition, framing state |
| Requests | View planner (Current zoom, loupe, fit), overview path (`set_overviews`, `multi_edit` dirty flags), Before staging (`refine`, `advance_refinement`), the active photo's `submit_with_quality`, export |
| Coordinator rules for viewport photos | `keep_in_use`, plus `detail_replaced`, `purpose_replaced`, `cancel_refinement_for`, `retain_overviews`, `retire_before`, `activate`, background-completion retirement |
| Stored images | `App::frame` (active photo), `multi_edit` frame, detail and preview per photo, `Before::saved` and `Before::detail`, kept Before images in `ImageCache` |
| Where a result goes | `delivery.rs` destinations (Active, Overview, Preview) and rejection rules |
| What is drawn | `drawn_detail`, `loupe_images`, `current_photo_frame`, `rendition_frame`, `navigator_uses_preview` |

## Vocabulary

Agreed terms. Code and prose use these names only.

- **Browser selection:** the photos highlighted in the browser.
- **Viewport photos:** the photos the viewport draws from the browser selection. Every viewport photo has its settings loaded and is planned.
- **Editing selection:** the viewport photos edits from the shared controls apply to, chosen by clicking tiles and bounded by the editing limit.
- **History photos:** photos that left the viewport selection and keep their finished images.
- **Loading:** a viewport photo whose saved settings have not been read yet. It keeps its images and work until they arrive.
- **View mode:** how a viewport photo is shown: fit, the crop and rotation plane, zoomed, or under the loupe.
- **Visible region:** the part of a photo's image inside its tile on screen, in native pixels.
- **Patch:** a native-resolution render of part of a photo. Its **patch region** is the visible region; the samples it computes around that region follow from its operations' support rules. It equals the same part of the whole image; see [rendering a rectangle](#rendering-a-rectangle).
- **Loupe visible region** and **loupe patch region:** the same two regions for the loupe's lens.

**Action scope.** One rule decides what an action changes, from where it comes:

| Source | Scope | With Shift |
|---|---|---|
| A pointer action on a photo: zoom, pan, double-click fit, crop or rotation drag, the bar under a photo | That photo | The editing selection, applied or sampled from that photo |
| A pick on an editing photo: white balance, haze color, color range | The editing selection, sampled from that photo | — |
| Shared controls: panel sliders and buttons, keyboard shortcuts | The editing selection | — |
| View switches: tool choice, inspection output, comparison, Before | All viewport photos | — |

With the Pointer tool, clicking is itself the selection action: a click selects the photo and Shift-click extends the selection to a range. One function returns an action's scope, and every tool applies its edit to that scope through one path that writes each photo's settings.

There is no active photo. Other tools used by pointing act on the photo pointed at, whether or not it is in the editing selection. Pick tools do nothing on a photo outside the editing selection; see [multi-photo editing](./multi-edit.md#selection-and-tools). Inspection outputs and comparison apply to every viewport photo. The shared right-pane Scopes and Navigator panels work only when the editing selection is one photo. With several, they keep their size and say they need one photo, so the editing controls below them do not move. This restriction leaves the [per-photo histogram and navigator](./multi-edit.md#per-photo-viewing) available in the viewport.

The selected photo still decides a few things in 0.9.0: the crop and rotation plane edits it, the Editing menu lists presets for its camera family, and the navigator shows it. Copy settings, Save preset and Set as default read one photo's recipe, so they are available only when the editing selection is one photo. Removing the remaining uses of the selected photo, and crop presets per photo, are in the [coherence cleanup](../../plans/coherence-cleanup.md).

## Model

Each frame answers three questions, each in one place.

| Question | Owner | Output |
|---|---|---|
| What is on screen, and how? | The viewport | One view per viewport photo |
| Which images do those views use? | The planner | The set of images in use |
| What is drawn? | The planner's layer rule | Layers per view |

### Views

A view is one viewport photo and how it is shown:

- **Look:** the settings to render. Current uses the authored edits. Before is a render shortcut: the same view with Camera or Defaults settings in place of the authored ones, keeping the authored crop and rotation. A look is only a settings value, so Before uses no separate path.
- **Output:** the final photograph, a pipeline inspection output, or a comparison. Inspection and comparison change what the render produces, not how the view is planned.
- **Shown:** fit; zoomed to a settled region; under the loupe at a settled region; or the crop and rotation plane.

Every viewport photo is a view, including the photo under the loupe.

### Rendered images

The app keeps one collection of rendered images, keyed by photo, look and output; each entry holds a whole image and a patch. A view looks up its own key. An image a view uses is shown; any other image is kept for reuse or dropped by the memory policy, so toggling Before or changing output moves nothing. `App::frame`, `multi_edit`'s per-photo frames, `Before::saved`, `Before::detail` and the Before cache-and-restore code are replaced by this collection. Delivery accepts a result when it is an image in use and newer than the entry's image of that kind; nothing else routes results.

Memory accounting is unchanged by this step: shown images are reported through the app's inventory and kept images through the scheduler's cache, as today. Unifying them is a separate step, and it must account CPU and GPU memory as separate pools, because on a discrete GPU display textures and render buffers use VRAM, a separate and usually smaller budget than system memory.

### Images in use

| Shown | Images in use |
|---|---|
| Fit | Whole image at the tile's scale |
| Zoomed | Patch covering the settled region; whole image at the tile's scale behind it; full size when background completion is enabled |
| Zoomed or loupe, a current full-size image exists | That full-size image alone |
| Loupe | Patch covering the settled lens region; the tile's own whole image if the tile shows one |
| Loupe, photo without any image | A whole-photo patch at the tile's scale to place the lens |
| Crop and rotation plane | Whole image of the uncropped editing extent |
| Zoomed or loupe without regional support | Full size |

The tile's scale is the coarsest scale whose enlargement stays within the quality policy's limit. It follows from the photo's shown size in its [capture record](./capture-record.md), its authored crop and rotation (the whole rotated frame while framing), its tile at the last paint, its zoom and the display's pixel density. A photo is planned once its settings and capture properties are read, so its first image already has the right scale. A fitted photo's scale does not depend on which image or preview its tile shows; only an explicit zoom reads the drawn image. A photo whose summary cannot be read renders at full size. A photo the layout has no room for keeps the tile it last had, and one never given a tile renders at the camera's smallest grid (owner).

Rows apply to every look and output: an inspection output or comparison zoomed in uses a patch, because that is what is viewed. Until regional rendering of inspection outputs and comparisons is verified, they count as without regional support and use full size. It uses the processing quality the view policy selects for it.

Until an image with the current look arrives, the stored image of that kind stays as a placeholder; a look or output with no image yet shows the photo's Current image and places its patch from it. A viewport photo keeps only the images for what it shows, what it shows with Before off, and its Current image, so outputs it no longer shows do not hold memory and turning Before off is immediate. Across views, patches come first with the selected photo's first, then whole images, then full size. That is an order, not a gate: rendering starts the first image that can run, so an image whose original is still being read holds back no other photo. A patch that does not fit beside running work keeps its place: whole images wait until memory changes and it tries again.

### Reconciling

The coordinator receives the images in use with the photos they belong to and makes work match them in one rule: render what is missing; a planned photo keeps work matching an image in use; a loading photo keeps its work; a history photo keeps only finished images; all other work stops. Export is separate. The coordinator has no other rules for photos.

When a queued or running native patch covers the entire next requested patch, including its margin, keep that request while the source and view settings match. A change to the fitted overview scale alone does not change native detail. Partial overlap requires a new request. Once a patch arrives, its actual bounds need only cover the visible region.

A render that fails is recorded with its request. The request counts as done until it changes, so one failing photo neither retries forever nor holds back other photos' whole images.

### Clearing and freshness

An image is current when it was rendered for the view's request: its look, output, processing quality, calibration, geometry and authored edits. When displayed work is invalidated, by a calibration, quality, defaults or workspace change or by an edit, each displayed photo must keep showing its previous image until the new one arrives, so no tile goes blank. Requests then stop matching the stored images, so the planner renders them again while the stored images stay drawn as placeholders. Images are emptied, with the worker cleared, only when nothing remains displayed, as when an opened folder has no photos. Republishing is never needed, because the planner publishes the complete set.

### Settling and up to date

The viewport sends the first region to the planner immediately. Changed regions settle after 32 ms without a change in a zoomed view and 120 ms under the loupe. The viewport is up to date when no image in use is missing and no view is settling.

### Drawing

1. **Behind:** the whole image, a placeholder until a current one replaces it.
2. **Top:** the patch when it is current, unless the whole image is a current full-size one, which covers every region. While the look changes faster than patches arrive, the latest patch stays on top unless the whole image already has a newer look.
3. The right-pane navigator and the browser thumbnail downscale the whole image. The browser follows the images held, not their arrival, so a thumbnail returns when the browser reloads its folder.

### Presentation

What a view draws is its presentation: the whole image and patch the layer rule selects. Everything that follows the displayed image follows the presentation's identity, the delivered task and content revision of each layer, and recomputes when it changes:

| Consumer | Follows |
|---|---|
| Right-pane scopes and colour picks | The active view's presentation |
| Per-photo histogram | The photograph’s own presentation |
| Per-photo navigator | The photograph’s frame and visible region |
| Right-pane navigator, information bar | The active view's whole image |
| Browser thumbnail | The photo's whole image for its Current look |
| GPU drawing state | Each view's presentation |

There are no presentation revisions: reusing an existing image changes the presentation's identity, so consumers notice it without rewriting revisions.

| Event | Behavior |
|---|---|
| Selecting a photo | Its view is planned like any other; existing images for its look are reused. Work for photos that left the view stops by reconciling, so selection never clears the worker. |
| Selection progress | Shown from selection until the selected view is up to date. |
| Selection priority | Viewport demand is held from selection until the selected view's images in use have been published. |
| Before toggle | A look change for the editing selection's views; no images move and the coordinator needs no activation or retirement calls. |
| Accepted result | Updates metadata, the dehaze estimate when requested, and reports errors, as today. |
| Export | Unchanged; exports are not views. |

## Rendering a rectangle

Every render is a rectangle at a scale. A whole render is the rectangle covering the frame; a patch is a smaller one. Both use the same operations and support rules and must produce the same samples where they overlap: a patch equals the same part of the whole view. Analyses that need the whole photograph, such as adaptive tone, tonal ranges and dehaze, are built as separate whole-photo branches of a patch's graph.

- **Support rules.** Each operation declares how to derive the support region on each input from the requested render region. The rule can be pointwise, a halo with an alignment, whole rows, a fixed rectangle, a photographic resample or global. Outputs share these rules unless an output specifies its own rule. A halo includes any samples an image edge within that distance changes. Each radius and alignment is derived from the operation's parameters or named beside its shader in the operation's module; where the shader decides an edge, both read one value.
- **Demand.** Each support region must fit the input grid. The graph requests that region from the upstream output. Global operations, and grid changes whose mapping is not declared yet, demand their whole input.
- **Storage.** Each input declares whether it accepts a rectangle. After combining demand, the graph may ask an operation to prepare a smaller rectangle for a particular output if every consumer accepts it and the operation has no other requested outputs. The operation supplies the bounds it will actually produce and whether to keep its inputs for a moved view. The graph chooses storage and reuse. It prefers a cached region, then a cached whole result, then computing the region.
- **Patch reach.** A patch is first built over the whole frame. Its support rules then determine which rectangle of the frame it needs, aligned to every grid phase after the patch's cut, and it is built again on that rectangle. Every branch of one patch shares the rectangle. No recipe keeps its own margins.
- **Sampling.** A patch is stored on its planned rectangle and keeps the whole view's sampling and its place in it, so it reads each sample where the whole view reads it, also when the photograph is stored at another size than it is shown, as at the Merrill Medium RAW size, and under authored quarter turns and fine rotation. This is how every patch shows its requested rectangle, a Merrill patch from its image frame and a Quattro patch from its image already cropped and turned to the camera's orientation. Under fine rotation it reads through the whole view's affine map. Whether a view reads through its crop or an affine map is decided in one place, which the view kernel, scopes and pickers follow. A patch also stores the neighbourhoods its white balance and Color Range picks average, and its picks are bounded by the whole view's crop, so they read the samples the whole view's picks read. For both families, the patch gates compare a patch's view bytes with the whole view's for every edit, and also its scopes and picked values under quarter turns and fine rotation. An edit that leaves the whole view unchanged fails the gate, since it would test nothing.
- **Type.** A render of a rectangle smaller than the frame is a patch, its own type for every camera family. It can be shown, measured by scopes and picked from, like the whole render it is part of. Exports take a whole render, so a patch cannot reach one.

Open gaps: patches are native only, because reduced grids pool through operations whose mapping is not declared yet; Quattro plans the reach of its shared edits from support rules, but the sensor stages before its crop still take Quattro's own camera margins, because its doubled reconstruction and crop do not declare their mappings yet; Classic renders no rectangles. Building a patch twice, once over the whole frame to plan its rectangle and again on it, is a known second path: the operations after a patch's cut take their geometry from the rectangle when they are built. It goes once those operations declare and move onto output windows, as the Quattro, Classic and reduced-scale work gives them windows.

## Memory and interactivity

Memory claims follow images in use at the scale the view needs. A finer image than needed is shown but does not keep its native work. Full size is optional and speculative because rendering it can take longer than interactivity allows at the current scale.

Research to do before choosing a policy: whether a reduced whole image or a downscaled checkpoint can be derived from native sensor data already resident for a patch, so a zoomed photo needs one decode and its checkpoints can each check what they need. Measure that against keeping separate reduced sensor data within the memory target, then choose by interactivity.

## What goes away

- The overview path, `multi_edit` dirty flags and `needs_render`/`request`.
- Before's staged requests: `Refinement`, `refine`, `advance_refinement`, `start_region`, `whole_admitted`, `cancel_refinement`, `retire_before`, `activate`, `submit_before_photos`.
- The active photo's separate request path and the `excluded` photo.
- The coordinator's `detail_replaced`, `purpose_replaced` and background-completion retirement for viewport photos.
- `delivery.rs` destinations and most rejection rules.
- `App::frame`, `Before::saved`, `Before::detail`, the per-photo frames in `multi_edit`, and the separate image pickers.
- `restore_photograph` and `mark_stale`, which only bridge the old stores.
- Presentation revisions and their rewriting on reuse, progress `begin`/`delivered` bookkeeping, the worker clear on selection, and the coordinator's `activate` and `retire_before`.

## Migration

One step moves all displayed-photo rendering to this model, so no photo has two owners at any point. The old paths are deleted in the same step. Export, scopes, colour picks and browser thumbnail loading keep their own owners.

## Testing

- Every table row is a planner unit test.
- An app-level test runs the planning loop for each view kind without a GPU, covering the cases scenarios found: clearing, returning from inspection, Before toggles, the loupe on a photo that is not edited, and leaving the view.
- Native scenarios remain acceptance checks; a failing wait names the condition it waited for and the last `view.plan` event.
