//! Remembers per-mode output choices and edits them independently of photographic recipes.

use crate::{export::ExportFormat, preferences::FolderMode, widgets};
use eframe::egui;
use foveonic::{
    importing::ConflictPolicy,
    render::{ProcessingSections, TiffColorSpace},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub format: ExportFormat,
    pub encoding: foveonic::output::EncodingOptions,
    pub tiff_color_space: Option<TiffColorSpace>,
    pub copy_only: bool,
    pub conflict: ConflictPolicy,
    pub dng_sections: ProcessingSections,
    pub tiff_sections: ProcessingSections,
    pub jpeg_sections: ProcessingSections,
    pub png_sections: ProcessingSections,
    pub jxl_sections: ProcessingSections,
}

impl Settings {
    pub fn sections(&self) -> ProcessingSections {
        match self.format {
            ExportFormat::Dng => self.dng_sections,
            ExportFormat::Tiff => self.tiff_sections,
            ExportFormat::Jpeg => self.jpeg_sections,
            ExportFormat::Png => self.png_sections,
            ExportFormat::Jxl => self.jxl_sections,
        }
    }
    fn sections_mut(&mut self) -> &mut ProcessingSections {
        match self.format {
            ExportFormat::Dng => &mut self.dng_sections,
            ExportFormat::Tiff => &mut self.tiff_sections,
            ExportFormat::Jpeg => &mut self.jpeg_sections,
            ExportFormat::Png => &mut self.png_sections,
            ExportFormat::Jxl => &mut self.jxl_sections,
        }
    }

    pub fn formats(&self) -> Vec<ExportFormat> {
        if self.copy_only {
            Vec::new()
        } else {
            vec![self.format]
        }
    }
}

pub fn show(ctx: &egui::Context, open: &mut bool, mode: FolderMode, settings: &mut Settings) {
    if !*open {
        return;
    }
    let response = egui::Modal::new(egui::Id::unique("processing-settings")).show(ctx, |ui| {
        ui.heading(match mode {
            FolderMode::Browse => "Browse processing settings",
            FolderMode::Import => "Import processing settings",
        });
        if mode == FolderMode::Import {
            ui.horizontal(|ui| {
                ui.label("Operation");
                let combo = egui::ComboBox::from_id_salt("processing-operation")
                    .width(widgets::dropdown_width(
                        ui,
                        ["Process + originals", "Copy originals"],
                    ))
                    .selected_text(if settings.copy_only {
                        "Copy originals"
                    } else {
                        "Process + originals"
                    });
                widgets::dropdown(ui, combo, |ui| {
                    widgets::menu_value(ui, &mut settings.copy_only, false, "Process + originals");
                    widgets::menu_value(ui, &mut settings.copy_only, true, "Copy originals");
                });
            });
        }
        if mode == FolderMode::Browse || !settings.copy_only {
            ui.horizontal(|ui| {
                ui.label("Format");
                let combo = egui::ComboBox::from_id_salt("processing-format")
                    .width(widgets::dropdown_width(
                        ui,
                        ExportFormat::ALL
                            .into_iter()
                            .filter(|format| format.supported())
                            .map(ExportFormat::label),
                    ))
                    .selected_text(settings.format.label());
                widgets::dropdown(ui, combo, |ui| {
                    for format in ExportFormat::ALL.into_iter().filter(|f| f.supported()) {
                        widgets::menu_value(ui, &mut settings.format, format, format.label());
                    }
                });
            });
            if settings.format != ExportFormat::Dng {
                ui.horizontal(|ui| {
                    ui.label("Color space");
                    let combo = egui::ComboBox::from_id_salt("processing-color-space")
                        .width(widgets::dropdown_width(
                            ui,
                            std::iter::once("As Shot")
                                .chain(TiffColorSpace::ALL.map(TiffColorSpace::label)),
                        ))
                        .selected_text(
                            settings
                                .tiff_color_space
                                .map_or("As Shot", TiffColorSpace::label),
                        );
                    widgets::dropdown(ui, combo, |ui| {
                        widgets::menu_value(ui, &mut settings.tiff_color_space, None, "As Shot");
                        for space in TiffColorSpace::ALL {
                            widgets::menu_value(
                                ui,
                                &mut settings.tiff_color_space,
                                Some(space),
                                space.label(),
                            );
                        }
                    });
                });
                encoding_controls(ui, settings.format, &mut settings.encoding);
            }
        }
        if mode == FolderMode::Browse || !settings.copy_only {
            ui.separator();
            ui.label("Apply image settings");
            let sections = settings.sections_mut();
            for (title, value) in [
                ("Tone", &mut sections.tone),
                ("Saturation", &mut sections.saturation),
                ("Color Range", &mut sections.color_editor),
                ("Noise", &mut sections.noise),
                ("Detail", &mut sections.detail),
                ("Sharpening", &mut sections.sharpening),
                ("Corrections", &mut sections.corrections),
            ] {
                widgets::checkbox(ui, value, title);
            }
            ui.weak("Required calibration and reconstruction remain active.");
            ui.weak("Sidecars retain all image settings.");
            ui.separator();
        }
        ui.horizontal(|ui| {
            ui.label("On conflict");
            let label = |policy| match policy {
                ConflictPolicy::Overwrite => "Overwrite",
                ConflictPolicy::Rename => "Rename",
            };
            let combo = egui::ComboBox::from_id_salt("processing-conflict")
                .width(widgets::dropdown_width(ui, ["Overwrite", "Rename"]))
                .selected_text(label(settings.conflict));
            widgets::dropdown(ui, combo, |ui| {
                for policy in [ConflictPolicy::Overwrite, ConflictPolicy::Rename] {
                    widgets::menu_value(ui, &mut settings.conflict, policy, label(policy));
                }
            });
        });
        ui.weak("Remembered for this mode and format. Process freezes these choices.");
        if mode == FolderMode::Import {
            ui.weak(if settings.copy_only {
                "Copy X3Fs and edits directly into the destination."
            } else {
                "Write processed files into the destination and originals into x3f/."
            });
        }
        if widgets::button(ui, "Done", false, egui::Vec2::ZERO).clicked() {
            *open = false;
        }
    });
    if response.should_close() {
        *open = false;
    }
}

