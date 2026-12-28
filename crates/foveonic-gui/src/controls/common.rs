//! Shares editing rows and photographic controls used by family panels.

use crate::{help, preferences::EditingSection};
use eframe::egui;
use foveonic::{
    render::{controls::NumberInput, Recipe, Rendering, Sharpening, UniversalSharpening},
    source::{Metadata, ProcessingFamily},
};
use std::ops::RangeInclusive;

const ROW_HEIGHT: f32 = 20.;

/// Keep the section title and optional bypass on one stable row.
pub(super) fn section_header(
    ui: &mut egui::Ui,
    section: EditingSection,
    title: &str,
    enabled: Option<&mut bool>,
) -> bool {
    section_header_with(ui, section, title, enabled, false, |_, _| {})
}

pub(super) fn section_header_with(
    ui: &mut egui::Ui,
    section: EditingSection,
    title: &str,
    enabled: Option<&mut bool>,
    mixed: bool,
    contents: impl FnOnce(&mut egui::Ui, bool),
) -> bool {
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = crate::widgets::section_spacing(ui);
    let changed = ui
        .horizontal(|ui| {
            ui.set_min_height(crate::widgets::ControlSize::Medium.group_height());
            let text = crate::widgets::section_title(ui, title);
            let (response, enabled) = if let Some(enabled) = enabled {
                let response = crate::widgets::checkbox_state(
                    ui,
                    enabled,
                    text,
                    crate::widgets::ControlSize::Medium,
                    mixed,
                );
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

    fn number<S: Default>(
        self,
        ui: &mut egui::Ui,
        label: (&str, &str),
        settings: &S,
        input: NumberInput<S>,
    ) -> bool {
        let mut value = input.read(settings);
        let reset = input.read(&S::default());
        self.parameter(ui, input.id, label, &mut value, input.domain, reset)
    }

    pub(super) fn parameter<T: egui::emath::Numeric>(
        self,
        ui: &mut egui::Ui,
        pointer: impl Into<crate::multi_edit_controls::Binding>,
        label: (&str, &str),
        value: &mut T,
        range: RangeInclusive<T>,
        default: T,
    ) -> bool {
        crate::multi_edit_controls::field(ui, pointer, |ui| {
            self.adjustment(ui, label, value, range, default)
        })
    }
    pub(super) fn saturation_parameter(
        self,
        ui: &mut egui::Ui,
        pointer: impl Into<crate::multi_edit_controls::Binding>,
        label: (&str, &str),
        amount: &mut f32,
    ) -> bool {
        crate::multi_edit_controls::mapped_field(
            ui,
            pointer,
            crate::multi_edit_controls::Mapping::Saturation,
            |ui| self.saturation_adjustment(ui, label, amount),
        )
    }

    pub(super) fn saturation_adjustment(
        self,
        ui: &mut egui::Ui,
        label: (&str, &str),
        amount: &mut f32,
    ) -> bool {
        use foveonic::render::PerceptualControls;
        let mut control = PerceptualControls::saturation_to_control(*amount);
        let changed = self.adjustment(
            ui,
            label,
            &mut control,
            PerceptualControls::SATURATION_CONTROL_RANGE,
            0.,
        );
        // Drawing and formatting must never round or rewrite an existing recipe.
        if changed {
            *amount = PerceptualControls::saturation_from_control(control);
        }
        changed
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
    /// Rows with Auto receive the mode the row asks for: `Some(true)` turns
    /// Auto on for every editing photo and `Some(false)` makes them manual.
    /// Auto follows each photo's automatic value and stays editable. Moving
    /// the value makes it manual. A modifier-click on the value box, or typing
    /// `auto` there, turns Auto on. A modifier-click in Auto keeps each photo's
    /// automatic value as its manual one.
    pub(super) automatic: Option<&'a mut Option<bool>>,
    pub(super) enabled: Option<&'a mut bool>,
    pub(super) step: Option<f64>,
    /// Grid origin for stepped values. Zero preserves the ordinary slider grid.
    pub(super) step_origin: f64,
    pub(super) label: Option<(&'a str, LabelColumn)>,
}

/// Keep automatic selection on the value row rather than in a separate checkbox.
pub fn automatic_adjustment<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    label: &str,
    manual: &mut Option<T>,
    range: RangeInclusive<T>,
    default: T,
    controls: RowControls<'_>,
) -> bool {
    let before = manual.map(|v| v.to_f64());
    let mut request = None;
    let mut value = manual
        .or_else(|| crate::multi_edit_controls::first_number(ui.ctx()).map(T::from_f64))
        .unwrap_or(default);
    let changed = adjustment_row(
        ui,
        label,
        &mut value,
        range,
        default,
        RowControls {
            automatic: Some(&mut request),
            ..controls
        },
    );
    if let Some(on) = request {
        // The store gives each photo leaving Auto its own automatic value.
        crate::multi_edit_controls::optional_current(ui.ctx(), !on);
    }
    *manual = (!request.unwrap_or(manual.is_none())).then_some(value);
    changed || request.is_some() || before != manual.map(|v| v.to_f64())
}

pub(super) fn adjustment_row<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut T,
    range: RangeInclusive<T>,
    default: T,
    controls: RowControls<'_>,
) -> bool {
    let row = crate::multi_edit_controls::Adjustment::current(
        ui.ctx(),
        *value,
        range,
        controls.automatic.is_some(),
    );
    let before = value.to_f64();
    let (toggled, result) = draw_adjustment(ui, row, label, Some(default.to_f64()), controls);
    if let Some(v) = result.value {
        *value = T::from_f64(v);
    }
    result.changed || toggled || value.to_f64() != before
}

fn draw_adjustment(
    ui: &mut egui::Ui,
    row: crate::multi_edit_controls::Adjustment,
    label: &str,
    default: Option<f64>,
    controls: RowControls<'_>,
) -> (bool, crate::multi_edit_controls::AdjustmentResult) {
    let RowControls {
        automatic,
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
            if let Some(request) = automatic {
                *request = result.automatic;
            }
            (label_response.changed(), result)
        })
        .inner
    })
    .inner
}

