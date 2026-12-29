//! Shares editing rows and photographic controls used by the editing panel.

use crate::{
    help,
    multi_edit_controls::{Adjustment, Amount, Choice, Targets},
    preferences::EditingSection,
};
use eframe::egui;
use foveonic::{
    render::{controls::Input, PhotographicMethod, Rendering},
    source::ProcessingFamily,
};
use std::ops::RangeInclusive;

const ROW_HEIGHT: f32 = 20.;

/// Keep the section title and optional bypass on one stable row.
pub(super) fn section_header(ui: &mut egui::Ui, section: EditingSection, title: &str) -> bool {
    section_header_with(ui, section, title, None, false, |_, _| {})
}

fn section_header_with(
    ui: &mut egui::Ui,
    section: EditingSection,
    title: &str,
    enabled: Option<(crate::multi_edit_controls::Field<bool>, &mut bool)>,
    mixed: bool,
    contents: impl FnOnce(&mut egui::Ui, bool),
) -> bool {
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = crate::widgets::section_spacing(ui);
    let changed = ui
        .horizontal(|ui| {
            ui.set_min_height(crate::widgets::ControlSize::Medium.group_height());
            let text = crate::widgets::section_title(ui, title);
            let (response, enabled) = if let Some((field, enabled)) = enabled {
                let response = crate::widgets::checkbox_state(
                    ui,
                    enabled,
                    text,
                    crate::widgets::ControlSize::Medium,
                    mixed,
                );
                crate::multi_edit_controls::hover_switch(&response, field);
                (response, *enabled)
            } else {
                (ui.label(text), true)
            };
            let changed = help::control(response, title).changed();
            contents(ui, enabled);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                crate::sections::editing_handle(ui, section);
            });
            changed
        })
        .inner;
    ui.spacing_mut().item_spacing.y = spacing;
    changed
}

/// Reserve the full column while centering the lowercase body on its control.
/// Keep glyphs and their natural spacing intact. Only the label's layout box
/// changes, so native labels/checkboxes retain their interaction and help.
fn aligned_label(
    ui: &mut egui::Ui,
    text: &str,
    enabled: Option<(&mut bool, bool)>,
    width: Option<f32>,
) -> egui::Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = width.unwrap_or_else(|| {
        crate::widgets::form_label_width(ui, &[text], enabled.as_ref().map(|_| text))
    });
    let prefix = if enabled.is_some() {
        crate::widgets::ControlSize::Small.side() + ui.spacing().icon_spacing
    } else {
        0.
    };
    let job = egui::text::LayoutJob::simple_singleline(
        text.into(),
        font.clone(),
        egui::Color32::PLACEHOLDER,
    );
    let mut galley = ui.painter().layout_job(job);
    let width = width.max(galley.size().x + prefix);
    let reference = ui
        .painter()
        .layout_no_wrap("x".into(), font, egui::Color32::PLACEHOLDER);
    let body_offset = reference
        .rows
        .first()
        .and_then(|row| row.glyphs.first())
        .map_or(0., |glyph| {
            glyph.uv_rect.offset.y + glyph.uv_rect.size.y * 0.5
        });
    let baseline = galley
        .rows
        .first()
        .and_then(|row| row.glyphs.first())
        .map_or(galley.size().y * 0.5, |g| g.pos.y);
    let column = std::sync::Arc::make_mut(&mut galley);
    // Native widgets center this box. Putting its midpoint at baseline minus
    // half the x-height aligns the visible letter body, independent of g/p/h.
    column.rect.max.x = column.rect.min.x + (width - prefix).max(column.size().x);
    column.rect.max.y = column.rect.min.y + 2. * (baseline + body_offset);
    if let Some((value, mixed)) = enabled {
        ui.add_sized([width, ROW_HEIGHT], |ui: &mut egui::Ui| {
            crate::widgets::checkbox_state(
                ui,
                value,
                galley,
                crate::widgets::ControlSize::Small,
                mixed,
            )
        })
    } else {
        ui.add_sized([width, ROW_HEIGHT], egui::Label::new(galley))
    }
}

pub(super) fn label(ui: &mut egui::Ui, text: &str) -> egui::Response {
    aligned_label(ui, text, None, None)
}

/// A section's labels share only the space needed by that section.
#[derive(Clone, Copy)]
pub(super) struct LabelColumn {
    width: f32,
    origin: f32,
}
impl LabelColumn {
    pub(super) fn new(ui: &egui::Ui) -> Self {
        Self {
            width: crate::widgets::form_label_width(ui, &[], None),
            origin: ui.next_widget_position().x,
        }
    }

    // Disclosure labels stay indented while their controls retain the parent's grid.
    fn width_at(self, ui: &egui::Ui) -> f32 {
        (self.width + self.origin - ui.next_widget_position().x).max(0.)
    }

