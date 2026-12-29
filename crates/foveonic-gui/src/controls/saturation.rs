//! Binds Camera and Universal saturation to the color photos using each method.

use super::{
    common::{self, LabelColumn},
    sections::{section, Group},
};
use crate::{
    multi_edit_controls::{field, Adjustment, Targets},
    preferences::EditingSection,
};
use eframe::egui;
use foveonic::render::PhotographicMethod;

/// Reference saturation's amount, which multiplies chroma.
pub(crate) const REFERENCE_SATURATION_RANGE: std::ops::RangeInclusive<f32> = 0. ..=2.;

pub(crate) fn clipping_policy(ui: &mut egui::Ui, selection: &Targets) {
    let switch = field::PREVENT_COLOR_CLIPPING;
    let group = Group::for_switch(selection, &switch);
    if group.all.is_empty() {
        return;
    }
    group.all.show(ui, |ui| {
        let response = common::checkbox(
            ui,
            "Prevent saturation clipping",
            switch.field,
            group.switch_value(),
        );
        if crate::help::control(response, "Prevent color clipping").changed() {
            ui.close_kind(egui::UiKind::Menu);
        }
    });
}

pub(super) fn show(ui: &mut egui::Ui) -> bool {
    let color = Targets::current(ui.ctx()).matching(|s| !s.is_monochrome());
    color.show(ui, |ui| {
        section(
            ui,
            EditingSection::Saturation,
            "Saturation",
            field::SATURATION_ENABLED,
            |ui, group| {
                ui.add_enabled_ui(group.enabled(), |ui| rows(ui, group.visible()))
                    .inner
            },
        )
    })
}

fn rows(ui: &mut egui::Ui, visible: &Targets) -> bool {
    let column = LabelColumn::new(ui);
    column.method_rows(
        ui,
        visible,
        field::SATURATION_METHOD,
        "Saturation method",
        |ui, method, targets| match method {
            PhotographicMethod::Reference => column.bound_number(
                ui,
                ("Reference saturation", "Amount"),
                Adjustment::bound(targets, field::CAMERA_SATURATION),
            ),
            PhotographicMethod::Universal => universal(ui, column, targets),
        },
    )
}

fn universal(ui: &mut egui::Ui, column: LabelColumn, targets: &Targets) -> bool {
    let mut changed = column.bound_number(
        ui,
        ("Perceptual saturation", "Amount"),
        Adjustment::bound(targets, field::UNIVERSAL_SATURATION),
    );
    changed |= column.bound_number(
        ui,
        ("Saturation contrast", "Contrast"),
        Adjustment::bound(targets, field::SATURATION_CONTRAST),
    );
    crate::widgets::parameter_group(ui, |ui| {
        for (label, amount) in ["Shadows", "Midtones", "Highlights"]
            .into_iter()
            .zip(field::SATURATION_BANDS)
        {
            changed |= column.bound_number(
                ui,
                ("Perceptual ranges", label),
                Adjustment::bound(targets, amount),
            );
        }
    });
    changed
}