impl LabelColumn {
    pub(super) fn bound_number(
        self,
        ui: &mut egui::Ui,
        label: (&str, &str),
        row: crate::multi_edit_controls::Adjustment,
    ) -> bool {
        draw_adjustment(ui, row, label.0, None, self.row_controls(label.1))
            .1
            .changed
    }
}

pub(super) fn rendering_controls(
    ui: &mut egui::Ui,
    settings: &Recipe,
    metadata: Option<&Metadata>,
    color_active: bool,
) -> bool {
    ui.add_enabled_ui(
        crate::multi_edit_controls::all_defaults_ready(ui.ctx()),
        |ui| {
            let changed = rendering(ui, settings);
            changed | color_mode(ui, settings, metadata, color_active)
        },
    )
    .inner
}

fn rendering(ui: &mut egui::Ui, settings: &Recipe) -> bool {
    crate::multi_edit_controls::choice(ui, "/rendering", settings.rendering, |ui, rendering| {
        let mut changed = false;
        ui.horizontal(|ui| {
            help::control(label(ui, "Rendering"), "Rendering");
            let mixed = crate::multi_edit_controls::mixed(ui.ctx());
            for (value, label) in [
                (Rendering::Color, "Color"),
                (Rendering::Monochrome, "Monochrome"),
            ] {
                if help::control(
                    crate::widgets::button(
                        ui,
                        label,
                        !mixed && *rendering == value,
                        egui::vec2(if value == Rendering::Color { 55. } else { 100. }, 22.),
                    ),
                    "Rendering",
                )
                .clicked()
                {
                    crate::multi_edit_controls::choice_clicked(ui.ctx());
                    changed |= *rendering != value || mixed;
                    *rendering = value;
                }
            }
        });
        changed
    })
}

pub(super) fn color_mode(
    ui: &mut egui::Ui,
    settings: &Recipe,
    metadata: Option<&Metadata>,
    active: bool,
) -> bool {
    let column = LabelColumn::new(ui);
    active
        && camera_choice(
            ui,
            column,
            metadata,
            "/color_mode",
            ("Color mode", "Color mode", false),
            settings.color_mode.clone(),
            true,
        )
}

pub(super) fn white_balance(
    ui: &mut egui::Ui,
    settings: &Recipe,
    metadata: Option<&Metadata>,
    enabled: bool,
) -> bool {
    section_header(ui, EditingSection::WhiteBalance, "White Balance", None);
    let column = LabelColumn::new(ui);
    let choice = if settings.white_balance_bias.neutral.is_some() {
        "Custom".to_owned()
    } else {
        settings.white_balance.clone()
    };
    let mut changed = camera_choice(
        ui,
        column,
        metadata,
        "/white_balance",
        ("Mode", "White balance", !settings.is_monochrome()),
        choice,
        enabled,
    );
    if changed {
        crate::multi_edit_controls::set(
            ui.ctx(),
            crate::multi_edit_controls::field::WHITE_BALANCE_BIAS,
            &Default::default(),
        );
        crate::editor::white_balance::exit(ui.ctx());
    }
    let mut bias = settings.white_balance_bias;
    ui.add_enabled_ui(!settings.is_monochrome(), |ui| {
        changed |= crate::multi_edit_controls::field(ui, "/white_balance_bias/warmth", |ui| {
            column.adjustment(ui, ("Warmth", "Warmth"), &mut bias.warmth, -1. ..=1., 0.)
        });
        changed |= crate::multi_edit_controls::field(ui, "/white_balance_bias/tint", |ui| {
            column.adjustment(ui, ("Tint", "Tint"), &mut bias.tint, -1. ..=1., 0.)
        });
    });
    changed
}

