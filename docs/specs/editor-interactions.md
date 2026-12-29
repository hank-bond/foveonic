---
summary: "Editor controls use the same rules for participation, gestures, choices and feedback with one photograph or many."
kind: reference
status: accepted
implementation: incomplete
read_when: "Read before adding or changing an editing widget, gesture or menu."
---

# Editor interactions

A single photo is a selection of one. Applying an operation to several photos must give each participant the same recipe as applying it to that photo alone. [Multi-photo editing](./multi-edit.md#selection-and-tools) defines the editing selection and the scope of tools used directly on a photo.

## Participants and availability

1. **Determine who can participate.** Start with the editing targets that offer the control. Respect the active section, method and rendering mode for each photo. A shared label, section or field prefix does not establish that two controls mean the same thing.
2. **Use the same participants throughout.** Derive displayed values, limits, feedback, automation observations and edits from that group. Focus and selection order cannot supply another photo’s value. A participant already at the requested value still highlights even when it needs no write.
3. **Check what the gesture needs.** A pending value still belongs to the group. A relative drag needs every participant’s effective starting amount. A reset needs the applicable default recipe. A missing automatic sharpening amount can delay a sharpening drag while Exposure remains editable and ready photos can render.
4. **Change only what the operation specifies.** Controls are independent by default. For example, selecting a camera white balance preset clears a picked neutral and preserves Warmth and Tint. Taking a new [eyedropper sample](./white-balance-picker.md) explicitly resets those offsets.

Hovering and dragging preserve the browser selection, viewport selection and technical focus. Hover alone must leave recipes and render requests unchanged. Keep feedback tied to the active gesture even when the pointer crosses another control. Clear feedback when neither hovering nor dragging. See [per-photo feedback](./multi-edit.md#participation-and-feedback) for tile behavior.

## Sections and switches

Keep sections in stable positions. Preserve open disclosures across selection changes. Keep gestures and menu choices scoped to the photos they address. Show an unsupported section disabled. A section switch addresses every photo supporting that section. Adjustments governed by the switch act on the enabled subset. If all participants bypass the section, keep those adjustments visible with their configured values and disable them. An independent control such as [Classic Despeckle](./family-controls.md) keeps its own availability even when grouped under Noise. Bypassing a section or switching methods preserves inactive settings.

A switch shows on, off or mixed. Use a distinct mixed indicator such as a dash when the participants disagree. A photo lacking the section does not count as off. Clicking a mixed switch enables it for every participant. Mixed state belongs only to the display.

## Sliders and number boxes

| Gesture | Effect |
| --- | --- |
| Press the track outside the handle or range | Move the nearest handle to the pointer immediately. Apply the same offset to each participant. |
| Press a handle or inside the range | Grab without changing the amounts. |
| Press Escape while holding a slider or dragging its number | Cancel that press, even before the value changes. Keep the selected photo tool active. Movement before release cannot restart the edit. |
| Drag the track or the displayed number | Apply the total displacement from the press to each photo’s starting amount, including any jump on press. |
| Enter a number | Assign that absolute value to each participant. For a slider position use the nearest valid position on each photo. Continuous Auto controls submit the exact typed amount for validation. |
| Press Up or Down | Nudge a typed number if present. Otherwise step from each photo’s own value. Option or Alt chooses the finer step. |
| Double-click the track or number box | Follow the [reset rules](./editor-workflow.md#resetting-adjustments) for each photo. Only two ordinary clicks on the same surface count. An Auto toggle never counts. |

A track drag starts on press and responds from the first movement without a distance threshold. Snap stepped adjustments to their step and continuous adjustments to round values within a pixel. Clamp each result independently. Retain the starting amounts until release so reversing a drag recovers the original values. Releasing at a limit commits the clipped amounts. The next gesture starts there. See [range behavior](./multi-edit.md#ranges-and-mixers) for several values.

Clicking or tabbing into the number box selects its text. Dragging inside the text or extending a selection with Shift edits no photo. Enter, Tab or moving focus to another control accepts a typed amount. Escape cancels it. Switching windows preserves unfinished text. When a press on another control commits a draft, apply the draft first so the new gesture uses the updated limits. Section and whole-editor actions follow the same order. Saving a preset includes the committed value. Resetting the section replaces it.

Starting another adjustment on the same control discards its draft and text undo history. This includes a stationary press on the track or handle, reset and Auto toggle. An interrupted draft or drag must not resume when the selection returns. A nudge uses the latest typed number even if the text and key arrive together. Repeated arrow presses keep adjusting the focused value, including immediately after clicking the box.

Follow the [workspace step sizes](./gui-workspace.md#requirements) and [automatic row rules](./editor-workflow.md#automatic-rows). Each update changes the live recipes. Follow the [gesture history rules](./session-history.md#two-histories) for committing or cancelling and the [save rules](./editing-sidecars.md#requirements) for committed edits.

## Dropdowns

Processing defines [option identity and validity](./family-controls.md) per photo. The GUI uses that identity to compare and group choices. Matching display names alone cannot establish equivalence. Preserve the camera’s order for a single list.

The closed value and open menu describe the same effective choice. Show the common choice and mark its entry when present. If participants disagree, display “Multi” and mark no entry. Never save a mixed label. Two As Shot selections agree even if the cameras recorded different presets. Two picked neutrals both show Custom with no camera preset marked.

A photo with a fixed method participates in the displayed value and supports just that method. It receives hover feedback and needs no write. Disable the menu when nobody can switch.

Each option acts on the control participants who support that option. Choosing it assigns the value to those photos and preserves the others’ settings. Use that same subset for hover feedback. [Combining camera lists](./multi-edit.md#dropdowns-across-cameras) is a GUI presentation concern. CLI and automation clients can apply explicit per-photo values through the shared operations without constructing a menu.
