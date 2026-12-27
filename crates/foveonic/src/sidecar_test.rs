//! Checks editing recipe defaults, exact persistence, bounded malformed inputs, and atomic preservation.

use super::*;
use crate::{noise, render::RepairThreshold};
use std::fs;

struct Directory(tempfile::TempDir);
impl Directory {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir(directory.path().join("foveonic")).unwrap();
        Self(directory)
    }
    fn input(&self) -> PathBuf {
        self.0.path().join("photo.X3F")
    }
}

fn edited() -> Recipe {
    let mut settings = Recipe::new("Shade", "Vivid");
    settings.exposure = -0.0;
    settings.saturation = 0.8;
    settings.tone.contrast = f64::from_bits(0x3fd5555555555555);
    settings.tone.shadows = -1.25;
    settings.tone.highlights = 0.75;
    settings.repair = Some(RepairThreshold::Manual(7));
    settings.despeckle = false;
    settings.row_correction = false;
    settings.highlight_restoration = false;
    settings.highlight_threshold_ev = Some(1.25);
    settings.sharpen_amount = Some(0.25);
    settings.highlight_mode = crate::render::HighlightMode::ColorField;
    settings.color_field.selectivity = 0.5;
    settings.color_field.approach = crate::render::ColorFieldApproach::LocalGradient;
    settings.crop = crate::crop::Crop {
        bounds: [0.1, 0.2, 0.8, 0.9],
        aspect: crate::crop::Aspect::Ratio([4., 5.]),
        flipped: true,
    };
    let mut controls = noise::Controls {
        chroma: 4,
        luminance: 0,
        banding: 4,
        color_smooth_crisp: 0.42,
        ..Default::default()
    };
    controls.texture.fine = 0.8;
    controls.texture.coarse = 0.25;
    controls.texture.fine_size = 0.75;
    controls.texture.coarse_size = 1.6;
    settings.reconstruction = Some(controls);
    settings
}

#[test]
fn recipes_round_trip_all_settings_and_named_automatic_choices_exactly() {
    for original in [
        Recipe::new("", ""),
        Recipe::new("Auto", "Standard"),
        edited(),
    ] {
        let bytes = encode(&original).unwrap();
        let restored = decode(&bytes).unwrap();
        assert_eq!(original, restored);
        assert_eq!(original.exposure.to_bits(), restored.exposure.to_bits());
        assert_eq!(
            original.tone.contrast.to_bits(),
            restored.tone.contrast.to_bits()
        );
        assert_eq!(bytes, encode(&restored).unwrap());
    }
    let value: serde_json::Value = serde_json::from_slice(&encode(&edited()).unwrap()).unwrap();
    assert!(value["settings"]["color_dq_gain"].is_null());
    assert!(value["settings"]["reconstruction"]
        .get("overrides")
        .is_none());
    assert!(value["settings"]["reconstruction"]["texture"]
        .get("enabled")
        .is_none());
    assert!(value["settings"].get("viewport").is_none());
    assert!(value["settings"].get("sensor_gain").is_none());
    let mut retired = value;
    retired["settings"]["sensor_gain"] = serde_json::json!(1.);
    assert_eq!(
        decode(&serde_json::to_vec(&retired).unwrap()).unwrap(),
        edited()
    );
}

