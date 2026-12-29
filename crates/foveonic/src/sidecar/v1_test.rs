//! Checks version 1 edits through discovery, conversion, ordinary saves and explicit upgrades.

use super::*;
use crate::{
    render::Recipe,
    sidecar::{self, Saved},
    source::{Metadata, ProcessingFamily::*},
};
use std::fs;

const FIXTURE: &[u8] = include_bytes!("fixtures/editing-v1.json");

fn record(family: ProcessingFamily) -> MetadataSummary {
    Metadata::synthetic(
        family,
        [1, 1],
        [
            ("X3F_ADJUSTMENT_CHROMA_NOISE".into(), "0.75".into()),
            ("X3F_ADJUSTMENT_SMOOTHNESS".into(), "0.25".into()),
        ]
        .into(),
    )
    .record
}

fn recipe(family: ProcessingFamily, settings: Value) -> Recipe {
    let bytes = serde_json::to_vec(&json!({
        "format": "foveonic-editing", "version": 1, "settings": settings,
    }))
    .unwrap();
    sidecar::Earlier::V1
        .convert(&bytes, Some(&record(family)))
        .unwrap()
}

#[test]
fn every_saved_field_arrives_except_the_declared_moves_and_retirements() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("photo.X3F");
    fs::create_dir(directory.path().join("foveonic")).unwrap();
    let earlier = directory.path().join("foveonic/photo.X3F.foveonic.json");
    fs::write(&earlier, FIXTURE).unwrap();
    assert!(sidecar::has_earlier(&input));
    let loaded = sidecar::load_with_summary(&input, || Ok(record(Merrill)))
        .unwrap()
        .recipe()
        .unwrap();
    assert!(!sidecar::path(&input).exists());
    assert_eq!(fs::read(earlier).unwrap(), FIXTURE);
    let saved: Value = serde_json::from_slice(&sidecar::encode(&loaded).unwrap()).unwrap();
    let mut expected = serde_json::from_slice::<Value>(FIXTURE).unwrap()["settings"].take();
    for key in RETIRED {
        assert!(expected
            .as_object_mut()
            .unwrap()
            .remove(&key[1..])
            .is_some());
    }
    // The monochrome pipeline ignored the disabled color Noise switch.
    assert_eq!(expected["reconstruction"]["noise_enabled"], false);
    expected["reconstruction"]["noise_enabled"] = json!(true);
    for &(from, to) in MOVES {
        let (parent, key) = from.rsplit_once('/').unwrap();
        let value = expected
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key)
            .unwrap();
        put(&mut expected, to, value);
    }
    for group in ["reconstruction", "monochrome"] {
        let fields = expected[group].as_object_mut().unwrap();
        let enabled = fields.remove("detail_enabled").unwrap();
        let texture = fields.remove("texture").unwrap();
        if group == "monochrome" {
            expected["detail"]["restoration"]["enabled"] = enabled;
            expected["detail"]["restoration"]["texture"] = texture;
        }
    }
    for group in [
        "reconstruction",
        "merrill_banding",
        "merrill_speckles",
        "neutralize_shadows",
    ] {
        assert_eq!(
            expected.as_object_mut().unwrap().remove(group),
            Some(json!({}))
        );
    }
    assert_eq!(
        expected["photographic"]
            .as_object_mut()
            .unwrap()
            .remove("sharpening"),
        Some(json!({}))
    );
    assert_eq!(
        expected.as_object_mut().unwrap().remove("highlight_amount"),
        Some(Value::Null)
    );
    assert_eq!(
        expected
            .as_object_mut()
            .unwrap()
            .remove("highlight_threshold_ev"),
        Some(Value::Null)
    );
    expected["highlight_threshold"] = Value::Null;
    assert_eq!(saved["recipe"], expected);
}

