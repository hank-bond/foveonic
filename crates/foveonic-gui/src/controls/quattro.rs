//! Composes Quattro color and monochrome controls using file-derived defaults.

use super::common;
use crate::preferences::EditingSection;
use eframe::egui;
use foveonic::render::Recipe;
use foveonic::source::Metadata;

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
    if family.editing_available(metadata) {
        // Quattro's defaults come from the capture record, so the controls
        // are complete before the photograph is decoded.
        let defaults = family
            .editing_defaults(summary, settings.rendering)
            .unwrap_or_default();
        let mut changed =
            common::rendering_controls(ui, settings, metadata, family.color_mode_active(settings));
        let available = &[
            EditingSection::WhiteBalance,
            EditingSection::Saturation,
            EditingSection::ColorEditor,
            EditingSection::Dehaze,
            EditingSection::HighlightRecovery,
        ][..];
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
                    EditingSection::Saturation => super::saturation::show(ui, settings),
                    EditingSection::ColorEditor => {
                        super::color_editor::show(ui, settings, &mut *range_preview)
                    }
                    EditingSection::Dehaze => super::dehaze::show(ui, settings),
                    EditingSection::HighlightRecovery => highlights(ui, settings, &defaults),
                    _ => false,
                },
            );
        changed
    } else {
        ui.label("Rendering for this camera is not available yet.");
        ui.label("Use Inspect to view the available sensor planes.");
        super::sections::other_photos(ui, settings, order, menus)
    }
}

fn highlights(ui: &mut egui::Ui, settings: &Recipe, defaults: &Recipe) -> bool {
    common::highlight_header(ui);
    let highlight_default = defaults.highlight_amount.unwrap_or(1.);
    let mut highlight = settings.highlight_amount.unwrap_or(highlight_default);
    crate::multi_edit_controls::field(ui, "/highlight_amount", |ui| {
        common::stepped_adjustment(
            ui,
            "Highlight recovery",
            &mut highlight,
            0. ..=1.,
            highlight_default,
            0.1,
        )
    })
}