    pub(super) fn label(self, ui: &mut egui::Ui, label: &str) -> egui::Response {
        aligned_label(ui, label, None, Some(self.width_at(ui)))
    }

    pub(super) fn row_controls(self, label: &str) -> RowControls<'_> {
        RowControls {
            label: Some((label, self)),
            ..Default::default()
        }
    }

    pub(super) fn adjustment<T: egui::emath::Numeric>(
        self,
        ui: &mut egui::Ui,
        label: (&str, &str),
        value: &mut T,
        range: RangeInclusive<T>,
        default: T,
    ) -> bool {
        adjustment_row(
            ui,
            label.0,
            value,
            range,
            default,
            self.row_controls(label.1),
        )
    }
}

#[cfg(test)]
pub fn adjustment<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut T,
    range: RangeInclusive<T>,
    default: T,
) -> bool {
    adjustment_row(ui, label, value, range, default, RowControls::default())
}

/// Snap the slider and value box to the same discrete parameter positions.
#[cfg(test)]
pub fn stepped_adjustment(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    step: f64,
) -> bool {
    adjustment_row(
        ui,
        label,
        value,
        range,
        default,
        RowControls {
            step: Some(step),
            ..Default::default()
        },
    )
}

#[derive(Default)]
pub(super) struct RowControls<'a> {
    pub(super) enabled: Option<&'a mut bool>,
    pub(super) step: Option<f64>,
    /// Grid origin for stepped values. Zero preserves the ordinary slider grid.
    pub(super) step_origin: f64,
    pub(super) label: Option<(&'a str, LabelColumn)>,
}

pub(super) fn adjustment_row<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut T,
    range: RangeInclusive<T>,
    default: T,
    controls: RowControls<'_>,
) -> bool {
    let row = Adjustment::local(*value, range);
    let before = value.to_f64();
    let (toggled, result) = draw_adjustment(ui, row, label, Some(default.to_f64()), controls);
    if let Some(v) = result.value {
        *value = T::from_f64(v);
    }
    result.changed || toggled || value.to_f64() != before
}

pub(super) fn draw_adjustment(
    ui: &mut egui::Ui,
    row: Adjustment,
    label: &str,
    default: Option<f64>,
    controls: RowControls<'_>,
) -> (bool, crate::multi_edit_controls::AdjustmentResult) {
    let RowControls {
        enabled,
        step,
        step_origin,
        label: label_override,
    } = controls;
    // The two Highlights rows need separate help and widget IDs.
    let display_label = label_override.map_or_else(
        || match label {
            "Highlight correction" | "Color-field highlights" | "Speckle threshold" => "Threshold",
            "Speckle size" => "Size",
            _ => label,
        },
        |(text, _)| text,
    );
    let label_width = label_override.map(|(_, column)| column.width_at(ui));
    ui.push_id((label, row.identity()), |ui| {
        ui.horizontal(|ui| {
            let mut toggle = enabled;
            let label_response = help::control(
                aligned_label(
                    ui,
                    display_label,
                    toggle.as_deref_mut().map(|b| (b, false)),
                    label_width,
                ),
                label,
            );
            let result = ui
                .add_enabled_ui(toggle.is_none_or(|v| *v), |ui| {
                    row.show(
                        ui,
                        label,
                        step,
                        label_response.hovered(),
                        default,
                        step_origin,
                    )
                })
                .inner;
            (label_response.changed(), result)
        })
        .inner
    })
    .inner
}

impl LabelColumn {
    pub(super) fn amount<S, T: egui::emath::Numeric, D>(
        self,
        ui: &mut egui::Ui,
        targets: &Targets,
        input: Input<S, T, D>,
        labels: (&str, &str),
    ) -> bool {
        let participants = targets.supporting(input.id);
        !participants.is_empty()
            && self.bound_number(
                ui,
                labels,
                Adjustment::bound(&participants, Amount::input(input)),
            )
    }

    pub(super) fn bound_number(
        self,
        ui: &mut egui::Ui,
        label: (&str, &str),
        row: Adjustment,
    ) -> bool {
        draw_adjustment(ui, row, label.0, None, self.row_controls(label.1))
            .1
            .changed
    }
}

pub(super) fn rendering_controls(ui: &mut egui::Ui) -> bool {
    let choice = crate::multi_edit_controls::field::RENDERING;
    let targets = choice.participants(&Targets::current(ui.ctx()));
    if targets.is_empty() {
        return false;
    }
    ui.horizontal(|ui| {
        let heading = help::control(label(ui, "Rendering"), "Rendering");
        choice.buttons(ui, &targets, heading, |ui, value, label, checked| {
            let width = match value {
                Rendering::Color => 55.,
                Rendering::Monochrome => 100.,
            };
            help::control(
                crate::widgets::button(ui, label, checked, egui::vec2(width, 22.)),
                "Rendering",
            )
        })
    })
    .inner
}