#[test]
fn omitted_null_empty_and_explicit_groups_keep_their_distinct_meanings() {
    for missing in [json!({}), json!({"reconstruction":null})] {
        let classic = recipe(Classic, missing.clone());
        assert!(!classic.noise.enabled && classic.noise.speckles.enabled);
        assert_eq!(recipe(Merrill, missing.clone()), Recipe::default());
        let quattro = recipe(Quattro, missing);
        assert_eq!(quattro.noise.chroma, 3);
        assert_eq!(quattro.detail.restoration.color_smooth_crisp, 0.25);
    }
    for family in [Classic, Merrill, Quattro] {
        let empty = recipe(
            family,
            json!({"reconstruction":{}, "photographic":{"sharpening":{}}}),
        );
        assert_eq!(empty, Recipe::default());
        let explicit = recipe(
            family,
            json!({
                "rendering":"monochrome", "despeckle":false, "corrections_enabled":false,
                "reconstruction":{"noise_enabled":false,"chroma":4,"texture":{"fine":0.25}},
                "monochrome":{"texture":{"fine":1.75}}, "monochrome_smoothness":0.75,
                "dehaze":{"amount":1.5}, "highlight_restoration":true,
            }),
        );
        assert_eq!(explicit.noise.enabled, family != Quattro);
        assert!(!explicit.noise.speckles.enabled);
        assert_eq!(explicit.noise.chroma, 4);
        assert_eq!(
            explicit.detail.restoration.texture.fine,
            if family == Merrill { 1.75 } else { 0.25 }
        );
        assert_eq!(
            explicit.detail.restoration.monochrome_smooth_crisp,
            Some(0.75)
        );
        assert_eq!(explicit.dehaze.amount, 1.5);
        assert!(explicit.highlight_restoration);
    }
}

#[test]
fn amounts_above_the_new_maximum_keep_the_highest_available_strength() {
    for family in [Classic, Merrill] {
        let migrated = recipe(family, json!({"sharpen_amount":5.}));
        assert_eq!(migrated.detail.sharpening.camera_amount, Some(4.));
        assert!(sidecar::encode(&migrated).is_ok());
    }
    for family in [Some("Classic"), Some("Merrill"), None] {
        let mut entries = [("/sharpen_amount".into(), json!(5.))]
            .into_iter()
            .collect();
        convert_entries(&mut entries, family);
        assert_eq!(entries["/detail/sharpening/camera_amount"], json!(4.));
    }
}

#[test]
fn an_amount_the_camera_never_supported_leaves_other_edits_intact() {
    for (family, amount) in [(Quattro, 3.), (Classic, -1.), (Merrill, -1.)] {
        let migrated = recipe(family, json!({"exposure":1.25,"sharpen_amount":amount}));
        assert_eq!(migrated.detail.sharpening.camera_amount, None);
        assert_eq!(migrated.exposure, 1.25);
    }
}

#[test]
fn signed_quattro_amounts_move_even_when_inactive_and_auto_survives() {
    for amount in [None, Some(-2.), Some(-1.), Some(0.), Some(1.), Some(2.)] {
        let settings = recipe(
            Quattro,
            json!({
                "sharpening_enabled":false, "sharpen_amount": amount,
                "photographic":{"sharpening":{"method":"universal","amount":1.75}}
            }),
        );
        let sharp = settings.detail.sharpening;
        assert!(!sharp.enabled);
        assert_eq!(sharp.camera_amount, amount.map(|v| v + 2.));
        assert_eq!(sharp.universal.amount, 1.75);
        let bytes = sidecar::encode(&settings).unwrap();
        assert_eq!(sidecar::decode(&bytes).unwrap(), settings);
    }
}

#[test]
fn invalid_retired_inactive_and_duplicate_fields_are_still_errors() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("photo.X3F");
    fs::create_dir(directory.path().join("foveonic")).unwrap();
    let record = record(Merrill);
    for fields in [
        r#""repair":{"manual":16}"#,
        r#""color_dq_gain":-1"#,
        r#""corrections_enabled":null"#,
        r#""monochrome":{"texture":{"fine":4}}"#,
        r#""rendering":"monochrome","reconstruction":{"texture":{"fine_size":0}}"#,
        r#""reconstruction":{"chroma":8}"#,
        r#""sharpen_amount":null,"sharpen_amount":1"#,
        r#""reconstruction":{"texture":{"fine":1,"fine":2}}"#,
        r#""tone":{"shadows":1,"shadows":2}"#,
        r#""photographic":{"sharpening":{"amount":1,"amount":2}}"#,
    ] {
        let bytes =
            format!(r#"{{"format":"foveonic-editing","version":1,"settings":{{{fields}}}}}"#);
        fs::write(path(&input), bytes).unwrap();
        assert!(!sidecar::has_earlier(&input), "{fields}");
        assert!(
            matches!(
                sidecar::load_with_summary(&input, || Ok(&record)).unwrap(),
                Saved::Malformed(_)
            ),
            "{fields}"
        );
    }
}

