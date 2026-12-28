//! Selects the camera family's editing panel and shares numerical editing widgets.

mod advanced_color;
mod classic;
mod color_editor;
mod color_wheel;
mod common;
pub use common::{adaptive_limits, slider_span, EXPOSURE_SPAN};
mod dehaze;
mod merrill;
mod noise;
mod quattro;
pub(crate) mod saturation;
mod sections;
mod tone;

use crate::{browser::Summary, preferences::EditingSection};
use eframe::egui;
use foveonic::{
    render::Recipe,
    source::{Metadata, ProcessingFamily},
};

const NO_SELECTION_NOTICE: &str = "Select a photo to edit it.";
const READING_NOTICE: &str = "Reading this photo…";
const UNREADABLE_NOTICE: &str =
    "This file cannot be read, or its camera is not supported, so it has no editing controls.";

/// Say why there are no controls. Nothing was edited.
fn notice(ui: &mut egui::Ui, text: &str) -> bool {
    ui.label(text);
    false
}

/// The panel for the selected photo's camera family, which its summary gives.
/// An unreadable focus shows a notice. Other editing targets can still
/// offer shared editing sections.
/// Full `metadata` adds camera presets once the original is read. Controls
/// draw `settings`, the selected photo's, and push their edits. `range_preview`
/// is the viewed Advanced color range, which is view state rather than an edit.
pub fn processing(
    ui: &mut egui::Ui,
    settings: &Recipe,
    range_preview: &mut Option<usize>,
    metadata: Option<&Metadata>,
    summary: Option<Summary<'_>>,
    order: &mut Vec<EditingSection>,
    menus: &mut crate::editor::Menus<'_>,
) -> bool {
    let summary = match summary {
        Some(Summary::Read(summary)) => summary,
        None => return notice(ui, NO_SELECTION_NOTICE),
        Some(Summary::Pending) => return notice(ui, READING_NOTICE),
        Some(Summary::Unreadable) => {
            notice(ui, UNREADABLE_NOTICE);
            return sections::other_photos(ui, settings, order, menus);
        }
    };
    let show = match summary.family {
        ProcessingFamily::Classic => classic::show,
        ProcessingFamily::Merrill => merrill::show,
        ProcessingFamily::Quattro => quattro::show,
    };
    show(ui, settings, range_preview, metadata, summary, order, menus)
}

#[cfg(test)]
pub(crate) mod tests;
