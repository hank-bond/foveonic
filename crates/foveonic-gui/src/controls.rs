//! Composes the photographic editor from the controls offered by the editing selection.

mod advanced_color;
mod camera;
mod color_editor;
mod color_wheel;
mod common;
pub use common::{adaptive_limits, slider_span, EXPOSURE_SPAN};
mod dehaze;
mod highlights;
mod noise;
pub(crate) mod saturation;
mod sections;
mod sharpening;
mod tone;
pub(crate) use tone::source_menu;

use crate::{browser::Summary, preferences::EditingSection};
use eframe::egui;
use foveonic::source::Metadata;

const NO_SELECTION_NOTICE: &str = "Select a photo to edit it.";
const READING_NOTICE: &str = "Reading this photo…";
const UNREADABLE_NOTICE: &str =
    "This file cannot be read, or its camera is not supported, so it has no editing controls.";

/// Say why there are no controls. Nothing was edited.
fn notice(ui: &mut egui::Ui, text: &str) -> bool {
    ui.label(text);
    false
}

/// Compose editing sections for the current selection.
/// An unreadable focus shows a notice. Other editing targets can still
/// offer shared editing sections.
pub fn processing(
    ui: &mut egui::Ui,
    range_preview: &mut Option<usize>,
    metadata: Option<&Metadata>,
    summary: Option<Summary<'_>>,
    order: &mut Vec<EditingSection>,
    library: &crate::editor::Library,
) -> bool {
    match summary {
        None => return notice(ui, NO_SELECTION_NOTICE),
        Some(Summary::Pending) => ui.label(READING_NOTICE),
        Some(Summary::Unreadable) => ui.label(UNREADABLE_NOTICE),
        Some(Summary::Read(summary))
            if !foveonic::render::family(summary.family).editing_available(metadata) =>
        {
            ui.label("Rendering for this camera is not available yet.");
            ui.label("Use Inspect to view the available sensor planes.")
        }
        Some(Summary::Read(_)) => return sections::show(ui, order, range_preview, library),
    };
    crate::multi_edit_controls::several(ui.ctx())
        && sections::show(ui, order, range_preview, library)
}

#[cfg(test)]
pub(crate) mod tests;