#[test]
fn version_one_preserves_both_quattro_smooth_crisp_choices() {
    use crate::render::controls;
    use crate::source::ProcessingFamily::Quattro;
    use serde_json::json;

    for monochrome in [Some(0.75), None] {
        let saved = json!({
            "format": "foveonic-editing",
            "version": 1,
            "settings": {
                "reconstruction": {"detail": 0.25},
                "monochrome_smoothness": monochrome,
            },
        });
        let recipe = decode(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(recipe.reconstruction.unwrap().color_smooth_crisp, 0.25);
        assert_eq!(recipe.monochrome_smooth_crisp, monochrome);

        let encoded: serde_json::Value = serde_json::from_slice(&encode(&recipe).unwrap()).unwrap();
        let entries = controls::entries(&recipe, Quattro);
        for id in ["/reconstruction/detail", "/monochrome_smoothness"] {
            let expected = saved["settings"].pointer(id).unwrap();
            assert_eq!(encoded["settings"].pointer(id), Some(expected));
            assert_eq!(entries.get(id), Some(expected));
        }
    }
}

#[test]
fn missing_edit_fields_use_shared_defaults_and_preserve_supplied_values() {
    let defaults = Recipe::default();
    assert_eq!(defaults, Recipe::new("", ""));
    let minimal = br#"{"format":"foveonic-editing","version":1,"settings":{}}"#;
    assert_eq!(decode(minimal).unwrap(), defaults);
    let partial = br#"{"format":"foveonic-editing","version":1,"settings":{"exposure":1.25,"repair":null,"tone":{"shadows":-0.5},"reconstruction":{"chroma":4}}}"#;
    let mut expected = defaults;
    expected.exposure = 1.25;
    expected.repair = None;
    expected.tone.shadows = -0.5;
    let noise = noise::Controls {
        chroma: 4,
        ..Default::default()
    };
    expected.reconstruction = Some(noise);
    assert_eq!(decode(partial).unwrap(), expected);
    assert_eq!(decode(&encode(&expected).unwrap()).unwrap(), expected);

    let original: serde_json::Value = serde_json::from_slice(&encode(&edited()).unwrap()).unwrap();
    // Compare the on-disk representation on both sides. Direct to_value widens f32 fractions.
    let default_fields: serde_json::Value =
        serde_json::from_slice(&encode(&Recipe::default()).unwrap()).unwrap();
    let default_fields = &default_fields["settings"];
    for (field, default_value) in default_fields.as_object().unwrap() {
        let mut missing = original.clone();
        missing["settings"].as_object_mut().unwrap().remove(field);
        let restored = decode(&serde_json::to_vec(&missing).unwrap()).unwrap();
        let mut expected = original["settings"].clone();
        expected[field] = default_value.clone();
        let actual: serde_json::Value =
            serde_json::from_slice(&encode(&restored).unwrap()).unwrap();
        assert_eq!(actual["settings"], expected, "{field}");
    }
    // Existing recipes keep their column midpoint when the new field is absent.
    let mut older = original.clone();
    older["settings"]["reconstruction"]
        .as_object_mut()
        .unwrap()
        .remove("banding");
    let restored = decode(&serde_json::to_vec(&older).unwrap()).unwrap();
    let mut expected = edited();
    expected.reconstruction.as_mut().unwrap().banding = 2;
    assert_eq!(restored, expected);
}

#[test]
fn extra_fields_at_every_recipe_object_are_ignored_without_changing_known_edits() {
    fn add_extra(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(fields) => {
                for value in fields.values_mut() {
                    add_extra(value);
                }
                fields.insert(
                    "future_control".into(),
                    serde_json::json!({"arbitrary":[1,2,3]}),
                );
            }
            serde_json::Value::Array(values) => values.iter_mut().for_each(add_extra),
            _ => {}
        }
    }
    let mut original = edited();
    // Tagged enum objects are values, not extensible control structs.
    original.crop.aspect = crate::crop::Aspect::Original;
    original.repair = None;
    original
        .photographic
        .color_editor
        .advanced
        .push(Default::default());
    let mut value: serde_json::Value = serde_json::from_slice(&encode(&original).unwrap()).unwrap();
    add_extra(&mut value);
    value["settings"]["research"] = serde_json::json!({
        "noise":{"enabled":false},
        "sharpening":{"method":"richardson_lucy","amount":3.47},
        "monochrome":{"method":"Original"}
    });
    assert_eq!(
        decode(&serde_json::to_vec(&value).unwrap()).unwrap(),
        original
    );
    assert_eq!(decode(&encode(&original).unwrap()).unwrap(), original);
}