/// The exposure slider's widest span, which a family's own limits narrow.
pub const EXPOSURE_SPAN: [f32; 2] = [-4., 4.];
/// A slider's span for the control `id` on `family`: `span`, narrowed to
/// the numbers the family takes.
pub fn slider_span(family: ProcessingFamily, id: &str, span: [f32; 2]) -> [f32; 2] {
    let [low, high] = foveonic::render::controls::number_range(family, id).unwrap_or(span);
    [low.max(span[0]), high.min(span[1])]
}

/// Draw a section's bypass switch and push its change.
pub(super) fn section_switch_with(
    ui: &mut egui::Ui,
    section: EditingSection,
    title: &str,
    field: crate::multi_edit_controls::Field<bool>,
    state: Option<bool>,
    contents: impl FnOnce(&mut egui::Ui, bool),
) -> bool {
    field.show(ui, &Targets::current(ui.ctx()), |ui| {
        let mixed = state.is_none();
        let mut enabled = state.unwrap_or(false);
        let changed = section_header_with(
            ui,
            section,
            title,
            Some((field, &mut enabled)),
            mixed,
            contents,
        );
        if changed {
            crate::multi_edit_controls::set(ui.ctx(), field, &enabled);
        }
        changed
    })
}

/// A mixed checkbox enables every participant on the first click.
fn field_switch(
    ui: &mut egui::Ui,
    label: &str,
    field: crate::multi_edit_controls::Field<bool>,
    value: Option<bool>,
    width: Option<f32>,
) -> egui::Response {
    field.show(ui, &Targets::current(ui.ctx()), |ui| {
        let mixed = value.is_none();
        let mut value = value.unwrap_or(false);
        let response = if let Some(width) = width {
            aligned_label(ui, label, Some((&mut value, mixed)), Some(width))
        } else {
            crate::widgets::checkbox_state(
                ui,
                &mut value,
                label,
                crate::widgets::ControlSize::Small,
                mixed,
            )
        };
        crate::multi_edit_controls::hover_switch(&response, field);
        if response.changed() {
            crate::multi_edit_controls::set(ui.ctx(), field, &value);
        }
        response
    })
}

pub(super) fn checkbox(
    ui: &mut egui::Ui,
    label: &str,
    field: crate::multi_edit_controls::Field<bool>,
    value: Option<bool>,
) -> egui::Response {
    field_switch(ui, label, field, value, None)
}

impl LabelColumn {
    pub(super) fn switch(
        self,
        ui: &mut egui::Ui,
        label: &str,
        field: crate::multi_edit_controls::Field<bool>,
        value: Option<bool>,
    ) -> egui::Response {
        field_switch(ui, label, field, value, Some(self.width_at(ui)))
    }
}

impl LabelColumn {
    pub(super) fn method_rows(
        self,
        ui: &mut egui::Ui,
        visible: &Targets,
        choice: Choice<PhotographicMethod>,
        key: &str,
        mut rows: impl FnMut(&mut egui::Ui, PhotographicMethod, &Targets) -> bool,
    ) -> bool {
        let mut changed = ui
            .horizontal(|ui| {
                let label = self.label(ui, "Method");
                choice.dropdown(ui, visible, key, Some(label))
            })
            .inner;
        for &method in choice.options_in_order() {
            let targets = choice.matching(visible, &method);
            if targets.is_empty() {
                continue;
            }
            if targets.len() < visible.len() {
                ui.weak(method.label());
            }
            changed |= rows(ui, method, &targets);
        }
        changed
    }
}

/// Shared application tuning uses the same form grid as photographic controls.
pub fn adaptive_limits(ui: &mut egui::Ui, tuning: &mut foveonic::render::AdaptiveToneTuning) {
    let defaults = foveonic::render::AdaptiveToneTuning::default();
    for (profile, limits, initial) in [
        ("Natural", &mut tuning.natural, defaults.natural),
        ("Strong", &mut tuning.strong, defaults.strong),
    ] {
        ui.push_id(profile, |ui| {
            help::attach(ui.strong(profile), "Strong targets greater visibility. Its caps must allow the Natural correction to preserve that relationship.");
            let column = LabelColumn::new(ui);
            for (name, value, default) in [
                ("Black limit", &mut limits.blacks, initial.blacks),
                ("Shadow limit", &mut limits.shadows, initial.shadows),
                ("Highlight limit", &mut limits.highlights, initial.highlights),
                ("White limit", &mut limits.whites, initial.whites),
            ] {
                column.adjustment(ui, (name, name), value, 0. ..=1., default);
            }
        });
    }
}
