//! Composes Quattro color and monochrome controls using file-derived defaults.

use super::common;
use crate::preferences::EditingSection;
use eframe::egui;
use foveonic::render::{controls, Recipe};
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
            EditingSection::Tone,
            EditingSection::Saturation,
            EditingSection::ColorEditor,
            EditingSection::Noise,
            EditingSection::Sharpening,
            EditingSection::Corrections,
        ][..];
        changed |=
            super::sections::show(ui, order, available, menus, |ui, section| match section {
                EditingSection::WhiteBalance => common::white_balance(
                    ui,
                    settings,
                    metadata,
                    family.white_balance_active(settings),
                ),
                EditingSection::Tone => common::tone(ui, settings, family),
                EditingSection::Saturation => super::saturation::show(ui, settings),
                EditingSection::ColorEditor => {
                    super::color_editor::show(ui, settings, &mut *range_preview)
                }
                EditingSection::Noise => noise_and_detail(ui, settings, &defaults),
                EditingSection::Sharpening => common::sharpening(ui, settings),
                EditingSection::Corrections => corrections(ui, settings, &defaults),
                _ => false,
            });
        changed
    } else {
        ui.label("Rendering for this camera is not available yet.");
        ui.label("Use Inspect to view the available sensor planes.");
        common::other_photos(ui, settings)
    }
}

fn noise_and_detail(ui: &mut egui::Ui, settings: &Recipe, defaults: &Recipe) -> bool {
    common::section_header(ui, EditingSection::Noise, "Noise and Detail", None);
    let mono = settings.is_monochrome();
    let Some(noise) = settings.reconstruction else {
        return false;
    };
    // The switches turn off cleanup and Smooth/Crisp in either rendering.
    let mut changed = switch(
        ui,
        "/reconstruction/noise_enabled",
        "Noise",
        noise.noise_enabled,
    );
    changed |= common::noise_amounts(ui, settings, common::LabelColumn::new(ui), false);
    changed |= switch(
        ui,
        "/reconstruction/detail_enabled",
        "Detail",
        noise.detail_enabled,
    );
    let (mut smooth_crisp, smooth_crisp_default) = if mono {
        let default = defaults.monochrome_smooth_crisp.unwrap_or(0.5);
        (settings.monochrome_smooth_crisp.unwrap_or(default), default)
    } else {
        (
            noise.color_smooth_crisp,
            defaults
                .reconstruction
                .map_or(noise.color_smooth_crisp, |d| d.color_smooth_crisp),
        )
    };
    ui.add_enabled_ui(noise.detail_enabled, |ui| {
        changed |= crate::multi_edit_controls::field(
            ui,
            if mono {
                controls::MONOCHROME_SMOOTH_CRISP
            } else {
                controls::COLOR_SMOOTH_CRISP
            },
            |ui| {
                common::stepped_adjustment(
                    ui,
                    "Smooth / Crisp",
                    &mut smooth_crisp,
                    0. ..=1.,
                    smooth_crisp_default,
                    1. / 6.,
                )
            },
        );
    });
    changed
}

/// A switch for the noise or detail stage at `pointer`.
fn switch(ui: &mut egui::Ui, pointer: &str, label: &str, enabled: bool) -> bool {
    crate::multi_edit_controls::choice(ui, pointer, enabled, |ui, enabled| {
        crate::widgets::checkbox(ui, enabled, label).changed()
    })
}

fn corrections(ui: &mut egui::Ui, settings: &Recipe, defaults: &Recipe) -> bool {
    let mut changed = common::section_switch(
        ui,
        EditingSection::Corrections,
        "Corrections",
        crate::multi_edit_controls::field::CORRECTIONS_ENABLED,
        settings.corrections_enabled,
    );
    ui.add_enabled_ui(settings.corrections_enabled, |ui| {
        changed |= super::dehaze::show(ui, settings);
        let highlight_default = defaults.highlight_amount.unwrap_or(1.);
        let mut highlight = settings.highlight_amount.unwrap_or(highlight_default);
        changed |= crate::multi_edit_controls::field(ui, "/highlight_amount", |ui| {
            common::stepped_adjustment(
                ui,
                "Highlight recovery",
                &mut highlight,
                0. ..=1.,
                highlight_default,
                0.1,
            )
        });
    });
    changed
}