fn camera_choice(
    ui: &mut egui::Ui,
    column: LabelColumn,
    metadata: Option<&Metadata>,
    pointer: &'static str,
    labels: (&str, &str, bool),
    value: String,
    enabled: bool,
) -> bool {
    crate::multi_edit_controls::choice(ui, pointer, value, |ui, value| {
        camera_choice_widget(ui, column, metadata, pointer, labels, value, enabled)
    })
}
fn camera_choice_widget(
    ui: &mut egui::Ui,
    column: LabelColumn,
    metadata: Option<&Metadata>,
    pointer: &'static str,
    (label, help_key, picker_enabled): (&str, &str, bool),
    value: &mut String,
    enabled: bool,
) -> bool {
    let choices = metadata
        .map(|metadata| foveonic::render::controls::camera_options(pointer, &metadata.record));
    let mut changed = false;
    ui.horizontal(|ui| {
        let white_balance = pointer == "/white_balance";
        if white_balance {
            ui.spacing_mut().item_spacing.x = crate::widgets::MEDIUM_CONTROL_GAP;
        }
        help::control(
            aligned_label(ui, label, None, Some(column.width_at(ui))),
            help_key,
        );
        let response = ui
            .add_enabled_ui(
                // As Shot alone offers no choice.
                enabled && choices.as_ref().is_some_and(|list| list.len() > 1),
                |ui| {
                    let combo = egui::ComboBox::from_id_salt(pointer)
                        .width(
                            (ui.available_width()
                                - if white_balance {
                                    crate::widgets::control_height(ui) + ui.spacing().item_spacing.x
                                } else {
                                    0.
                                })
                            .max(1.),
                        )
                        .truncate()
                        .selected_text(foveonic::render::option_label(value));
                    crate::widgets::dropdown(ui, combo, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        if let Some(list) = &choices {
                            for option in list.iter().copied() {
                                if !crate::multi_edit_controls::camera_choice_available(
                                    ui.ctx(),
                                    pointer,
                                    option,
                                ) {
                                    continue;
                                }
                                changed |= crate::widgets::menu_value(
                                    ui,
                                    value,
                                    option.to_owned(),
                                    foveonic::render::option_label(option),
                                )
                                .changed();
                            }
                        }
                    })
                    .response
                },
            )
            .inner;
        let height = response.rect.height();
        help::control(response, help_key);
        if white_balance {
            ui.add_enabled_ui(enabled && metadata.is_some() && picker_enabled, |ui| {
                crate::editor::white_balance::button(ui, height)
            });
        }
    });
    changed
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
pub(super) fn section_switch(
    ui: &mut egui::Ui,
    section: EditingSection,
    title: &str,
    field: crate::multi_edit_controls::Field<bool>,
    enabled: bool,
) -> bool {
    section_switch_with(ui, section, title, field, Some(enabled), |_, _| {})
}

pub(super) fn section_switch_with(
    ui: &mut egui::Ui,
    section: EditingSection,
    title: &str,
    field: crate::multi_edit_controls::Field<bool>,
    state: Option<bool>,
    contents: impl FnOnce(&mut egui::Ui, bool),
) -> bool {
    #[cfg(test)]
    crate::multi_edit_controls::record_binding(ui.ctx(), field.id());
    let mixed = state.is_none();
    let mut enabled = state.unwrap_or(false);
    let changed = section_header_with(ui, section, title, Some(&mut enabled), mixed, contents);
    if changed {
        crate::multi_edit_controls::set(ui.ctx(), field, &enabled);
    }
    changed
}

