//! Composes Quattro color and monochrome controls using file-derived defaults.

use super::common;
use crate::preferences::EditingSection;
use eframe::egui;
use foveonic::render::Settings;
use foveonic::source::Metadata;

pub(super) fn show(
    ui: &mut egui::Ui,
    settings: &Settings,
    range_preview: &mut Option<usize>,
    metadata: Option<&Metadata>,
    summary: &foveonic::source::MetadataSummary,
    order: &mut Vec<EditingSection>,
    menus: &mut crate::editor::Menus<'_>,
) -> bool {
    let exposure = Some(super::capture_exposure(summary));
    let family = foveonic::render::family(summary.family);
    if family.editing_available(metadata) {
        let mut changed = common::rendering(ui, settings);
        let mono = settings.is_monochrome();
        // Quattro's defaults come from the capture record, so the controls
        // are complete before the photograph is decoded.
        let defaults = family
            .editing_defaults(summary, settings.rendering)
            .unwrap_or_default();
        changed |= common::color_mode(ui, settings, metadata, family.color_mode_active(settings));
        let available = if mono {
            &[
                EditingSection::Mix,
                EditingSection::WhiteBalance,
                EditingSection::Tone,
                EditingSection::Saturation,
                EditingSection::ColorEditor,
                EditingSection::Noise,
                EditingSection::Sharpening,
                EditingSection::Corrections,
            ][..]
        } else {
            &[
                EditingSection::WhiteBalance,
                EditingSection::Tone,
                EditingSection::Saturation,
                EditingSection::ColorEditor,
                EditingSection::Noise,
                EditingSection::Sharpening,
                EditingSection::Corrections,
            ][..]
        };
        changed |=
            super::sections::show(ui, order, available, menus, |ui, section| match section {
                EditingSection::WhiteBalance => common::white_balance(
                    ui,
                    settings,
                    metadata,
                    family.white_balance_active(settings),
                ),
                EditingSection::Mix => {
                    let mut mix = settings.monochrome.mix;
                    crate::mixer::show_with_help(ui, &mut mix, defaults.monochrome.mix, "RGB Mix")
                }
                EditingSection::Tone => common::tone(ui, settings, family, exposure),
                EditingSection::Saturation => super::saturation::show(ui, settings),
                EditingSection::ColorEditor => {
                    super::color_editor::show(ui, settings, &mut *range_preview)
                }
                EditingSection::Noise => noise_and_detail(ui, settings, &defaults, family),
                EditingSection::Sharpening => {
                    common::sharpening_with_range(ui, settings, defaults.sharpen_amount, -2. ..=2.)
                }
                EditingSection::Corrections => corrections(ui, settings, &defaults),
                _ => false,
            });
        return changed;
    } else {
        ui.label("Rendering for this camera is not available yet.");
        ui.label("Use Inspect to view the available sensor planes.");
    }
    false
}

fn noise_and_detail(
    ui: &mut egui::Ui,
    settings: &Settings,
    defaults: &Settings,
    family: &dyn foveonic::render::Family,
) -> bool {
    common::section_header(ui, EditingSection::Noise, "Noise and Detail", None);
    let mono = settings.is_monochrome();
    let noise_defaults = defaults
        .reconstruction
        .unwrap_or_else(|| family.default_noise_controls());
    let mut noise = settings.reconstruction.unwrap_or(noise_defaults);
    // The switches turn off cleanup and Smooth/Crisp in either rendering.
    let mut changed = switch(
        ui,
        "/reconstruction/noise_enabled",
        "Noise",
        noise.noise_enabled,
    );
    ui.add_enabled_ui(noise.noise_enabled, |ui| {
        if !mono {
            changed |= crate::multi_edit_controls::field(ui, "/reconstruction/chroma", |ui| {
                common::adjustment(
                    ui,
                    "Chroma noise",
                    &mut noise.chroma,
                    0..=4,
                    noise_defaults.chroma,
                )
            });
            changed |= crate::multi_edit_controls::field(ui, "/reconstruction/luminance", |ui| {
                common::adjustment(
                    ui,
                    "Luma noise",
                    &mut noise.luminance,
                    0..=4,
                    noise_defaults.luminance,
                )
            });
        } else {
            let mut mono_noise = settings.monochrome.noise;
            changed |= crate::multi_edit_controls::field(ui, "/monochrome/noise", |ui| {
                common::adjustment(
                    ui,
                    "Mono noise",
                    &mut mono_noise,
                    0..=4,
                    defaults.monochrome.noise,
                )
            });
        }
    });
    changed |= switch(
        ui,
        "/reconstruction/detail_enabled",
        "Detail",
        noise.detail_enabled,
    );
    let (mut detail, detail_default) = if mono {
        let default = defaults.monochrome_smoothness.unwrap_or(0.5);
        (settings.monochrome_smoothness.unwrap_or(default), default)
    } else {
        (noise.detail, noise_defaults.detail)
    };
    ui.add_enabled_ui(noise.detail_enabled, |ui| {
        changed |= crate::multi_edit_controls::field(
            ui,
            if mono {
                "/monochrome_smoothness"
            } else {
                "/reconstruction/detail"
            },
            |ui| {
                common::stepped_adjustment(
                    ui,
                    "Smooth / Crisp",
                    &mut detail,
                    0. ..=1.,
                    detail_default,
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

fn corrections(ui: &mut egui::Ui, settings: &Settings, defaults: &Settings) -> bool {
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
