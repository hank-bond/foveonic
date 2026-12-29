//! Composes camera modes and white balance with the photos that use each control.

use super::{
    common::{section_header, LabelColumn},
    sections::{participant_rows, Group},
};
use crate::{
    multi_edit_controls::{field, Adjustment, Targets},
    preferences::EditingSection,
    widgets,
};
use eframe::egui;

pub(super) fn color_mode(ui: &mut egui::Ui) -> bool {
    let selection = Targets::current(ui.ctx());
    let targets = field::COLOR_MODE.participants(&selection);
    participant_rows(ui, &targets, |ui| {
        let column = LabelColumn::new(ui);
        ui.horizontal(|ui| {
            let label = column.label(ui, "Color mode");
            field::COLOR_MODE
                .dropdown(ui, &targets, "Color mode", label, ui.available_width())
                .0
        })
        .inner
    })
}

pub(super) fn white_balance(ui: &mut egui::Ui) -> bool {
    let selection = Targets::current(ui.ctx());
    let all = selection.supporting(foveonic::render::controls::WHITE_BALANCE);
    if all.is_empty() {
        ui.disable();
    }
    section_header(ui, EditingSection::WhiteBalance, "White Balance");
    let mode = Group {
        active: field::WHITE_BALANCE.participants(&all),
        all: all.clone(),
    };
    let fine = Group::new(all, |s| !s.is_monochrome());
    let column = LabelColumn::new(ui);
    // A sampled neutral is applied to the whole selection, including monochrome photos.
    let can_pick = fine.enabled() && crate::multi_edit_controls::all_defaults_ready(ui.ctx());
    participant_rows(ui, mode.visible(), |ui| {
        let changed = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = widgets::MEDIUM_CONTROL_GAP;
                let (changed, height) = ui
                    .add_enabled_ui(mode.enabled(), |ui| {
                        let label = column.label(ui, "Mode");
                        let width = ui.available_width()
                            - widgets::control_height(ui)
                            - ui.spacing().item_spacing.x;
                        field::WHITE_BALANCE.dropdown(
                            ui,
                            mode.visible(),
                            "White balance",
                            label,
                            width,
                        )
                    })
                    .inner;
                ui.add_enabled_ui(can_pick, |ui| {
                    crate::editor::white_balance::button(ui, height)
                });
                changed
            })
            .inner;
        if changed {
            crate::editor::white_balance::exit(ui.ctx());
        }
        changed
            | participant_rows(ui, fine.visible(), |ui| {
                ui.add_enabled_ui(fine.enabled(), |ui| {
                    column.bound_number(
                        ui,
                        ("Warmth", "Warmth"),
                        Adjustment::bound(fine.visible(), field::WARMTH),
                    ) | column.bound_number(
                        ui,
                        ("Tint", "Tint"),
                        Adjustment::bound(fine.visible(), field::TINT),
                    )
                })
                .inner
            })
    })
}
