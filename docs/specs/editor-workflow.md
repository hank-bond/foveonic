---
summary: "Editor tools share As Shot white-balance bias, scoped presets, architecture defaults and transient Before comparisons."
kind: reference
status: accepted
implementation: incomplete
---

# Editor workflow controls

On-image eyedroppers must be one-shot. A patch or range click must disarm its picker on pointer release while allowing its pending result to finish safely. Direct color editing must disarm when its click or drag ends, including when selection is still pending. Ordinary image navigation must resume without a second toolbar click. Starting another tool or changing the photo or recipe must still reject obsolete results.

A recipe that cannot render must leave its editing controls usable, at every processing quality and after reopening the photo from its saved recipe, so the person can repair it. The render's error is reported and the last good image stays.

## Resetting adjustments

Each photograph’s default recipe is its camera recipe with the user’s saved overrides for that camera family applied. This is the starting point for a photograph without saved edits. Reopening an edited photograph leaves its saved recipe separate from the reset baseline.

Double-clicking an adjustment restores just that setting from the default recipe. Option/Alt-double-click uses the camera recipe alone. Each editing section offers a reset arrow with the same choice on click or Option/Alt-click, plus a preset menu. The reset arrow at the top of Editing applies to the whole photographic recipe. Individual and section resets preserve the current color or monochrome rendering and leave unrelated settings and workspace state alone. Tone, Saturation and Color Range have independent section scopes, including their methods, amounts and enable switches.

