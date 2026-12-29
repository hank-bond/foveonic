//! Composes shared Tone controls and the rows for each selected method.
use super::{
    common::LabelColumn,
    sections::{participant_rows, section, Group},
};
use crate::{
    multi_edit_controls::{self as panel, field, Adjustment},
    preferences::EditingSection,
};
use eframe::egui;
use foveonic::render::PhotographicMethod;
use foveonic_widgets::{Context, Control, Methods};

pub(crate) fn source_menu(ui: &mut egui::Ui, selection: &panel::Targets) {
    let group = Group::for_switch(selection, &field::TONE_ENABLED);
    ui.add_enabled_ui(group.enabled(), |ui| {
        field::EXPOSURE_AUTO_COMPENSATION.menu(ui, group.visible(), "Auto exposure source");
    });
}

pub(super) fn show(ui: &mut egui::Ui) -> bool {
    section(
        ui,
        EditingSection::Tone,
        "Tone",
        field::TONE_ENABLED,
        |ui, group| {
            let visible = group.visible();
            let camera = field::TONE_METHOD.matching(visible, &PhotographicMethod::Reference);
            let universal = field::TONE_METHOD.matching(visible, &PhotographicMethod::Universal);
            let methods = match (camera.is_empty(), universal.is_empty()) {
                (true, _) => Methods::Universal,
                (_, true) => Methods::Camera,
                _ => Methods::Both,
            };
            let mut ctx = Tone {
                visible,
                camera,
                universal,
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
                ui.horizontal(|ui| {
                    let label = column.label(ui, "Method");
                    field::TONE_METHOD.dropdown(ui, self.visible, "Tone method", Some(label))
                })
                .inner
            }
            Control::Contrast => column.bound_number(
                ui,
                ("Contrast", "Contrast"),
                Adjustment::bound(self.visible, field::CONTRAST),
            ),
            Control::CameraTone => participant_rows(ui, &self.camera, |ui| {
                if self.methods == Methods::Both {
                    ui.weak(PhotographicMethod::Reference.label());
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
            Control::BaseResponse => participant_rows(ui, &self.universal, |ui| {
                if self.methods == Methods::Both {
                    ui.weak(PhotographicMethod::Universal.label());
                }
                ui.horizontal(|ui| {
                    let label = column.label(ui, "Adaptive");
                    field::BASE_RESPONSE.dropdown(ui, &self.universal, "Adaptive", Some(label))
                })
                .inner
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
