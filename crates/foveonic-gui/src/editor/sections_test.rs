//! Checks which controls each editor section holds for each camera family, and where presets are listed.

use super::*;
use foveonic::render::controls::CONTROLS;
use foveonic::source::ProcessingFamily::{self, Classic, Merrill, Quattro};
use serde_json::json;

fn holds(section: Section, id: &str, family: ProcessingFamily) -> bool {
    Scope::Tool(section).holds(id, family)
}

#[test]
fn every_section_control_sits_in_one_section_and_family_choices_in_none() {
    for family in ProcessingFamily::ALL {
        for control in CONTROLS {
            let sections = Section::ALL
                .into_iter()
                .filter(|section| holds(*section, control.id, family))
                .count();
            assert!(sections <= 1, "{} in {sections} sections", control.id);
        }
        for id in [
            "/rendering",
            "/color_mode",
            "/prevent_color_clipping",
            "/crop",
            "/rotation",
        ] {
            assert_eq!(Section::of(id, family), None, "{id}");
        }
        assert!(!Scope::All.holds("/crop", family) && !Scope::All.holds("/rotation", family));
        assert!(Scope::All.holds("/rendering", family));
    }
}

/// Merrill shows speckle, row, banding and shadow controls with noise, and
/// detail restoration in its own section. The other families keep despeckle
/// and row correction under Corrections.
#[test]
fn the_noise_and_corrections_split_follows_the_family() {
    for id in [
        "/despeckle",
        "/row_correction",
        "/merrill_banding/method",
        "/merrill_speckles/size",
        "/neutralize_shadows/strength",
        "/merrill_noise_method",
        "/reconstruction/chroma",
    ] {
        assert!(holds(Section::Noise, id, Merrill), "{id}");
    }
    for family in [Classic, Quattro] {
        assert!(holds(Section::Corrections, "/despeckle", family));
        assert!(holds(Section::Corrections, "/row_correction", family));
    }
    assert!(holds(
        Section::Detail,
        "/reconstruction/detail_enabled",
        Merrill
    ));
    assert!(holds(
        Section::Noise,
        "/reconstruction/detail_enabled",
        Quattro
    ));
    assert!(holds(Section::Noise, "/reconstruction", Classic));
    assert!(holds(
        Section::Detail,
        "/reconstruction/texture/fine",
        Merrill
    ));
    assert!(holds(Section::Mix, "/monochrome/mix", Merrill));
    assert!(holds(Section::Noise, "/monochrome_smoothness", Quattro));
    assert!(holds(
        Section::WhiteBalance,
        "/white_balance_bias/warmth",
        Classic
    ));
    assert!(holds(Section::Tone, "/photographic/base_response", Quattro));
    assert!(holds(
        Section::Saturation,
        "/photographic/perceptual/bands/0/saturation",
        Merrill
    ));
    assert!(holds(
        Section::ColorEditor,
        "/photographic/color_editor/advanced",
        Merrill
    ));
    assert!(holds(Section::Corrections, "/dehaze/amount", Merrill));
    assert!(holds(Section::Sharpening, "/sharpen_amount", Classic));
}

/// A section's entries are the photo's own values of that section's controls,
/// and leave out other sections and the render parameters.
#[test]
fn a_scopes_entries_hold_only_its_controls() {
    let mut settings = foveonic::render::Settings::new("Sunlight", "Standard");
    settings.exposure = 1.;
    settings.saturation = 0.3;
    settings.parameters.output_size = Some([200, 300]);
    let tone = Scope::Tool(Section::Tone).entries(&settings, Merrill);
    assert_eq!(tone["/exposure"], 1.);
    assert!(!tone.contains_key("/saturation"));
    let all = Scope::All.entries(&settings, Merrill);
    assert!(all.contains_key("/saturation") && !all.contains_key("/crop"));
}

/// A preset is listed under the one section holding every entry its family
/// offers, otherwise under the whole editor, and not at all for a family it
/// has nothing for.
#[test]
fn presets_are_listed_by_the_controls_they_hold_for_the_family() {
    let entries =
        |ids: &[&str]| -> Entries { ids.iter().map(|id| ((*id).into(), json!(0))).collect() };
    let tone = entries(&["/exposure", "/tone/contrast"]);
    for family in ProcessingFamily::ALL {
        assert_eq!(
            Scope::of_preset(&tone, family),
            Some(Scope::Tool(Section::Tone))
        );
    }
    let merrill_noise = entries(&["/merrill_noise_method", "/despeckle"]);
    assert_eq!(
        Scope::of_preset(&merrill_noise, Merrill),
        Some(Scope::Tool(Section::Noise))
    );
    assert_eq!(
        Scope::of_preset(&merrill_noise, Classic),
        Some(Scope::Tool(Section::Corrections))
    );
    assert_eq!(Scope::of_preset(&merrill_noise, Quattro), None);
    let mixed = entries(&["/exposure", "/saturation"]);
    assert_eq!(Scope::of_preset(&mixed, Quattro), Some(Scope::All));
    assert_eq!(Scope::of_preset(&Entries::new(), Merrill), None);
}
