---
summary: "Independent browser and viewport selections support bounded relative multi-photo editing with viewport-only tools."
kind: reference
status: accepted
implementation: incomplete
---

# Multi-photo editing

## Selection and tools

Browser selection determines which photographs appear in the viewport. It has no editing-count limit and remains the scope for processing, review/file operations and pasting settings. Large selections use progressively smaller viewport tiles down to a minimum readable size, followed by an “N more” overflow indicator. Selection alone must not retain a complete editable processing session for every photograph.

Viewport selection determines which photographs receive editor changes. Selecting one photograph edits it individually. Selecting several enables multi-edit directly, without a separate editing mode or activation button. A change in browser group membership initializes viewport selection to the first L photographs in browser order, where L is the configurable multi-edit limit. Sorting the same group keeps the editing targets and range anchor. The targets follow the new browser order. [Filtering browser results](./browser-review.md) preserves the group and editing targets. The default limit is eight. Additional browser-selected photographs remain outside the editing subset. Normal clicks replace viewport selection. Option-click toggles membership and Shift-click selects a range in displayed visual order, respecting the limit and the [layout contract](./viewport-workflows.md#layout-and-interaction). Editing targets must remain explicit. Each viewport tile has one outline. Editing targets have a blue outline, thick by default. Other tiles have a thin white outline. [Control feedback](#participation-and-feedback) can temporarily thin a blue outline. Do not add a separate most-recent-photo highlight or inset selection outline. Technical focus may still supply metadata and tool context without another visible selection state. While multiple photographs are editing targets, disable the shared right-pane Navigator and Scopes and stop preparing new results for those panels. Late replies must not revive them. Each visible photograph has its own [histogram and navigator](#per-photo-viewing).

The photograph toolbar must include a Pointer tool with shortcut V. Pointer is the default tool and the only tool that changes viewport selection. Crop, Rotate and picking tools must preserve viewport selection when used on the photograph. Selecting another tool therefore holds the current selection without a separate lock mode. Pointer clicks select or activate a photograph on release, using the existing modifier semantics. Pointer drags pan only the hovered photograph without changing the editing group or active photograph. A drag must not also select on release. Pointer uses an arrow cursor until dragging, then a closed hand. The separate Hand tool and its H shortcut are removed. Space temporarily pans without changing the selected tool. Finishing or leaving an editing tool returns to Pointer. Browser and editor widgets always use ordinary pointer interaction independently of the selected viewport tool. Rotation and other photograph tools must not intercept browser thumbnail clicks or replace their pointer cursor.

Pick tools act on the editing selection: the white balance and haze shadow tone pickers and the Basic Color Range picker. One photograph is a selection of one and uses the same path. With a pick tool armed, the pick cursor shows over every displayed photograph in the editing selection. Clicking a point on one of them measures the value there, on that photograph, and applies it to every editing target, including targets hidden behind the overflow indicator, through the same edit path as the panel. The panel button, keyboard shortcut and viewport require an open recipe and full camera metadata eligible for editing on every recipient. Sampling does not depend on numeric recommendations. Bind a pick to its source, recipients and their recipes at press. Discard a delayed result if any of them changed. A direct drag updates its expected recipes after its own writes. Only the clicked photograph needs an image of its current settings. A displayed photograph outside the editing selection shows no pick cursor and ignores the click. So does a photograph whose relevant section is off, and the tool stays armed.

- White balance sets the measured bias on every target. Sampling a monochrome photograph is refused.
- A haze pick sets the picked shadow color on every target. Targets on Auto leave Auto.
- A Color Range drag changes each weighted band relatively, as a panel slider does, so each target moves by the same amount and clamps at its own limits. It never replaces another target's color settings. Which channels the drag changes follows the clicked photograph's monochrome state, and its band changes reach every target, including monochrome. The panel uses the ordinary participation rule. Hue and Saturation reach enabled color photos. Lightness also reaches enabled monochrome photos. Hover highlights exactly those participants.
- Advanced Color Range requires a single editing target, including for its picker. A list position has meaning only within one recipe.

Crop and Rotate are worked directly on a photograph, one at a time, so they need no selection made beforehand. With either tool armed, every displayed photograph shows the tool, whether or not it is an editing target, and a drag on a photograph edits that photograph alone. Sidebar controls act on the editing selection, as every sidebar control does: choosing a crop ratio sets it on every editing target. The crop control is an icon that shows no current value, so its list marks no ratio as chosen when the targets' ratios differ. Dropdowns that display their value keep “Multi”. A drag on a photograph is locked to that photograph's own ratio as it is set at that moment, whatever the sidebar shows. No photograph is singled out as most recently selected. Keep selection ownership separate from gesture routing, without a second selection model or explicit multi-edit mode.

## Editing behavior

Follow [Editor interactions](./editor-interactions.md) for every control. The following rules extend that contract across the viewport. A change applied to several photos counts as [one application action](./session-history.md#two-histories).

Multi-photo rendering uses the workspace preview policy independently of how many editing targets are selected. Explicit modes retain their chosen level. [Smart](./smart-preview.md) chooses each photograph’s level from its actual displayed pixel demand. Selecting one photograph inside an overview must not restore the single-photo quality or rerender unchanged pixels. The editing limit bounds the concurrently editable set, independently of the potentially much larger browser selection. Individual photograph edits and preview state must survive switching between photographs, including Import review. Keep a bounded actual-use history of completed results so unchanged target switches and re-adds can reuse them. A completed older or baseline preview must not replace a more recent edited appearance.

Render demand must be independent of editing selection. A retained displayed photograph may need a new quality even when it is not an editing target. Use the same bounded demand for request submission, cancellation, progress and both runtime and UI delivery checks. Changing editing selection alone must not retire useful displayed work. Removing a photograph from display removes its non-editing demand while preserving ordinary bounded history.

The current working set contains every [viewport photo](./view-planning.md#vocabulary), each with its settings loaded. Displaying a browser thumbnail alone must not load its settings or decoded source. Render demand includes editing targets and every viewport photo. Keep the existing admission limit and actual-use retention policy. Visibility does not promote recency. An unresolved or failed member must not block ready siblings or be marked successfully requested. A new request snapshot must retain unchanged in-flight siblings. Refreshing other tiles must preserve the active rendition, inspection and detail workflow.

Before/After applies to every viewport editing target. Camera and Defaults renditions use each photo’s own metadata and authored geometry. Visible non-editing photographs remain Current. Preserve authored settings and each photo’s Current whole/detail images for restoration. Moving technical focus within the editing group preserves Before. Removed targets and late replies must not display the wrong rendition or overwrite Current numeric/default feedback.

### Participation and feedback

Show the union of controls offered by the editing selection, regardless of focus. Present each method in use with its own controls. A photograph participates according to [the operation](./editor-interactions.md#participants-and-availability). For example, toggling Classic reconstruction must preserve the detailed adjustments on Merrill and Quattro. Double-clicking Chroma noise restores each participant’s own default even when another participant already has its default.

Use the tiles to show which photographs participate. Omit participation fractions from headers, rows and menu options. Keep method names when they distinguish groups. Do not assign colours to camera families or processing modes.

For Tone, show Exposure and Contrast once across the enabled photographs. When both methods are in use, label the Camera and Universal groups so the two pairs of Shadows and Highlights are distinguishable. Keep the single-method row order when only one method is in use.

Sharpening and Saturation each have one method menu. When enabled photos use both methods, label the Camera and Universal groups in menu order. Each row edits only its method’s participants. Only color photos take part in the Saturation switch and its rows. An entirely monochrome selection keeps a disabled Saturation heading.

In Highlight Recovery the Highlights switch addresses color Classic and Merrill photos. Monochrome Classic keeps its saved switch untouched. Quattro recovery is always active. The method menu includes every active photo. Classic and Quattro use **Camera**. Merrill can switch between **Camera** and **Color Field**. Show “Multi” when the active methods differ. Disable the menu when no participant can switch. Switching methods preserves each photo’s solver choice. Solver differences alone never make the method mixed. When Local and Global differ, show a dash on **Global solve**. If Camera also participates, the method still reads “Multi”. The first click sets Global on participating Color Field photos.

Share one Threshold row between enabled Merrill Camera and Quattro, including monochrome Quattro. Show Selectivity and Global solve separately for enabled Merrill Color Field. When both rows appear, label each with the method names in use, in menu order. Omit both headings with only one row, even when Local and Global disagree. Each photograph retains its own Auto and reset values.

Hovering over a control highlights each visible participating tile and shows the photograph’s own current value when known. During a slider drag, show each participant’s live value in the filename bar beneath its tile. Follow each value through clipping and reversal. While a control, option or mixer point is active, keep thick blue outlines on its participants. Other editing targets keep blue outlines as thin as the white outlines on unselected photos. Determine membership independently of whether a caption value is ready. Restore normal thickness when the feedback ends.

### Ranges and mixers

A [numeric slider](./editor-interactions.md#sliders-and-number-boxes) shows the minimum and maximum amounts across participants. One photo or equal values show one handle. The range compresses as values reach a limit. Even when all values collapse to one handle, reversing before release expands the range as each value comes back within bounds. Returning to a grab point inside the original range restores every starting value.

The [monochrome mixer](./chromaticity-mixer.md) shows a dot for each distinct mix. Hovering a dot highlights the photographs it represents. Dragging that dot edits those photographs. Dragging from empty space moves all participating mixes by the same offset from their positions at press time. Keep each mix within the triangle and recover the original spacing when the drag reverses away from an edge. Keep the participants fixed through the gesture, even when dots coincide. Double-clicking a dot resets its photographs. Double-clicking empty space resets all participating photographs. Both gestures follow the [adjustment reset rules](./editor-workflow.md#resetting-adjustments). With the mixer focused, plain arrow keys nudge all participants. The result can be mixed even when the photographs started with the same mix.

### Dropdowns across cameras

Show the union of the participants’ [dropdown options](./editor-interactions.md#dropdowns). Only options offered by every participating photo appear at the top level. Show each other option once under a heading naming its supporting families in alphabetical order, such as “Merrill + Quattro”. Two models in the same family may support different options, so a heading cannot determine who receives an edit.

Preserve camera order when the lists agree. Combine differing lists in a stable order independent of focus and selection order. Hover highlights exactly the visible supporters, including those already set to the option. Choosing it can leave the dropdown mixed.

### Persistence and presets

Import keeps edits in memory under its existing write policy. Browse persists each photograph’s requested settings through the existing asynchronous sidecar owner. Paste reaches every photograph in the browser selection. A preset reaches every editing target, and each photo takes the entries its family holds in the preset's section, as with paste. Copy settings, Save preset and Set as default read one photograph's recipe and are available only when one photograph is edited.

## Interactive latency

Application latency is the current performance priority. Unchanged viewport selection and retained re-adds must reuse compatible results without photographic processing or source payload reads. Repeated edits should reuse every still-valid graph dependency. Avoid unnecessary preparation, submission and delivery work before optimizing arithmetic inside individual nodes.

The immediate workflow is culling a selected set of up to eight similar photographs in Thumb and adjusting exposure quickly. Measure source reads, RAW decoding, upload and processing preparation separately. Prioritize getting the selected set ready and reusing its data. A future loupe will request native detail, but its implementation is outside the current latency work. Reduced previews must preserve the existing ability to recover authoritative native input on demand.

Prepare processing data when the display or an export asks for it, never ahead of demand. Use the existing dependency identities and working-set owners. The complete selected pipeline must follow the [small-preview scale contract](./small-previews.md). Measure necessary native work separately from working-grid work and fixed scheduling cost, and avoid repeating native work when retained dependencies remain valid.

The [latency plan](../../plans/archived/multi-edit-latency.md) records the application-wide investigation. Scheduling evidence is in the [render scheduler plan](../../plans/archived/render-scheduler.md).

## Resource direction

Disk caching and in-memory caching are separate user concepts and settings. The memory budget must be user-set with a sensible default designed for a 16 GB machine. The default is Automatic: a 4 GiB combined target on unified memory, and beside a discrete GPU 4 GiB of system memory with the GPU's memory less a margin ([render scheduling](./render-scheduling.md#goals)). Preserve explicitly saved budgets, including 1 GiB for low-memory hardware and a 2 GiB chosen in the current settings format. The 2 GiB that 0.10 saved as its default arrives as Automatic through [saved-file migrations](./saved-file-migrations.md). Switching Automatic off starts from the value it stands for on the device. Settings must show cache capacity as a whole-number MB count, with every digit visible and no scientific notation or significant-digit limit. Use the existing binary byte conversion internally. Retained-memory and over-target readouts use the same MB label. Approximately 4 GB steady application memory and 6 GB peak application memory remain measurement goals rather than guaranteed allocator limits.

Profile every retained memory owner, including working photos for every edited photograph, processing checkpoints and parameter tables, delivered images, browser thumbnails/previews, shared preparation, speculative preloads and temporary rendering resources. Count shared allocations once. Actual-use recency must remain distinct from speculative loading. Prefetch alone must not promote an entry above genuinely used photographs.

The multi-edit count limit is a separate user setting within the memory design. Determine the interaction behavior first. Admission and eviction follow the [Scheduler](./render-scheduling.md#admission-and-width) and must not be inferred solely from the Thumb pixel count.

## CPU execution

Parallel CPU processing must use the host's available logical CPUs through a shared processing pool. CPU capacity and the number of simultaneously retained source buffers are separate limits. Foreground and speculative work retain their priority and cancellation rules. GPU execution and disk I/O keep separate owners. A dependency-bound stream or serial recipe walk need not invent parallel work solely to occupy every core.

## Arrangement

Several displayed photographs are arranged in one of two ways, chosen by a switch beside the viewport's background switch. The switch appears only while several photographs are displayed, and the choice is an application preference.

- **Largest photographs** is the default. Photographs are placed in rows or in columns, and each row or column has its own size. The arrangement must make the smallest photograph as large as it can be, and then prefer the larger total. Photographs must keep the browser's order unless another order shows the smallest photograph at least 10% larger, so a small change of shape does not move them.
- **Equal grid** gives every photograph the same tile in the browser's order. Changing a photograph's shape must not move or resize any tile.

The arrangement must hold still during a pointer gesture on a photograph. For as long as Crop or Rotate is armed it must keep the shapes it was made for, while still following the viewport's size. Those tools change photographs' shapes one after another, and nothing may move under the pointer meanwhile. The view is arranged again when the tool is put down. A change to which photographs are displayed arranges the view at once.

## Per-photo viewing

Show each photograph’s Color or Monochrome mode in the caption beneath it, alongside the filename area used for [live slider values](#editing-behavior).

In multi-edit, show each visible photograph’s histogram beneath that photograph. Keep the histogram paired with its own photo as tiles move or renders arrive. Follow the [scope rules](./gui-workspace.md#requirements) for what to measure.

Overlay a navigator in the bottom-right corner of each photograph. Draw only the outlines of the full frame and the visible region, using that photograph’s own view. This overlay needs no thumbnail or additional render.

Each photograph must retain its own Fit or fixed zoom and pan while its folder is open. Opening a folder keeps the views of its photos, hidden ones included, and drops the rest. Single and multi-photo views must use the same transform and gesture implementation. Selection changes, tile reordering and leaving or rejoining the displayed set must preserve photograph identity. Double-click toggles the hovered photograph between Fit and the application’s zoom snap, preserving the existing pointer-anchor behavior. Pointer drag or temporary Space pans only the hovered photograph without changing editing selection. Temporary Space preserves the selected tool and suppresses viewport selection. Explicit preview modes keep their requested processing scale through these gestures. Smart may resolve a different scale from the photograph’s drawn pixel demand.

With multiple viewport editing targets, Shift viewing gestures on a blue photograph must apply to all editing targets. Shift-drag applies the same on-screen displacement to every editing target, independently of photograph aspect ratio or zoom. Shift-scroll or pinch applies the same zoom multiplier to each photograph’s own view, preserving its own point at the same relative position within the displayed photograph region. Centered input must keep every photograph centered on its own current view. Shift-double-click chooses one common Fit or configured zoom-snap destination from the clicked photograph’s initial mode, including its resulting relative center. It must preserve editing selection even on the first click. Shift-click on white photographs and captions retains range selection. Unmodified gestures remain local. Group viewing must use the existing per-photo transforms and render demand. Undrawn selected photographs retain viewing intent until usable geometry arrives. Previously drawn targets use their last displayed geometry while hidden. Never-drawn targets use whole-image anchor fractions and retain unresolved Fit zoom and on-screen pan offsets until their first usable layout. They must not borrow another photograph’s image coordinates.
