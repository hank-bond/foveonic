---
summary: "The editing panel composes sections from the controls offered across the selection."
---

# Editing controls

Read [Editor interactions](../../../../docs/specs/editor-interactions.md) before changing control behavior. Compose all photographic sections from the editing selection in `sections`. Use the same ordered targets for display, readiness, gestures, writes and resets. Resolve a row’s binding for each photo when fields vary by rendering mode or capture orientation. Keep widget behavior in the GUI and photographic processing, capabilities and default resolution in `foveonic`.

Bind fixed alternatives and camera menus with [Choice](../edit_choices.rs) and section membership with `Switch`. Use each camera’s offered values to identify an option’s supporters. Group partial options by their supporting families. Drive tile emphasis from participation, independently of the caption value. Pass the participating group to the binding for both the closed control and the menu. A header offering a control uses the same group as the section body. Check each family’s saved options against the processing declaration. Bind each choice to its own typed field. A two-value choice can use a checkbox with the unchecked value first.

Use the same choice to read the method in the menu and to group its rows. Sharpening and Saturation use `LabelColumn::method_rows` for both.

Bind numeric photographic rows with `Adjustment::bound` and the corresponding typed amount. Use `Amount::input` for a numeric recipe input whose type and ID are already declared. Declare paired color and monochrome fields together in processing. Keep switches such as Exposure Auto on the amount declaration. Derive Auto participants from the bound fields that offer it. The [presentation crate](../../../foveonic-widgets/src/lib.rs) owns Tone order and the shared adjustment track and number box. Use local adjustment rows only for UI values outside the photo recipe. Scope gestures to the field and participating photos so a press cannot follow a selection change. Use the same gesture path for one photo or several. Construct other numeric controls through `widgets::slider` and `widgets::drag_value`. These install the shared display policy of at most three significant digits and two decimal places. Do not instantiate raw egui numeric widgets or override their formatter in production call sites. A source-boundary test enforces this. Preserve stored precision and measure the same shared text when reserving value-field width. Both themes use the policy and suppress built-in full-precision hints.

Ordinary icon controls use `widgets::icon_button`, `widgets::icon_menu_button` and `widgets::icon_rect` for shared sizing, padding and states. Compact header actions retain their dedicated layout.

Editing tool order lives in application preferences. The editing selection determines supported tools, and the shared section arranger supplies stable tool identities and accepts typed editing-tool drops. Reordering must not report an image edit or alter pipeline order. Tool headers share the scaled workspace grip.

Camera metadata supplies white-balance and color-mode choices. Normalize unsupported settings through the processor's control contract when metadata arrives. Adding a family should reuse the panel without adding family switches to shared widgets.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[advanced_color.rs](./advanced_color.rs)** Composes the Advanced range wheel and saved adjustment list with shared controls.
- **[camera.rs](./camera.rs)** Composes camera modes and white balance with the photos that use each control.
- **[color_editor.rs](./color_editor.rs)** Selects color ranges for shared linear Hue, Saturation and Lightness adjustments.
- **[color_wheel.rs](./color_wheel.rs)** Draws and edits hue and saturation bounds with continuous circular handle gestures.
- **[common.rs](./common.rs)** Shares editing rows and photographic controls used by the editing panel.
- **[dehaze.rs](./dehaze.rs)** Presents Dehaze strength, automatic shadow tone, a color swatch and on-image picking.
- **[highlights.rs](./highlights.rs)** Binds recovery switches, methods and thresholds to the photos that use them.
- **[noise.rs](./noise.rs)** Composes Noise and Detail from the controls offered by the editing selection.
- **[saturation.rs](./saturation.rs)** Binds Camera and Universal saturation to the color photos using each method.
- **[sections.rs](./sections.rs)** Arranges supported editing tools without changing their processing or saved image settings.
- **[sharpening.rs](./sharpening.rs)** Binds Camera and Universal sharpening to the enabled photos using each method.
- **[tone.rs](./tone.rs)** Composes shared Tone controls and the rows for each selected method.

<!-- INDEX:END -->