#[test]
fn partial_nested_controls_default_missing_fields_and_ignore_extra_fields() {
    let bytes = br#"{"format":"foveonic-editing","version":1,"settings":{
        "exposure":0.75,
        "rotation":{"turns":1,"future":true},
        "white_balance_bias":{"warmth":0.25,"future":null},
        "photographic":{"sharpening":{"amount":0.5,"future":[1,2]}},
        "reconstruction":{"texture":{"fine":0.8,"future":{}}},
        "research":{"anything":"ignored"}
    }}"#;
    let mut expected = Recipe {
        exposure: 0.75,
        ..Default::default()
    };
    expected.rotation.turns = 1;
    expected.white_balance_bias.warmth = 0.25;
    expected.photographic.sharpening.amount = 0.5;
    let mut noise = noise::Controls::default();
    noise.texture.fine = 0.8;
    expected.reconstruction = Some(noise);
    assert_eq!(decode(bytes).unwrap(), expected);
}

#[test]
fn schema_differences_are_metadata_and_do_not_change_deserialization() {
    let input = serde_json::json!({"settings": {
        "exposure":1.,"future":{"arbitrary":true},"white_balance_bias":{"warmth":0.25}
    }, "extra/envelope":null});
    let model = serde_json::json!({"settings": {
        "exposure":1.,"rotation":{},"white_balance_bias":{"warmth":0.25,"tint":0.}
    }});
    let mut defaulted = Vec::new();
    let mut ignored = Vec::new();
    schema_fields(&input, &model, "", &mut defaulted, &mut ignored);
    ignored.sort();
    assert_eq!(
        defaulted,
        ["/settings/rotation", "/settings/white_balance_bias/tint"]
    );
    assert_eq!(ignored, ["/extra~1envelope", "/settings/future"]);
}

#[test]
fn monochrome_retains_both_modes_and_older_recipes_select_color() {
    let mut s = edited();
    s.rendering = crate::render::Rendering::Monochrome;
    s.monochrome = crate::render::MonochromeControls {
        mix: [0., 0., 1.],
        noise: 4,
        banding: 0,
        ..Default::default()
    };
    let restored = decode(&encode(&s).unwrap()).unwrap();
    assert_eq!(s, restored);
    let mut color = restored.clone();
    color.rendering = crate::render::Rendering::Color;
    let color = decode(&encode(&color).unwrap()).unwrap();
    assert_eq!(color.monochrome, restored.monochrome);
    assert_eq!(color.reconstruction, restored.reconstruction);
    assert_eq!(color.color_mode, "Vivid");
    assert_eq!(color.saturation, 0.8);
    let mut older: serde_json::Value = serde_json::from_slice(&encode(&edited()).unwrap()).unwrap();
    for field in ["rendering", "monochrome"] {
        older["settings"].as_object_mut().unwrap().remove(field);
    }
    assert_eq!(
        decode(&serde_json::to_vec(&older).unwrap()).unwrap(),
        edited()
    );
    for mix in [[0.; 3], [-0.5, 0.5, 1.], [0.5; 3], [f32::NAN, 0., 1.]] {
        s.monochrome.mix = mix;
        assert!(encode(&s).is_err());
    }
}

