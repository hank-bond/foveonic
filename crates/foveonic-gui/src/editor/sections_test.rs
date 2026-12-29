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
            let outside = matches!(
                control.id,
                "/rendering" | "/color_mode" | "/prevent_color_clipping" | "/crop" | "/rotation"
            );
            let expected = !outside && controls::offers_control(family, control.id);
            assert_eq!(sections, usize::from(expected), "{family:?} {}", control.id);
        }
        assert!(!Scope::All.holds("/crop", family) && !Scope::All.holds("/rotation", family));
        assert!(Scope::All.holds("/rendering", family));
    }
}

#[test]
fn noise_detail_and_sharpening_have_separate_preset_scopes() {
    for family in ProcessingFamily::ALL {
        let mut settings = Recipe::default();
        settings.noise.enabled = false;
        settings.detail.sharpening.universal.amount = 1.75;
        settings.detail.restoration.texture.fine = 1.25;
        settings.detail.restoration.monochrome_smooth_crisp = Some(0.25);
        let entries = |section| {
            let scope = Scope::Tool(section);
            let values = scope.entries(&settings, family);
            assert_eq!(
                Scope::of_preset(&values, family),
                (!values.is_empty()).then_some(scope)
            );
            values
        };
        let noise = entries(Section::Noise);
        assert_eq!(noise["/noise/enabled"], false);
        assert_eq!(
            noise.contains_key("/noise/speckles/enabled"),
            family != Quattro
        );
        assert_eq!(
            noise.contains_key("/noise/banding/row_correction"),
            family == Merrill
        );
        let detail = entries(Section::Detail);
        assert!(!noise.contains_key("/detail/restoration/enabled"));
        assert!(!detail.contains_key("/detail/sharpening/enabled"));
        match family {
            Classic => assert!(detail.is_empty()),
            Merrill => assert_eq!(detail["/detail/restoration/texture/fine"], 1.25),
            Quattro => {
                assert_eq!(detail["/detail/restoration/monochrome_smooth_crisp"], 0.25);
                assert!(detail.contains_key("/detail/restoration/color_smooth_crisp"));
            }
        }
        let sharp = entries(Section::Sharpening);
        assert_eq!(sharp.len(), 7);
        assert_eq!(sharp["/detail/sharpening/universal/amount"], 1.75);
    }
}

#[test]
fn scopes_follow_the_tools_shown_by_each_family() {
    assert!(holds(Section::Mix, "/monochrome/mix", Merrill));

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
    assert!(holds(Section::Dehaze, "/dehaze/amount", Merrill));
    assert!(holds(
        Section::HighlightRecovery,
        "/highlight_threshold",
        Quattro
    ));
}

/// A section's entries are the photo's own values of that section's controls,
/// and leave out other sections and the render parameters.
#[test]
fn a_scopes_entries_hold_only_its_controls() {
    let mut settings = foveonic::render::Recipe::new("Sunlight", "Standard");
    settings.exposure = 1.;
    settings.saturation = 0.3;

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
    let merrill_noise = entries(&["/noise/method", "/noise/speckles/enabled"]);
    assert_eq!(
        Scope::of_preset(&merrill_noise, Merrill),
        Some(Scope::Tool(Section::Noise))
    );
    assert_eq!(
        Scope::of_preset(&merrill_noise, Classic),
        Some(Scope::Tool(Section::Noise))
    );
    assert_eq!(Scope::of_preset(&merrill_noise, Quattro), None);
    let mixed = entries(&["/exposure", "/saturation"]);
    assert_eq!(Scope::of_preset(&mixed, Quattro), Some(Scope::All));
    assert_eq!(Scope::of_preset(&Entries::new(), Merrill), None);
}

#[test]
fn adding_to_a_preset_replaces_shared_controls_and_keeps_family_specific_ones() {
    let mut library = foveonic::shared_settings::Library::default();
    let mut settings = Recipe::default();
    settings.noise.enabled = false;
    settings.noise.chroma = 4;
    for family in [Merrill, Classic] {
        library
            .save(
                "Night",
                |id| Scope::All.holds(id, family),
                Scope::All.entries(&settings, family),
            )
            .unwrap();
        settings.noise.enabled = true;
        settings.noise.chroma = 2;
    }
    let entries = &library.preset("Night").unwrap().entries;
    assert_eq!(entries["/noise/enabled"], true);
    assert_eq!(entries["/noise/chroma"], 4);
    assert!(!Scope::All.holds("/no_such_control", Merrill));
}