The GUI resolves the chosen recipe for [each participating photograph](./multi-edit.md#editing-behavior) and submits ordinary edits. A reset restores the recipe’s choice of Auto or a manual value. The recommendation shown by the slider can change without changing that choice. Respect limits imposed by other settings on the same photograph. A shorter displayed track does not truncate a valid saved amount. A reset works while the recommendation is pending because it needs no numeric starting value.

A slider can address one field within a structured control. For a user-created Advanced Color range, restore the adjustment’s neutral value. Double-clicking Saturation preserves the range selection, name, other adjustments and neighboring ranges. A range at the same list position in a different recipe is unrelated.

## Editing menus and layout

Editing and browser popup menus must use adjacent rows with shared font-based padding. Separate meaningful groups once, without empty groups or consecutive separators. Menus must size to their longest label plus shared padding. Shared row measurement must ignore provisional popup width during sizing passes, then fill the measured width when displayed. Dropdown labels and menu rows must use the same intrinsic text measurement. Open dropdowns must account for their own frame padding so ordinary options stay within the closed control’s width. Exclusive choice groups must remain in the same popup, with a non-selectable heading aligned to ordinary items and only their options indented. Choosing an option, clicking outside or pressing Escape dismisses the menu. Clicking a heading must not select anything or dismiss it.

Button groups must use the same shared padding, including Basic/Advanced choices inside a section header. All editing headers reserve the padded group height and center their titles and compact actions.

Editing subsection titles, including Noise, must use one shared style slightly larger than parameter labels, with softened white text in the dark theme and strong foreground text in the light theme. Reset and preset glyphs should be compact within their existing click targets. Reset uses a left-pointing undo arrow with a rounded return inside a bordered button. Editing-tool drag grips should match the larger workspace grip for visibility.

Editing rows must use a shared pane-relative label column, initially one quarter of the available row width. Sliders and dropdowns fill the remainder. Only a displayed label that cannot fit may take additional space and temporarily shorten its control. Expanding the pane must restore the shared alignment. Expanded disclosures retain their label indentation while controls stay aligned to the parent column when their labels fit. White Balance, Tone, Saturation, Color Range and Noise use this shared layout. Both method selectors display Method. Tone displays its existing local-contrast control as Clarity. Noise labels its neutralization amount Neutralize and its options disclosure Neutral Range. All four neutralization sliders and the Neutral Range disclosure must share one visible parameter group. Integer and decimal value boxes share a standard minimum width so ordinary numeric formats do not change slider lengths. Wider values remain readable. Controls within a visible group must share left alignment. Indentation belongs to expandable disclosure groups. Detail size, highlight thresholds, speckles and banding must not add another indentation level inside their visible groups.

Draggable workspace sections must leave horizontal breathing room around their contents. Parameter group backgrounds must extend outward to provide matching horizontal and vertical breathing room without moving their controls. Disclosure lines must align with the parent label edge while their child controls retain indentation. Editing dropdowns must fill their row to the same right edge as numeric value fields in that container, truncating long selected labels rather than widening the pane.

Reference banding must distinguish Column strength from its separate automatic Correct row offsets switch. Help must explain that these axes follow sensor coordinates and can appear rotated in the photograph. Directional banding's Fine and Coarse parameter pairs must use a slightly lighter background than their enclosing Banding group.

Preset menus must support naming, saving, applying and deleting custom presets. Presets and user defaults live in application storage, separate from photo sidecars. A preset is a name and the [control entries](./family-controls.md#requirements) saved from one photo's section, or from its whole recipe less crop and rotation. Saving under an existing name merges the new entries into that preset, so one preset can hold Merrill and Quattro values. A section's menu lists the presets whose entries all belong to that section for the photo's family, and the top menu lists those holding several sections' entries. A preset holding nothing the photo's family offers is not listed for it. Applying a preset gives each editing target the entries its family holds in that section. Preview quality, viewport, output dimensions, TIFF destination space, processing masks, browser ratings and panel arrangement must not be transferred. User defaults are retained per camera architecture, as one set of entries for each. Setting defaults for the whole editor replaces that family's entries, and setting them for a section replaces only that section's. Saved photo edits take precedence. Setting defaults must not rewrite existing photographs.

White Balance must offer As Shot alongside available camera presets, with neutral-centered Warmth and Tint adjustments anchored to the selected balance. As Shot follows each file rather than copying another photograph's resolved preset. A zero bias must preserve the existing rendering. White balance must remain coherent between display, TIFF and DNG. DNG neutral/profile composition must apply the adjustment once and retain normal downstream WB adjustment. Temperature readouts must not imply an exact recorded Kelvin value when only gains are available.

Warmth and Tint use the same linear cone-response adjustment in every color pipeline, before Color Editor and shared photographic edits. Sensor monochrome retains those offsets as inactive values. Its camera WB selector follows the existing family capability. Pure WB bias does not alter technical DNG samples. Its neutral and profile carry the selected interpretation. Previously baked WB-dependent reconstruction remains baked.

Y toggles every viewport editing target against its own camera-as-shot rendition. Shift+Y compares each target against the user's default recipe for that photograph. Visible non-editing photos stay Current. The comparison must use the same RAW pipeline and image geometry, preserve zoom/pan, and display a Before badge at the upper left of the viewport. Comparison is transient. It must not change authored settings, sidecars, processing submissions, navigator/browser photographic preview recipes or preset contents. Text inputs and open menus retain their keyboard exclusions. Editing returns to the requested edit view.

The camera-as-shot baseline resolves the file's recorded WB, color mode and capture-dependent photographic defaults through the existing camera adapter. As Shot color mode resolves to Standard, the camera's normal look, when the camera does not offer the mode the file recorded or the file names none (owner, 2026-12-11); the support log records the substitution once each time such a photo opens. It is a RAW rendition rather than the embedded JPEG. User defaults overlay that baseline through the same apply as presets, so the saved preset or default template never changes. A white balance or color mode the photo's camera does not offer keeps the photo's current choice, and the person is told which, as the [sidecar requirements](./editing-sidecars.md) describe for every recipe applied from elsewhere.

## Automatic rows

Exposure, Sharpen and the highlight correction threshold are automatic rows. Auto lives inside the row without a separate button, so automatic rows **must** have the same slider width and alignment as other rows. Their slider and value **must** stay editable while Auto is on.

- In Auto, the value box **must** use the shared blue selected styling and read `auto`. The slider handle **must** sit on the photo's automatic value and also be blue. Blue styling reflects only the Auto mode. A manual value that equals the automatic value, including a saved default with that number, **must** keep the ordinary styling and stay manual.
- A small blue vertical mark on the slider track **must** show the automatic value whenever it is known, in Auto and in manual. The slider **must not** snap to it.
- Command-click on macOS, or Ctrl-click elsewhere, anywhere on the slider (handle or track) or on the value box turns Auto on. The modifier-click **must not** also move the value. A plain click or drag on the slider still sets a manual value. Typing `auto` or `a` in any letter case and pressing Enter also turns it on. A recipe can also restore Auto when applied or reset. Dragging onto the mark, typing the same number, resetting to a manual default or pasting a manual value **must not**.
- Dragging the slider or value, or typing a number, makes the row manual. The modifier-click on the slider or value box while in Auto keeps the exact automatic value as the manual value, so the modifier-click toggles.
- Show metadata-derived marks as soon as the metadata and recipe are ready, even if rendering fails. While a recommendation is pending or unavailable, omit its mark and leave a request to turn Auto on unapplied. Exposure without the selected recorded compensation has no mark. An existing Auto exposure then starts a drag at 0 EV.
- Double-clicking follows the [adjustment reset rules](#resetting-adjustments), including when the recipe specifies Auto.
- With several photos, consider only those [offering the control](./multi-edit.md#editing-behavior). Each follows its own automatic value and an edit moves each from its own value. Differing values read `Multi`. The mark appears only when every photo's automatic value is known and equal. The value box reads `auto` when every photo is in Auto. Turning Auto on needs every photo's automatic value.

The modifier follows the existing navigator convention: ⌘ in help on macOS and Ctrl elsewhere.

## Verification

Automated checks cover scoped copying, independent Noise/Detail resets, preset replacement and persistence, family defaults, preview invalidation, reset modifiers and shortcut routing. Original-file GPU checks cover shared WB and chromatic DNG reprojection on Classic, Merrill, Quattro and Quattro H. Native checks exercise camera/default comparisons, unchanged authored recipes, retained viewport coordinates, reuse of the current GPU image and exclusion of Before frames from photographic preview publication.

The [recipe groups](./family-controls.md#requirements) replace the Corrections section. Dehaze and Highlight Recovery remain independently editable. Camera-record repair is automatic. Speckles and shadow neutralisation belong to Noise where available.
