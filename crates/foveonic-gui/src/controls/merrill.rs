//! Composes Merrill color, monochrome, reconstruction and correction controls.

use super::common::{self, adjustment_row, automatic_adjustment};
use crate::{help, multi_edit_controls::field, preferences::EditingSection};
use eframe::egui;
use foveonic::{
    noise::TextureControls,
    render::{ColorFieldApproach, HighlightMode, Recipe},
    source::Metadata,
};

pub(super) const HIGHLIGHT_METHODS: [((HighlightMode, ColorFieldApproach), &str); 3] = [
    (
        (HighlightMode::Classic, ColorFieldApproach::Faithful),
        "Classic",
    ),
    (
        (HighlightMode::ColorField, ColorFieldApproach::LocalGradient),
        "Color Field: Local",
    ),
    (
        (HighlightMode::ColorField, ColorFieldApproach::Faithful),
        "Color Field: Global",
    ),
];

pub(super) fn highlight_choice(settings: &Recipe) -> (HighlightMode, ColorFieldApproach) {
    (
        settings.highlight_mode,
        if settings.highlight_mode == HighlightMode::Classic {
            ColorFieldApproach::Faithful
        } else {
            settings.color_field.approach
        },
    )
}

/// The fields and values that select a highlight method.
pub(super) fn highlight_assignments(
    choice: (HighlightMode, ColorFieldApproach),
) -> [(&'static str, serde_json::Value); 2] {
    [
        ("/highlight_mode", serde_json::json!(choice.0)),
        ("/color_field/approach", serde_json::json!(choice.1)),
    ]
}

pub(super) fn texture(ui: &mut egui::Ui, settings: &Recipe) -> bool {
    let texture = &settings.detail.restoration.texture;
    let mut changed = false;
    let column = common::LabelColumn::new(ui);
    for (amount, size, name, short, size_name) in [
        (
            TextureControls::FINE,
            TextureControls::FINE_SIZE,
            "Fine detail",
            "Fine",
            "Fine size",
        ),
        (
            TextureControls::COARSE,
            TextureControls::COARSE_SIZE,
            "Coarse detail",
            "Coarse",
            "Coarse size",
        ),
    ] {
        crate::widgets::parameter_group(ui, |ui| {
            changed |= column.parameter(
                ui,
                amount.id,
                (name, short),
                &mut amount.read(texture),
                TextureControls::AMOUNT_RANGE,
                1.,
            );
            changed |= column.parameter(
                ui,
                size.id,
                (size_name, "Size"),
                &mut size.read(texture),
                TextureControls::SIZE_RANGE,
                1.,
            );
        });
    }
    changed
}

pub(super) fn show(
    ui: &mut egui::Ui,
    settings: &Recipe,
    range_preview: &mut Option<usize>,
    metadata: Option<&Metadata>,
    summary: &foveonic::source::MetadataSummary,
    order: &mut Vec<EditingSection>,
    menus: &mut crate::editor::Menus<'_>,
) -> bool {
    let family = foveonic::render::family(summary.family);
    let mono = settings.is_monochrome();
    let mut changed = common::rendering_controls(ui, settings, metadata, !mono);
    let available = &[
        EditingSection::WhiteBalance,
        EditingSection::Saturation,
        EditingSection::ColorEditor,
        EditingSection::Dehaze,
        EditingSection::HighlightRecovery,
    ];
    changed |=
        super::sections::show(
            ui,
            settings,
            order,
            available,
            menus,
            |ui, section| match section {
                EditingSection::WhiteBalance => common::white_balance(
                    ui,
                    settings,
                    metadata,
                    family.white_balance_active(settings),
                ),
                EditingSection::Mix | EditingSection::Tone => false,
                EditingSection::Saturation => super::saturation::show(ui, settings),
                EditingSection::ColorEditor => {
                    super::color_editor::show(ui, settings, &mut *range_preview)
                }
                EditingSection::Noise | EditingSection::Detail | EditingSection::Sharpening => {
                    false
                }
                EditingSection::Dehaze => super::dehaze::show(ui, settings),
                EditingSection::HighlightRecovery => highlights(ui, settings),
            },
        );
    changed
}

fn highlights(ui: &mut egui::Ui, settings: &Recipe) -> bool {
    common::highlight_header(ui);
    let mut changed = false;
    crate::widgets::parameter_group(ui, |ui| {
        let column = common::LabelColumn::new(ui);
        ui.horizontal(|ui| {
            changed |= help::control(
                column.switch(
                    ui,
                    "Highlights",
                    field::HIGHLIGHT_RESTORATION,
                    Some(settings.highlight_restoration),
                ),
                "Highlight correction",
            )
            .changed();
            ui.add_enabled_ui(settings.highlight_restoration, |ui| {
                let mut choice = highlight_choice(settings);
                let label = HIGHLIGHT_METHODS
                    .iter()
                    .find(|(value, _)| *value == choice)
                    .unwrap()
                    .1;
                let combo = egui::ComboBox::from_id_salt("highlight-method")
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(label);
                let properties: &[&str] = if choice.0 == HighlightMode::Classic
                    && !crate::multi_edit_controls::different(ui.ctx(), "/highlight_mode")
                {
                    &["/highlight_mode"]
                } else {
                    &["/highlight_mode", "/color_field/approach"]
                };
                let response = crate::multi_edit_controls::compound(ui, properties, |ui| {
                    crate::widgets::dropdown(ui, combo, |ui| {
                        for (value, label) in HIGHLIGHT_METHODS {
                            if crate::widgets::menu_value(ui, &mut choice, value, label).clicked() {
                                changed |= choice != highlight_choice(settings);
                                for (pointer, value) in highlight_assignments(choice) {
                                    crate::multi_edit_controls::assign(ui.ctx(), pointer, value);
                                }
                            }
                        }
                    })
                });
                help::control(response.response, "Highlight method");
            });
        });
        ui.add_enabled_ui(settings.highlight_restoration, |ui| {
            if settings.highlight_mode == HighlightMode::Classic {
                let mut threshold = settings.highlight_threshold_ev;
                changed |= crate::multi_edit_controls::field(ui, "/highlight_threshold_ev", |ui| {
                    automatic_adjustment(
                        ui,
                        "Highlight correction",
                        &mut threshold,
                        -2. ..=2.,
                        0.,
                        column.row_controls("Threshold"),
                    )
                });
            } else {
                let mut selectivity = settings.color_field.selectivity;
                changed |=
                    crate::multi_edit_controls::field(ui, "/color_field/selectivity", |ui| {
                        adjustment_row(
                            ui,
                            "Color-field highlights",
                            &mut selectivity,
                            0. ..=1.,
                            0.,
                            column.row_controls("Threshold"),
                        )
                    });
            }
        });
    });
    changed
}

#[cfg(test)]
mod mixed_tests {
    use super::*;
    use crate::DiscardTextures as _;
    #[test]
    fn highlight_method_mixed_label_ignores_inactive_color_field_preference() {
        for color_field in [false, true] {
            let ctx = egui::Context::default();
            crate::widgets::install_style(&ctx);
            let mut a = Recipe::new("Sunlight", "Standard");
            if color_field {
                a.highlight_mode = HighlightMode::ColorField;
            }
            let mut b = a.clone();
            b.color_field.approach = ColorFieldApproach::LocalGradient;
            let active = a.clone();
            crate::multi_edit_controls::begin_with_numeric(
                &ctx,
                vec![a.clone(), b.clone()],
                vec![a, b],
            );
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600., 1400.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            highlights(ui, &active);
                        });
                    },
                )
                .discard_textures();
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(labels.contains(&"Multi"), color_field);
            assert!(crate::multi_edit_controls::finish(&ctx).is_empty());
        }
    }
}
