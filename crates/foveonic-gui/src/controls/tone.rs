//! Composes shared Tone controls and the rows for each selected method.
use super::{
    common::LabelColumn,
    sections::{participant_rows, rows, section},
};
use crate::{
    help,
    multi_edit_controls::{self as panel, field, Adjustment},
    preferences::EditingSection,
};
use eframe::egui;
use foveonic::render::{BaseResponse, PhotographicMethod};
use foveonic_widgets::{Context, Control, Methods};

pub(super) fn show(ui: &mut egui::Ui) -> bool {
    section(
        ui,
        EditingSection::Tone,
        "Tone",
        field::TONE_ENABLED,
        |s| s.active_tone_method().is_some(),
        |ui, group, total| {
            let visible = group.visible();
            let camera =
                visible.matching(|s| s.photographic.tone_method == PhotographicMethod::Reference);
            let universal =
                visible.matching(|s| s.photographic.tone_method == PhotographicMethod::Universal);
            let methods = match (camera.is_empty(), universal.is_empty()) {
                (true, _) => Methods::Universal,
                (_, true) => Methods::Camera,
                _ => Methods::Both,
            };
            let mut ctx = Tone {
                visible,
                camera,
                universal,
                total,
                column: LabelColumn::new(ui),
                methods,
            };
            ui.add_enabled_ui(group.enabled(), |ui| {
                foveonic_widgets::tone(ui, &mut ctx, methods)
            })
            .inner
        },
    )
}
struct Tone<'a> {
    visible: &'a panel::Targets,
    camera: panel::Targets,
    universal: panel::Targets,
    total: usize,
    column: LabelColumn,
    methods: Methods,
}
impl Context for Tone<'_> {
    fn control(&mut self, ui: &mut egui::Ui, key: Control) -> bool {
        let column = self.column;
        match key {
            Control::Exposure => column.bound_number(
                ui,
                ("Exposure", "Exposure"),
                Adjustment::bound(self.visible, field::EXPOSURE),
            ),
            Control::ToneMethod => {
                let settings = &self.visible.first().unwrap().settings;
                column.method_choice(
                    ui,
                    "/photographic/tone_method",
                    "Tone method",
                    "Method",
                    settings.photographic.tone_method,
                )
            }
            Control::Contrast => column.bound_number(
                ui,
                ("Contrast", "Contrast"),
                Adjustment::bound(self.visible, field::CONTRAST),
            ),
            Control::CameraTone => participant_rows(ui, &self.camera, self.total, |ui| {
                if self.methods == Methods::Both {
                    ui.weak("Camera adjustments");
                }
                let mut changed = false;
                for (label, field) in [
                    ("Shadows", field::SHADOWS),
                    ("Highlights", field::HIGHLIGHTS),
                ] {
                    changed |= column.bound_number(
                        ui,
                        (label, label),
                        Adjustment::bound(&self.camera, field),
                    );
                }
                changed
            }),
            Control::BaseResponse => rows(ui, &self.universal, self.total, |ui, settings| {
                if self.methods == Methods::Both {
                    ui.weak("Universal adjustments");
                }
                let mut changed = false;
                panel::choice(
                    ui,
                    "/photographic/base_response",
                    settings.photographic.base_response,
                    |ui, selected| {
                        ui.horizontal(|ui| {
                            help::control(column.label(ui, "Adaptive"), "Adaptive");
                            let combo = egui::ComboBox::from_id_salt("base-response")
                                .width(ui.available_width())
                                .truncate()
                                .selected_text(selected.label());
                            let response = crate::widgets::dropdown(ui, combo, |ui| {
                                for (choice, name) in [
                                    (BaseResponse::Camera, "Disabled"),
                                    (BaseResponse::Natural, "Natural"),
                                    (BaseResponse::Strong, "Strong"),
                                ] {
                                    changed |=
                                        crate::widgets::menu_value(ui, selected, choice, name)
                                            .changed();
                                }
                            })
                            .response;
                            help::control(response, "Adaptive");
                        })
                    },
                );

                changed
            }),
            Control::DynamicRange => {
                ui.weak("Dynamic range");
                let mut changed = false;
                for (label, field) in [
                    ("Shadows", field::HDR_SHADOWS),
                    ("Highlights", field::HDR_HIGHLIGHTS),
                    ("Blacks", field::HDR_BLACKS),
                    ("Whites", field::HDR_WHITES),
                ] {
                    changed |= column.bound_number(
                        ui,
                        ("Tonal ranges", label),
                        Adjustment::bound(&self.universal, field),
                    );
                }
                changed
            }
            Control::Brightness => {
                ui.weak("Tone shaping");
                column.bound_number(
                    ui,
                    ("Brightness", "Brightness"),
                    Adjustment::bound(&self.universal, field::BRIGHTNESS),
                )
            }
            Control::Clarity => column.bound_number(
                ui,
                ("Local contrast", "Clarity"),
                Adjustment::bound(&self.universal, field::CLARITY),
            ),
        }
    }
}