fn encoding_controls(
    ui: &mut egui::Ui,
    format: ExportFormat,
    options: &mut foveonic::output::EncodingOptions,
) {
    use foveonic::output::{BitDepth, TiffCompression};
    match format {
        ExportFormat::Tiff => {
            ui.horizontal(|ui| {
                ui.label("Compression");
                let combo = egui::ComboBox::from_id_salt("tiff-compression")
                    .width(widgets::dropdown_width(
                        ui,
                        TiffCompression::ALL.map(TiffCompression::label),
                    ))
                    .selected_text(options.tiff_compression.label());
                widgets::dropdown(ui, combo, |ui| {
                    for value in TiffCompression::ALL {
                        widgets::menu_value(
                            ui,
                            &mut options.tiff_compression,
                            value,
                            value.label(),
                        );
                    }
                });
            });
            ui.weak("16-bit RGB. All compression options preserve identical pixels.");
        }
        ExportFormat::Jpeg => {
            ui.horizontal(|ui| {
                ui.label("Quality");
                ui.add(widgets::slider(&mut options.jpeg_quality, 1..=100));
            });
            ui.weak("8-bit RGB with lossy compression.");
        }
        ExportFormat::Png => {
            ui.horizontal(|ui| {
                ui.label("Bit depth");
                let combo = egui::ComboBox::from_id_salt("png-depth")
                    .width(widgets::dropdown_width(ui, ["8-bit", "16-bit"]))
                    .selected_text(if options.png_depth == BitDepth::Eight {
                        "8-bit"
                    } else {
                        "16-bit"
                    });
                widgets::dropdown(ui, combo, |ui| {
                    widgets::menu_value(ui, &mut options.png_depth, BitDepth::Eight, "8-bit");
                    widgets::menu_value(ui, &mut options.png_depth, BitDepth::Sixteen, "16-bit");
                });
            });
            ui.weak("Lossless compression at the selected bit depth.");
        }
        ExportFormat::Jxl => {
            widgets::checkbox(ui, &mut options.jxl_lossless, "Lossless");
            if !options.jxl_lossless {
                ui.horizontal(|ui| {
                    ui.label("Quality");
                    ui.add(widgets::slider(&mut options.jxl_quality, 1..=100));
                });
            }
            ui.horizontal(|ui| {
                ui.label("Compression effort");
                ui.add(widgets::slider(&mut options.jxl_effort, 1..=11));
            });
            ui.weak("Higher effort trades encoding time for smaller files, preserving quality.");
            if options.jxl_effort == 11 {
                ui.weak("Maximum effort is extremely slow and intended for lossless archives.");
            }
            ui.weak("16-bit RGB. Lossless preserves the exact rendered samples.");
        }
        ExportFormat::Dng => (),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiscardTextures as _;

    fn text_center(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .next_back()
            .unwrap()
    }
    pub(super) fn has_label(output: &egui::FullOutput, label: &str) -> bool {
        output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == label))
    }

    #[test]
    fn modal_changes_format_and_tiff_space_and_closes_without_running_work() {
        let ctx = egui::Context::default();
        widgets::install_style(&ctx);
        let mut settings = Settings::default();
        let mut open = true;
        let mut run = |events| {
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000., 600.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| show(ctx, &mut open, FolderMode::Import, &mut settings),
            )
            .discard_textures()
        };
        run(vec![]);
        let output = run(vec![]);
        assert!(!has_label(&output, "Color space"));
        let mut click = |output: &egui::FullOutput, label: &str| {
            let point = text_center(output, label);
            let pointer = |pressed| egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            run(vec![egui::Event::PointerMoved(point), pointer(true)]);
            run(vec![pointer(false)]);
            run(vec![])
        };
        let popup = click(&output, "DNG");
        let output = click(&popup, "TIFF");
        assert!(has_label(&output, "Color space"));
        let popup = click(&output, "Overwrite");
        let output = click(&popup, "Rename");
        let popup = click(&output, "As Shot");
        let output = click(&popup, "ProPhoto RGB");
        let popup = click(&output, "Process + originals");
        let output = click(&popup, "Copy originals");
        assert!(!has_label(&output, "Format"));
        assert!(!has_label(&output, "Color space"));
        let popup = click(&output, "Copy originals");
        let output = click(&popup, "Process + originals");
        assert!(has_label(&output, "TIFF"));
        assert!(has_label(&output, "ProPhoto RGB"));
        click(&output, "Done");
        assert!(!open);
        assert_eq!(settings.format, ExportFormat::Tiff);
        assert_eq!(settings.tiff_color_space, Some(TiffColorSpace::ProPhotoRgb));
        assert_eq!(settings.formats(), vec![ExportFormat::Tiff]);
        assert_eq!(settings.conflict, ConflictPolicy::Rename);
    }

    #[test]
    fn conflict_defaults_to_overwrite_and_roundtrips_independently_for_each_mode() {
        let mut preferences: crate::preferences::Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(
            preferences.browse_processing.conflict,
            ConflictPolicy::Overwrite
        );
        assert_eq!(
            preferences.import_processing.conflict,
            ConflictPolicy::Overwrite
        );
        preferences.browse_processing.conflict = ConflictPolicy::Rename;
        let restored: crate::preferences::Preferences =
            serde_json::from_slice(&serde_json::to_vec(&preferences).unwrap()).unwrap();
        assert_eq!(restored.browse_processing.conflict, ConflictPolicy::Rename);
        assert_eq!(
            restored.import_processing.conflict,
            ConflictPolicy::Overwrite
        );
    }
}

