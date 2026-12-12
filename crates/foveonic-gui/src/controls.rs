//! Selects the camera family's editing panel and shares numerical editing widgets.

mod advanced_color;
mod classic;
mod color_editor;
mod color_wheel;
mod common;
pub use common::{adaptive_limits, slider_span, CAMERA_SHARPENING_SPAN, EXPOSURE_SPAN};
mod dehaze;
mod merrill;
mod quattro;
pub(crate) mod saturation;
mod sections;

use crate::{browser::Summary, preferences::EditingSection};
use eframe::egui;
use foveonic::{
    render::Settings,
    source::{Metadata, MetadataSummary, ProcessingFamily},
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

/// The capture's exposure compensation, which Auto exposure follows.
fn capture_exposure(summary: &MetadataSummary) -> foveonic::source::CaptureExposureCompensation {
    summary.choices.exposure_compensation
}

/// The panel for the selected photo's camera family, which its summary gives.
/// Without a selected photo or a read summary there is no family, so the
/// panel is a notice and no controls.
/// Full `metadata` adds camera presets once a render has read it. Controls
/// draw `settings`, the selected photo's, and push their edits. `range_preview`
/// is the viewed Advanced color range, which is view state rather than an edit.
pub fn processing(
    ui: &mut egui::Ui,
    settings: &Settings,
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
        Some(Summary::Unreadable) => return notice(ui, UNREADABLE_NOTICE),
    };
    let show = match summary.family {
        ProcessingFamily::Classic => classic::show,
        ProcessingFamily::Merrill => merrill::show,
        ProcessingFamily::Quattro => quattro::show,
    };
    show(ui, settings, range_preview, metadata, summary, order, menus)
}

#[cfg(test)]
mod tests;
