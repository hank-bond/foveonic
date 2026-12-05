//! Formats available X3F metadata as photographic readouts.

use eframe::egui;
use foveonic::source::{CaptureFacts, Choice, Metadata, MetadataSummary, RecordedChoices};

fn compact(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").unwrap_or(&text).to_owned()
}
fn aperture(f_number: f64) -> String {
    format!("f/{}", compact(f_number))
}
/// Show the nearest standard shutter speed, as cameras label them.
fn shutter(seconds: f64) -> String {
    if seconds >= 1. {
        return format!("{} s", compact(seconds));
    }
    const SPEEDS: &[f64] = &[
        1., 1.3, 1.6, 2., 2.5, 3., 4., 5., 6., 8., 10., 13., 15., 20., 25., 30., 40., 50., 60.,
        80., 100., 125., 160., 200., 250., 320., 400., 500., 640., 800., 1000., 1250., 1600.,
        2000., 2500., 3200., 4000., 5000., 6400., 8000.,
    ];
    let inverse = 1. / seconds;
    let snapped = SPEEDS
        .iter()
        .min_by(|a, b| ((**a / inverse).ln().abs()).total_cmp(&((**b / inverse).ln().abs())))
        .expect("standard speeds");
    format!("1/{}", compact(*snapped))
}
/// EXIF's `YYYY:MM:DD HH:MM:SS` with the date written with hyphens.
fn captured(taken: &str) -> String {
    taken.replacen(':', "-", 2)
}
fn focal_length(millimetres: f64) -> String {
    format!("{} mm", compact(millimetres))
}
/// Turn negative zero into zero so it does not print as "-0.0".
fn bias(ev: f64) -> f64 {
    if ev == 0. {
        0.
    } else {
        ev
    }
}
type Rows = Vec<(&'static str, String)>;

fn present<const N: usize>(rows: [(&'static str, Option<String>); N]) -> Rows {
    rows.into_iter()
        .filter_map(|(label, value)| Some((label, value?)))
        .collect()
}

/// How the photograph was exposed, then what identifies the capture. Capture
/// details come from `CaptureFacts`, which also feeds exported EXIF and
/// Spotlight. This only words them for the panel.
fn detail_rows(facts: &CaptureFacts) -> (Rows, Rows) {
    let program = facts.exposure_program.map(|code| {
        match code {
            1 => "Manual",
            2 => "Program",
            3 => "Aperture priority",
            4 => "Shutter priority",
            _ => return code.to_string(),
        }
        .to_owned()
    });
    let metering = facts.metering.map(|code| {
        match code {
            1 => "Average",
            2 => "Center-weighted",
            5 => "Multi-segment",
            _ => return code.to_string(),
        }
        .to_owned()
    });
    (
        present([
            ("Camera", facts.model.clone()),
            ("Lens", facts.lens.clone()),
            ("Focal length", facts.focal_length.map(focal_length)),
            ("Aperture", facts.f_number.map(aperture)),
            ("Shutter", facts.exposure_seconds.map(shutter)),
            ("ISO", facts.iso.map(|v| v.to_string())),
            (
                "Exposure comp.",
                facts.exposure_bias.map(|v| compact(bias(v))),
            ),
            ("Program", program),
            ("Metering", metering),
        ]),
        present([
            ("Captured", facts.taken.as_deref().map(captured)),
            ("Software", facts.firmware.clone()),
            ("Serial", facts.serial.clone()),
        ]),
    )
}

/// The capture details alone.
pub fn capture_rows(facts: &CaptureFacts) -> Rows {
    let (exposure, identity) = detail_rows(facts);
    [exposure, identity].concat()
}

/// What the camera was set to: the name each choice is listed by, or else
/// the file's own wording.
fn choice_rows(choices: &RecordedChoices) -> Rows {
    let shown = |choice: &Choice<String>| choice.shown().map(str::to_owned);
    present([
        ("White balance", shown(&choices.white_balance)),
        ("Color mode", shown(&choices.color_mode)),
        // A color space is recorded by the name it is known by.
        ("Color space", choices.color_space.recorded.clone()),
    ])
}

/// A photograph's capture details with its recorded choices among them.
pub fn record_rows(record: &MetadataSummary) -> Rows {
    let (exposure, identity) = detail_rows(&record.capture);
    [exposure, choice_rows(&record.choices), identity].concat()
}

/// The short exposure readout under the viewport and in browser tooltips.
pub fn capture_values(facts: &CaptureFacts) -> Vec<String> {
    [
        facts.exposure_seconds.map(shutter),
        facts.f_number.map(aperture),
        facts.focal_length.map(focal_length),
        facts.iso.map(|v| format!("ISO {v}")),
        facts.exposure_bias.map(|v| format!("{:+.1} EV", bias(v))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub fn rows(metadata: &Metadata) -> Rows {
    let record = &metadata.record;
    let mut rows = record_rows(record);
    let [left, top, right, bottom] = record.extent.window;
    rows.insert(
        rows.len().min(12),
        ("Dimensions", format!("{} × {}", right - left, bottom - top)),
    );
    rows
}
pub fn show(ui: &mut egui::Ui, metadata: Option<&Metadata>) {
    let Some(metadata) = metadata else {
        ui.weak("No metadata loaded");
        return;
    };
    egui::Grid::new("photographic metadata")
        .num_columns(2)
        .spacing([12., 7.])
        .show(ui, |ui| {
            for (label, value) in rows(metadata) {
                ui.weak(label);
                ui.add(egui::Label::new(value.clone()).truncate())
                    .on_hover_text(value);
                ui.end_row();
            }
        });
}
/// Made-up metadata without calibration, for a camera the properties name.
#[cfg(test)]
pub(crate) fn test_metadata(
    properties: std::collections::BTreeMap<String, String>,
) -> foveonic::source::Metadata {
    foveonic::source::Metadata {
        record: foveonic::source::MetadataSummary::new(properties, Default::default()).unwrap(),
        calibration: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    fn facts(pairs: &[(&str, &str)]) -> CaptureFacts {
        let properties: BTreeMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        CaptureFacts::from_properties(&properties)
    }
    #[test]
    fn camera_shutter_description_is_shared_by_table_and_viewport() {
        let facts = facts(&[("SHUTTER", "0.01563"), ("SH_DESC", "1/60")]);
        assert_eq!(capture_rows(&facts), [("Shutter", "1/60".into())]);
        assert_eq!(capture_values(&facts), ["1/60"]);
    }
    #[test]
    fn a_recorded_choice_shows_its_listed_name_or_else_the_files_wording() {
        use foveonic::source::{Calibration, ProcessingFamily, PropertyList};
        let list = |names: &[&str]| {
            PropertyList::new(
                names
                    .iter()
                    .map(|name| ((*name).into(), "".into()))
                    .collect(),
            )
            .unwrap()
        };
        let rows = |pairs: &[(&str, &str)]| {
            let properties = pairs
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect();
            let metadata = Metadata::synthetic(ProcessingFamily::Merrill, [1, 1], properties)
                .calibrated(Calibration {
                    lists: [
                        ("WhiteBalanceGains".into(), list(&["Sunlight", "Shade"])),
                        (
                            "ColorModeCompensations".into(),
                            list(&["Standard", "Vivid"]),
                        ),
                    ]
                    .into(),
                    ..Default::default()
                });
            record_rows(&metadata.record)
        };
        assert_eq!(
            rows(&[
                ("WB_DESC", "Daylight"),
                ("CM_DESC", "vivid"),
                ("COLORSPACE", "AdobeRGB"),
            ]),
            [
                ("White balance", "Sunlight".into()),
                ("Color mode", "Vivid".into()),
                ("Color space", "AdobeRGB".into()),
            ]
        );
        // The camera's monochrome mode and anything else its lists do not name.
        assert_eq!(
            rows(&[
                ("WB_DESC", " Mystery "),
                ("CM_DESC", "Monochrome"),
                ("COLORSPACE", "WideGamut"),
            ]),
            [
                ("White balance", "Mystery".into()),
                ("Color mode", "Monochrome".into()),
                ("Color space", "WideGamut".into()),
            ]
        );
        assert!(rows(&[]).is_empty());
    }
    #[test]
    fn photographic_not_measured_formatting() {
        assert_eq!(aperture(4.), "f/4");
        assert_eq!(aperture(2.8), "f/2.8");
        assert_eq!(shutter(0.01013), "1/100");
        assert_eq!(shutter(0.00638), "1/160");
        assert_eq!(shutter(2.), "2 s");
        assert_eq!(captured("2026:09:30 18:11:58"), "2026-09-30 18:11:58");
    }
    #[test]
    fn capture_readout_uses_net_compensation_for_bracketed_shots() {
        let facts = facts(&[
            ("EXPCOMP", "+0.00"),
            ("EXPNET", "+1.00"),
            ("BRACKET", "3 of 3"),
        ]);
        assert_eq!(capture_values(&facts), vec!["+1.0 EV"]);
    }
}