#[cfg(test)]
mod section_tests {
    use super::*;
    #[test]
    fn each_mode_and_format_remembers_independent_section_choices() {
        let mut preferences: crate::preferences::Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(
            preferences.browse_processing.sections(),
            ProcessingSections::default()
        );
        preferences.browse_processing.dng_sections.tone = false;
        preferences.browse_processing.tiff_sections.sharpening = false;
        preferences.import_processing.dng_sections.detail = false;
        preferences.import_processing.tiff_sections.corrections = false;
        let saved = serde_json::to_vec(&preferences).unwrap();
        let mut restored: crate::preferences::Preferences = serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored.browse_processing, preferences.browse_processing);
        assert_eq!(restored.import_processing, preferences.import_processing);
        assert!(!restored.browse_processing.sections().tone);
        restored.browse_processing.format = ExportFormat::Tiff;
        assert!(restored.browse_processing.sections().tone);
        assert!(!restored.browse_processing.sections().sharpening);
        assert!(!restored.import_processing.sections().detail);
        restored.import_processing.format = ExportFormat::Tiff;
        assert!(restored.import_processing.sections().detail);
        assert!(!restored.import_processing.sections().corrections);
    }
}

#[cfg(test)]
mod encoding_tests {
    use super::*;
    use crate::DiscardTextures as _;
    #[test]
    fn every_format_has_independent_sections_and_encoder_choices_survive_preferences() {
        let mut settings = Settings::default();
        settings.encoding.jpeg_quality = 83;
        settings.encoding.jxl_effort = 9;
        settings.encoding.png_depth = foveonic::output::BitDepth::Eight;
        for format in ExportFormat::ALL {
            settings.format = format;
            assert!(settings.sections().tone);
            settings.sections_mut().tone = false;
        }
        let mut restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(restored, settings);
        for format in ExportFormat::ALL {
            restored.format = format;
            assert!(!restored.sections().tone);
        }
        let ctx = egui::Context::default();
        widgets::install_style(&ctx);
        for format in ExportFormat::ALL {
            restored.format = format;
            let output = ctx
                .run_pass(Default::default(), |ctx| {
                    show(ctx, &mut true, FolderMode::Browse, &mut restored)
                })
                .discard_textures();
            let has = |label| super::tests::has_label(&output, label);
            assert_eq!(has("Compression"), format == ExportFormat::Tiff);
            assert_eq!(has("Bit depth"), format == ExportFormat::Png);
            assert_eq!(has("Lossless"), format == ExportFormat::Jxl);
            assert_eq!(has("Quality"), format == ExportFormat::Jpeg);
            assert_eq!(has("Compression effort"), format == ExportFormat::Jxl);
        }
    }
}