/// A mixed checkbox enables every participant on the first click.
fn field_switch(
    ui: &mut egui::Ui,
    label: &str,
    field: crate::multi_edit_controls::Field<bool>,
    value: Option<bool>,
    width: Option<f32>,
) -> egui::Response {
    #[cfg(test)]
    crate::multi_edit_controls::record_binding(ui.ctx(), field.id());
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
    if response.changed() {
        crate::multi_edit_controls::set(ui.ctx(), field, &value);
    }
    response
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

pub(super) fn sharpening(ui: &mut egui::Ui, settings: &Recipe) -> bool {
    use crate::multi_edit_controls::Targets;
    use foveonic::render::PhotographicMethod;

    let switch = Sharpening::ENABLED;
    let selection = Targets::current(ui.ctx());
    let total = selection.len();
    let all = selection.supporting(switch.id);
    if total > 0 && all.is_empty() {
        ui.disable();
        return section_header(ui, EditingSection::Sharpening, "Sharpening", None);
    }
    let enabled = all.matching(|s| switch.read(&s.detail.sharpening));
    let on = if all.is_empty() {
        switch.read(&settings.detail.sharpening)
    } else {
        !enabled.is_empty()
    };
    let mixed = on && enabled.len() < all.len();
    let mut changed = all.show(ui, |ui| {
        section_switch_with(
            ui,
            EditingSection::Sharpening,
            "Sharpening",
            crate::multi_edit_controls::field::SHARPENING_ENABLED,
            (!mixed).then_some(on),
            |ui, _| {
                if all.len() < total {
                    ui.weak(format!("{}/{total}", all.len()));
                }
            },
        )
    });
    // Keep the configured rows visible while the whole section is bypassed.
    let visible = if on { &enabled } else { &all };
    ui.add_enabled_ui(on, |ui| {
        let column = LabelColumn::new(ui);
        let method = Sharpening::METHOD;
        let method_of = |s: &Recipe| method.read(&s.detail.sharpening);
        let selected = visible.first().map_or(settings, |t| &t.settings);
        if mixed {
            ui.weak(format!("Enabled · {}/{total}", visible.len()));
        }
        changed |= visible.show(ui, |ui| {
            column.method_choice(
                ui,
                method.id,
                "Sharpening method",
                "Method",
                method_of(selected),
            )
        });
        for kind in [PhotographicMethod::Reference, PhotographicMethod::Universal] {
            let group = visible.matching(|s| method_of(s) == kind);
            let photo = group.first().map_or(settings, |t| &t.settings);
            if group.is_empty() && (!visible.is_empty() || method_of(photo) != kind) {
                continue;
            }
            if group.len() < visible.len() {
                ui.weak(format!("{} · {}/{}", kind.label(), group.len(), total));
            }
            changed |= group.show(ui, |ui| match kind {
                PhotographicMethod::Universal => {
                    universal_sharpening(ui, column, &photo.detail.sharpening.universal)
                }
                PhotographicMethod::Reference => {
                    let input = Sharpening::CAMERA_AMOUNT;
                    let mut amount = input.read(&photo.detail.sharpening);
                    let Some(camera) = group.first().and_then(|target| target.camera.as_ref())
                    else {
                        return false;
                    };
                    let [low, high] =
                        foveonic::render::controls::number_range(camera.record().family, input.id)
                            .expect("camera sharpening declares its limits");
                    crate::multi_edit_controls::field(ui, input.id, |ui| {
                        automatic_adjustment(
                            ui,
                            "Sharpen",
                            &mut amount,
                            low..=high,
                            0.,
                            column.row_controls("Amount"),
                        )
                    })
                }
            });
        }
    });
    changed
}

fn universal_sharpening(
    ui: &mut egui::Ui,
    column: LabelColumn,
    sharp: &UniversalSharpening,
) -> bool {
    let mut changed = column.number(
        ui,
        ("Universal amount", "Amount"),
        sharp,
        UniversalSharpening::AMOUNT,
    );
    changed |= column.number(
        ui,
        ("Universal radius", "Radius"),
        sharp,
        UniversalSharpening::RADIUS,
    );
    crate::widgets::disclosure(
        ui,
        egui::CollapsingHeader::new("Advanced").id_salt("universal-sharpening"),
        |ui| {
            let column = LabelColumn::new(ui);
            changed |= column.number(
                ui,
                ("Sharpen threshold", "Threshold"),
                sharp,
                UniversalSharpening::THRESHOLD,
            );
            changed |= column.number(
                ui,
                ("Halo suppression", "Halos"),
                sharp,
                UniversalSharpening::HALO_SUPPRESSION,
            );
        },
    );
    changed
}

pub(super) fn highlight_header(ui: &mut egui::Ui) {
    section_header(
        ui,
        EditingSection::HighlightRecovery,
        "Highlight Recovery",
        None,
    );
}

/// Shared method selection keeps family interpretation out of editing widgets.
impl LabelColumn {
    pub(super) fn method_choice(
        self,
        ui: &mut egui::Ui,
        pointer: &str,
        key: &str,
        label: &str,
        value: foveonic::render::PhotographicMethod,
    ) -> bool {
        crate::multi_edit_controls::choice(ui, pointer, value, |ui, value| {
            let mut changed = false;
            ui.horizontal(|ui| {
                help::control(aligned_label(ui, label, None, Some(self.width_at(ui))), key);
                let combo = egui::ComboBox::from_id_salt(key)
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(value.label());
                let response = crate::widgets::dropdown(ui, combo, |ui| {
                    for method in [
                        foveonic::render::PhotographicMethod::Reference,
                        foveonic::render::PhotographicMethod::Universal,
                    ] {
                        changed |=
                            crate::widgets::menu_value(ui, value, method, method.label()).changed();
                    }
                });
                help::control(response.response, key);
            });
            changed
        })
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