#[test]
fn even_a_malformed_or_unreadable_current_file_supersedes_the_earlier_one() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("photo.X3F");
    let current = sidecar::path(&input);
    fs::create_dir_all(current.parent().unwrap()).unwrap();
    fs::write(path(&input), FIXTURE).unwrap();
    fs::create_dir(&current).unwrap();
    assert!(sidecar::load_with_summary(&input, || Ok(record(Merrill))).is_err());
    fs::remove_dir(&current).unwrap();
    fs::write(&current, b"invalid").unwrap();
    assert!(matches!(
        sidecar::load_with_summary(&input, || Ok(record(Merrill))).unwrap(),
        Saved::Malformed(_)
    ));
    assert!(!sidecar::upgrade(&input).unwrap());
    assert_eq!(fs::read(&current).unwrap(), b"invalid");
    fs::write(
        &current,
        br#"{"format":"foveonic-editing","version":3,"recipe":{}}"#,
    )
    .unwrap();
    assert_eq!(
        sidecar::load(&input).unwrap().recipe(),
        Some(Recipe::default())
    );
    assert_eq!(fs::read(path(&input)).unwrap(), FIXTURE);
}

#[test]
#[ignore = "originals"]
fn upgrade_reads_the_camera_and_never_replaces_either_file() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("photo.X3F");
    fs::copy(
        crate::test_originals().join("blue-parking-sign.x3f"),
        &input,
    )
    .unwrap();
    fs::create_dir(directory.path().join("foveonic")).unwrap();
    fs::write(path(&input), FIXTURE).unwrap();
    let opened = sidecar::load(&input).unwrap().recipe().unwrap();
    assert_eq!(opened.detail.restoration.texture.fine, 1.75);
    assert!(!sidecar::path(&input).exists());
    assert!(sidecar::upgrade(&input).unwrap());
    assert_eq!(sidecar::load(&input).unwrap().recipe(), Some(opened));
    sidecar::save(&input, &Recipe::default()).unwrap();
    assert!(!sidecar::upgrade(&input).unwrap());
    assert_eq!(
        sidecar::load(&input).unwrap().recipe(),
        Some(Recipe::default())
    );
    assert_eq!(fs::read(path(&input)).unwrap(), FIXTURE);
}

#[test]
fn partial_restoration_chooses_each_field_separately_without_inventing_a_mode() {
    for (old, new) in RESTORATION {
        let color = format!("/reconstruction/{old}");
        let gray = format!("/monochrome/{old}");
        let shared = format!("/detail/restoration/{new}");
        let [a, b] = if *old == "detail_enabled" {
            [json!(false), json!(true)]
        } else {
            [json!(0.75), json!(1.25)]
        };
        for mode in [None, Some("color"), Some("monochrome")] {
            let active = if mode == Some("monochrome") { &b } else { &a };
            for (c, m, expected) in [
                (None, None, None),
                (Some(&a), None, Some(&a)),
                (None, Some(&b), Some(&b)),
                (Some(&a), Some(&a), Some(&a)),
                (Some(&a), Some(&b), Some(active)),
            ] {
                let mut entries = Map::new();
                if let Some(mode) = mode {
                    entries.insert("/rendering".into(), json!(mode));
                }
                let mut wanted = entries.clone();
                if let Some(value) = expected {
                    wanted.insert(shared.clone(), value.clone());
                }
                if let Some(value) = c {
                    entries.insert(color.clone(), value.clone());
                }
                if let Some(value) = m {
                    entries.insert(gray.clone(), value.clone());
                }
                convert_entries(&mut entries, None);
                assert_eq!(entries, wanted);
            }
        }
    }
}

#[test]
fn a_shared_preset_prefers_the_non_classic_noise_switch_even_in_monochrome() {
    for classic in [None, Some(false), Some(true)] {
        for noise in [None, Some(false), Some(true)] {
            let mut entries = Map::new();
            entries.insert("/rendering".into(), json!("monochrome"));
            if let Some(enabled) = classic {
                entries.insert("/reconstruction".into(), json!(enabled));
            }
            if let Some(enabled) = noise {
                entries.insert("/reconstruction/noise_enabled".into(), json!(enabled));
            }
            convert_entries(&mut entries, None);
            assert_eq!(
                entries.remove("/noise/enabled"),
                noise.or(classic).map(Value::from)
            );
            assert_eq!(Value::Object(entries), json!({"/rendering":"monochrome"}));
        }
    }
}
