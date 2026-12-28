//! Composes Classic controls using the camera's built-in reconstruction and corrections.

use super::{common, sections};
use crate::multi_edit_controls::field;
use crate::preferences::EditingSection;
use eframe::egui;
use foveonic::{render::Recipe, source::Metadata};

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
    let mut changed =
        common::rendering_controls(ui, settings, metadata, family.color_mode_active(settings));
    changed |= sections::show(
        ui,
        settings,
        order,
        &[
            EditingSection::WhiteBalance,
            EditingSection::Saturation,
            EditingSection::ColorEditor,
            EditingSection::Dehaze,
            EditingSection::HighlightRecovery,
        ],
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
            EditingSection::HighlightRecovery => highlights(ui, settings, family),
            _ => false,
        },
    );
    changed
}

fn highlights(ui: &mut egui::Ui, settings: &Recipe, family: &dyn foveonic::render::Family) -> bool {
    common::highlight_header(ui);
    ui.add_enabled_ui(family.highlights_active(settings), |ui| {
        common::checkbox(
            ui,
            "Highlights",
            field::HIGHLIGHT_RESTORATION,
            Some(settings.highlight_restoration),
        )
        .changed()
    })
    .inner
}
