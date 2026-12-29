//! Binds Camera and Universal sharpening to the enabled photos using each method.
use super::common::LabelColumn;
use super::sections::section;
use crate::{
    multi_edit_controls::{field, Adjustment, Targets},
    preferences::EditingSection,
};
use eframe::egui;
use foveonic::render::{PhotographicMethod, UniversalSharpening};

pub(super) fn show(ui: &mut egui::Ui) -> bool {
    section(
        ui,
        EditingSection::Sharpening,
        "Sharpening",
        field::SHARPENING_ENABLED,
        |ui, group| {
            ui.add_enabled_ui(group.enabled(), |ui| {
                let column = LabelColumn::new(ui);
                column.method_rows(
                    ui,
                    group.visible(),
                    field::SHARPENING_METHOD,
                    "Sharpening method",
                    |ui, method, targets| match method {
                        PhotographicMethod::Reference => column.bound_number(
                            ui,
                            ("Sharpen", "Amount"),
                            Adjustment::bound(targets, field::CAMERA_SHARPENING),
                        ),
                        PhotographicMethod::Universal => universal(ui, column, targets),
                    },
                )
            })
            .inner
        },
    )
}

fn universal(ui: &mut egui::Ui, column: LabelColumn, targets: &Targets) -> bool {
    use UniversalSharpening as Sharp;
    let mut changed = column.amount(ui, targets, Sharp::AMOUNT, ("Universal amount", "Amount"));
    changed |= column.amount(ui, targets, Sharp::RADIUS, ("Universal radius", "Radius"));
    super::sections::disclosure(ui, "Advanced", |ui| {
        let column = LabelColumn::new(ui);
        changed |= column.amount(
            ui,
            targets,
            Sharp::THRESHOLD,
            ("Sharpen threshold", "Threshold"),
        );
        changed |= column.amount(
            ui,
            targets,
            Sharp::HALO_SUPPRESSION,
            ("Halo suppression", "Halos"),
        );
    });
    changed
}