#[test]
fn malformed_recipes_versions_and_invalid_known_values_are_rejected() {
    assert!(decode(b"{").is_err());
    assert!(decode(&vec![b' '; MAX_BYTES as usize + 1]).is_err());
    for edit in [
        ("version", serde_json::json!(2)),
        ("format", serde_json::json!("another-app")),
    ] {
        let mut value: serde_json::Value =
            serde_json::from_slice(&encode(&edited()).unwrap()).unwrap();
        value[edit.0] = edit.1;
        assert!(decode(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    let mut value: serde_json::Value = serde_json::from_slice(&encode(&edited()).unwrap()).unwrap();
    value["settings"]["saturation"] = serde_json::json!(-1.);
    assert!(decode(&serde_json::to_vec(&value).unwrap()).is_err());
    value["settings"]["saturation"] = serde_json::json!(1.);
    value["settings"]["new_setting"] = serde_json::json!(1.);
    assert_eq!(
        decode(&serde_json::to_vec(&value).unwrap())
            .unwrap()
            .saturation,
        1.
    );
    let mut invalid = edited();
    invalid.tone.highlights = f64::NAN;
    assert!(encode(&invalid).is_err());
    invalid = edited();
    invalid.reconstruction.as_mut().unwrap().texture.fine_size = 2.1;
    assert!(encode(&invalid).is_err());
    let bytes = String::from_utf8(encode(&edited()).unwrap()).unwrap();
    let duplicate = bytes.replace("\"version\": 1,", "\"version\": 1, \"version\": 1,");
    assert!(decode(duplicate.as_bytes()).is_err());
    let duplicate_setting = bytes.replace(
        "\"saturation\": 0.8,",
        "\"saturation\": 0.8, \"saturation\": 1.0,",
    );
    assert!(decode(duplicate_setting.as_bytes()).is_err());
    let invalid_setting = bytes.replace("\"saturation\": 0.8,", "\"saturation\": null,");
    assert!(decode(invalid_setting.as_bytes()).is_err());
    let duplicate_texture = bytes.replace("\"fine\": 0.8,", "\"fine\": 0.8, \"fine\": 0.5,");
    assert!(decode(duplicate_texture.as_bytes()).is_err());
    for (field, invalid) in [
        ("banding", serde_json::json!(5)),
        ("banding", serde_json::json!(1.5)),
        ("banding", serde_json::Value::Null),
    ] {
        let mut value: serde_json::Value =
            serde_json::from_slice(&encode(&edited()).unwrap()).unwrap();
        value["settings"]["reconstruction"][field] = invalid;
        assert!(decode(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    let mut oversized = edited();
    oversized.color_mode = "a".repeat(MAX_BYTES as usize);
    assert!(encode(&oversized).is_err());
}

#[test]
fn recovery_threshold_keeps_auto_manual_and_disabled_recipes() {
    for enabled in [false, true] {
        for ev in [None, Some(-2.), Some(-0.), Some(0.), Some(1.25), Some(2.)] {
            let original = Recipe {
                highlight_restoration: enabled,
                highlight_threshold_ev: ev,
                ..Default::default()
            };
            let restored = decode(&encode(&original).unwrap()).unwrap();
            assert_eq!(restored, original);
            assert_eq!(
                restored.highlight_threshold_ev.map(f32::to_bits),
                ev.map(f32::to_bits)
            );
        }
    }
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.01, 2.01] {
        let original = Recipe {
            highlight_threshold_ev: Some(invalid),
            ..Default::default()
        };
        assert!(encode(&original).is_err());
    }
    for invalid in [
        serde_json::json!(-2.01),
        serde_json::json!(2.01),
        serde_json::json!("auto"),
    ] {
        let mut value: serde_json::Value =
            serde_json::from_slice(&encode(&edited()).unwrap()).unwrap();
        value["settings"]["highlight_threshold_ev"] = invalid;
        assert!(decode(&serde_json::to_vec(&value).unwrap()).is_err());
    }
}

#[test]
fn atomic_save_preserves_x3f_and_replaces_malformed_or_newer_recipes() {
    let directory = Directory::new();
    let input = directory.input();
    fs::write(&input, b"immutable source").unwrap();
    assert!(matches!(load(&input).unwrap(), Saved::Missing));
    assert_eq!(path(&input).file_name().unwrap(), "photo.X3F.foveonic.json");
    save(&input, &edited()).unwrap();
    assert_eq!(load(&input).unwrap().recipe(), Some(edited()));
    save(&input, &Recipe::new("Auto", "Standard")).unwrap();
    assert_eq!(
        load(&input).unwrap().recipe(),
        Some(Recipe::new("Auto", "Standard"))
    );
    assert_eq!(fs::read(&input).unwrap(), b"immutable source");
    assert_eq!(fs::read_dir(directory.0.path()).unwrap().count(), 2);
    for unusable in [
        &b"invalid recipe"[..],
        br#"{"format":"foveonic-editing","version":2,"settings":{}}"#,
        &vec![b' '; MAX_BYTES as usize + 1],
    ] {
        fs::write(path(&input), unusable).unwrap();
        assert!(matches!(load(&input).unwrap(), Saved::Malformed(_)));
        save(&input, &edited()).unwrap();
        assert_eq!(load(&input).unwrap().recipe(), Some(edited()));
    }
    assert_eq!(fs::read_dir(directory.0.path()).unwrap().count(), 2);
}

#[test]
fn missing_parent_or_unreadable_destination_cannot_create_a_recipe() {
    let directory = Directory::new();
    assert!(save(&directory.0.path().join("missing/photo.x3f"), &edited()).is_err());
    fs::create_dir(path(&directory.input())).unwrap();
    assert!(load(&directory.input()).is_err());
    assert!(save(&directory.input(), &edited()).is_err());
}

#[cfg(any(macos, linux))]
#[test]
fn save_keeps_a_recipe_file_it_cannot_read() {
    use std::os::unix::fs::PermissionsExt;
    let directory = Directory::new();
    let input = directory.input();
    save(&input, &edited()).unwrap();
    fs::set_permissions(path(&input), fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(path(&input)).is_ok() {
        return; // Permissions do not restrict this user, such as root.
    }
    assert!(load(&input).is_err());
    assert!(save(&input, &Recipe::default()).is_err());
    fs::set_permissions(path(&input), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(load(&input).unwrap().recipe(), Some(edited()));
}

#[cfg(any(macos, linux))]
#[test]
fn sidecar_paths_preserve_non_utf8_filenames() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let input = PathBuf::from(std::ffi::OsString::from_vec(b"photo-\xff.X3F".to_vec()));
    assert_eq!(
        path(&input).as_os_str().as_bytes(),
        b"foveonic/photo-\xff.X3F.foveonic.json"
    );
}

#[test]
#[ignore = "gpu originals"]
fn restored_recipe_replays_exact_photographic_pixels() {
    use crate::{
        profile::Profile,
        render::{Engine, NativePhoto},
        source::Source,
    };
    let input = crate::test_originals().join("blue-parking-sign.x3f");
    let source = Source::open(input).unwrap();
    let engine = Engine::test_executor();
    let mut settings = edited();
    settings.white_balance = "Sunlight".into();
    settings.color_mode = "Standard".into();

    settings.highlight_restoration = true;
    // The photo takes what its family offers of the edited recipe.
    let (settings, _) = crate::render::RecipeDefaults::default()
        .open(Some(&settings), &source.metadata.record)
        .unwrap();
    let mut restored = decode(&encode(&settings).unwrap()).unwrap().into_request();
    let mut settings = settings.into_request();
    settings.parameters.output_size = Some([96, 144]);
    // The export size belongs to this render, not to the saved recipe.
    assert_eq!(restored.parameters, Default::default());
    restored.parameters = settings.parameters.clone();
    let original = engine
        .render(&source, &settings, &mut Profile::default())
        .unwrap();
    let mut session = NativePhoto::new(source);
    let mut artifacts = engine
        .render_native_photo(
            &mut session,
            &restored,
            &["final"],
            || false,
            &mut Profile::default(),
        )
        .unwrap()
        .unwrap();
    let crate::inspection::Content::Image(replayed) = artifacts.pop().unwrap().content else {
        panic!("image")
    };
    assert!(
        engine.readback_image(&original).unwrap() == engine.readback_image(&replayed).unwrap(),
        "recipe replay changes photographic samples"
    );
}

#[test]
fn unreadable_sidecar_preserves_the_io_cause_and_path() {
    let directory = Directory::new();
    let destination = directory.0.path().join("recipe.json");
    fs::create_dir(&destination).unwrap();
    let error = load_at(&destination).unwrap_err();
    assert!(error
        .to_string()
        .starts_with(&destination.display().to_string()));
    let cause = error.source().unwrap();
    assert!(cause
        .downcast_ref::<std::io::Error>()
        .unwrap()
        .raw_os_error()
        .is_some());
}
