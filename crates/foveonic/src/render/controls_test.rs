//! Checks that the control table agrees with the recipe, the engine's own value checks and each family's offering.

use super::*;
use crate::source::Metadata;

/// Made-up metadata of a camera of `family` that recorded Sunlight and Standard.
fn camera(family: ProcessingFamily) -> Metadata {
    let model = match family {
        Classic => "SIGMA DP2",
        Merrill => "SIGMA DP2 Merrill",
        Quattro => "SIGMA dp2 Quattro",
    };
    Metadata::synthetic(
        family,
        [1, 1],
        [
            ("CAMMODEL".into(), model.into()),
            ("WB_DESC".into(), "Sunlight".into()),
            ("CM_DESC".into(), "Standard".into()),
        ]
        .into(),
    )
    .calibrated(crate::source::Calibration::offering(
        &["Sunlight", "Shade"],
        &["Standard", "Vivid"],
    ))
}

fn camera_defaults(metadata: &Metadata) -> Settings {
    super::super::camera_settings(&metadata.record, None).unwrap()
}

fn entry(id: &str, value: Json) -> Entries {
    [(id.to_owned(), value)].into()
}

/// Every field of the saved recipe is some control's or inside one, so
/// apply and validation reach all of it.
#[test]
fn every_recipe_field_is_a_control() {
    fn leaves(value: &Json, pointer: String, found: &mut Vec<String>) {
        match value {
            Json::Object(object) if !object.is_empty() => {
                for (key, child) in object {
                    leaves(child, format!("{pointer}/{key}"), found);
                }
            }
            Json::Array(items) if items.iter().all(Json::is_object) && !items.is_empty() => {
                for (index, child) in items.iter().enumerate() {
                    leaves(child, format!("{pointer}/{index}"), found);
                }
            }
            _ => found.push(pointer),
        }
    }
    let within = |inner: &str, outer: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let mut settings = Settings {
        reconstruction: Some(Default::default()),
        ..Default::default()
    };
    settings
        .photographic
        .color_editor
        .advanced
        .push(Default::default());
    let mut fields = Vec::new();
    leaves(&recipe(&settings), String::new(), &mut fields);
    for field in fields {
        assert!(
            CONTROLS.iter().any(|control| within(&field, control.id)),
            "{field} is no control's"
        );
    }
    let defaults = recipe(&settings);
    for control in CONTROLS {
        assert!(
            defaults.pointer(control.id).is_some(),
            "{} is no field",
            control.id
        );
        assert!(
            !control.offers.is_empty(),
            "{} is offered nowhere",
            control.id
        );
    }
}

#[test]
fn ids_and_flags_are_unique_and_every_flag_is_in_help() {
    let help = help();
    let flags: Vec<_> = CONTROLS
        .iter()
        .flat_map(|control| control.flags.iter().map(|flag| flag.name))
        .collect();
    for (index, flag) in flags.iter().enumerate() {
        assert!(!flags[..index].contains(flag), "--{flag} twice");
        assert!(
            help.contains(&format!("--{flag} ")) || help.contains(&format!("--{flag},")),
            "--{flag} is not in help"
        );
    }
    for (index, control) in CONTROLS.iter().enumerate() {
        assert!(CONTROLS[..index].iter().all(|other| other.id != control.id));
    }
}

/// The engine takes the ends of each control's widest range, and flags
/// refuse anything beyond it. Each family's narrower range is checked below.
#[test]
fn ranges_match_what_the_engine_accepts() {
    for control in CONTROLS {
        let (low, high, step) = match control.widest() {
            Value::Number(low, high) | Value::Automatic(low, high) => (low, high, 0.01),
            Value::Whole(low, high) => (low as f32, high as f32, 1.),
            _ => continue,
        };
        let json = |value: f32| match control.widest() {
            Value::Whole(..) if value >= 0. => Json::from(value as u32),
            _ => Json::from(value),
        };
        let raw = |value: f32| {
            let mut recipe = recipe(&Settings {
                reconstruction: Some(Default::default()),
                ..Default::default()
            });
            *recipe.pointer_mut(control.id).unwrap() = json(value);
            read(recipe, &Settings::default())
        };
        for end in [low, high].into_iter().filter(|end| end.is_finite()) {
            raw(end).unwrap_or_else(|error| panic!("{} {end}: {error}", control.id));
            check_somewhere(control.id, &json(end)).unwrap();
        }
        for beyond in [low - step, high + step]
            .into_iter()
            .filter(|value| value.is_finite())
        {
            assert!(check_somewhere(control.id, &json(beyond)).is_err());
        }
    }
}

/// Each family's ranges are what its cameras validate: a value in range is
/// taken and passes, one beyond is skipped and its validation names it.
#[test]
fn family_ranges_are_what_validation_accepts() {
    for family in ProcessingFamily::ALL {
        let metadata = camera(family);
        let base = camera_defaults(&metadata);
        base.validate_for_camera(&metadata).unwrap();
        for control in CONTROLS {
            let Some(Value::Number(low, high)) = control.value_for(family) else {
                continue;
            };
            for end in [low, high].into_iter().filter(|end| end.is_finite()) {
                let (applied, skipped) =
                    apply(&entry(control.id, Json::from(end)), &base, &metadata.record);
                assert!(
                    skipped.is_empty(),
                    "{family:?} {} {end}: {skipped:?}",
                    control.id
                );
                applied
                    .validate_for_camera(&metadata)
                    .unwrap_or_else(|error| panic!("{family:?} {} {end}: {error}", control.id));
            }
            if high.is_finite() {
                let beyond = Json::from(high + 0.5);
                let (_, skipped) =
                    apply(&entry(control.id, beyond.clone()), &base, &metadata.record);
                assert!(matches!(skipped[0].why, Why::Invalid(_)), "{}", control.id);
                // The highest value fills an optional part the field sits in.
                let (filled, _) = apply(
                    &entry(control.id, Json::from(high)),
                    &base,
                    &metadata.record,
                );
                let mut recipe = recipe(&filled);
                *recipe.pointer_mut(control.id).unwrap() = beyond;
                let written = read(recipe, &base);
                assert!(
                    written
                        .and_then(|settings| settings.validate_for_camera(&metadata))
                        .is_err(),
                    "{family:?} {} beyond its range",
                    control.id
                );
            }
        }
    }
}

/// A family keeps controls it does not offer at its camera's defaults:
/// applying one skips it, and validation refuses a recipe that changes it.
#[test]
fn controls_a_family_does_not_offer_are_skipped_and_refused() {
    let metadata = camera(Quattro);
    let base = camera_defaults(&metadata);
    let (applied, skipped) = apply(
        &entry("/merrill_noise_method", Json::from("multiscale_rows")),
        &base,
        &metadata.record,
    );
    assert_eq!(applied, base);
    assert_eq!(skipped[0].why, Why::NotOffered);
    let mut recipe = recipe(&base);
    *recipe.pointer_mut("/merrill_noise_method").unwrap() = Json::from("multiscale_rows");
    let error = read(recipe, &base)
        .unwrap()
        .validate_for_camera(&metadata)
        .unwrap_err();
    assert!(
        error.to_string().contains("not available on Quattro"),
        "{error}"
    );
}

#[test]
fn unknown_ids_and_options_the_camera_lacks_are_skipped_with_their_reason() {
    let metadata = camera(Merrill);
    let base = camera_defaults(&metadata);
    let entries = Entries::from([
        ("/no_such_control".into(), Json::from(1)),
        ("/white_balance".into(), Json::from("Underwater")),
        ("/color_mode".into(), Json::from(AS_SHOT)),
        ("/tone/contrast".into(), Json::from(0.5)),
    ]);
    let (applied, skipped) = apply(&entries, &base, &metadata.record);
    let reasons: Vec<_> = skipped
        .iter()
        .map(|skip| (skip.id.as_str(), skip.why.clone()))
        .collect();
    assert_eq!(
        reasons,
        [
            ("/no_such_control", Why::Unknown),
            ("/white_balance", Why::CameraDoesNotOffer),
        ]
    );
    assert_eq!(applied.white_balance, base.white_balance);
    assert_eq!(applied.color_mode, AS_SHOT);
    assert_eq!(applied.tone.contrast, 0.5);
}

/// A noise value with noise controls off first fills them with the camera's
/// recorded choices. Classic turns its noise controls on and off as a whole
/// and takes none of their values alone.
#[test]
fn optional_parts_fill_with_the_familys_defaults_and_turn_off() {
    let merrill = camera(Merrill);
    let off = Settings {
        reconstruction: None,
        ..camera_defaults(&merrill)
    };
    let (chroma, _) = apply(
        &entry("/reconstruction/chroma", Json::from(1)),
        &off,
        &merrill.record,
    );
    let recorded = super::super::family(Merrill)
        .recorded_noise_controls(&merrill.record)
        .unwrap();
    assert_eq!(
        chroma.reconstruction,
        Some(crate::noise::Controls {
            chroma: 1,
            ..recorded
        })
    );

    let classic = camera(Classic);
    let off = Settings {
        reconstruction: None,
        ..camera_defaults(&classic)
    };
    let recorded = super::super::family(Classic)
        .recorded_noise_controls(&classic.record)
        .unwrap();
    let (on, _) = apply(
        &entry("/reconstruction", Json::Bool(true)),
        &off,
        &classic.record,
    );
    assert_eq!(on.reconstruction, Some(recorded));
    let (_, skipped) = apply(
        &entry("/reconstruction/chroma", Json::from(1)),
        &off,
        &classic.record,
    );
    assert_eq!(skipped[0].why, Why::NotOffered);
    let (off, _) = apply(
        &entry("/reconstruction", Json::Bool(false)),
        &on,
        &classic.record,
    );
    assert_eq!(off.reconstruction, None);
    assert_eq!(entries(&off, Classic)["/reconstruction"], Json::Bool(false));
    assert_eq!(entries(&on, Classic)["/reconstruction"], Json::Bool(true));
}

#[test]
fn transferring_equal_exposures_after_reopening_resolves_only_auto() {
    let capture = |compensation: &str| {
        let mut photo = camera(Merrill);
        photo
            .record
            .properties
            .insert("EXPCOMP".into(), compensation.into());
        photo.redescribe();
        photo
    };
    let source = capture("-1");
    let target = capture("-2");
    let reopen = |settings: &Settings, photo: &Metadata| {
        let saved = crate::sidecar::encode(settings).unwrap();
        let decoded = crate::sidecar::decode(&saved).unwrap();
        let (opened, skipped) = crate::render::RecipeDefaults::default()
            .open(Some(&decoded), &photo.record)
            .unwrap();
        assert!(skipped.is_empty(), "{skipped:?}");
        opened
    };
    for (auto, expected) in [(true, 2.), (false, 1.)] {
        let mut edited = camera_defaults(&source);
        edited.exposure = 1.;
        edited.exposure_auto = auto;
        let saved = reopen(&edited, &source);
        assert_eq!(saved.exposure_auto, auto);
        assert_eq!(saved.resolved_exposure(&source).exposure, 1.);

        let mut destination = camera_defaults(&target);
        destination.exposure_auto = !auto;
        let (applied, skipped) = apply(&entries(&saved, Merrill), &destination, &target.record);
        assert!(skipped.is_empty(), "{skipped:?}");
        let restored = reopen(&applied, &target);
        assert_eq!(restored.exposure_auto, auto);
        assert_eq!(restored.resolved_exposure(&target).exposure, expected);
    }
}

/// A family's entries, applied to its camera's defaults, give back the
/// settings they came from, render parameters aside.
#[test]
fn a_familys_entries_rebuild_its_settings() {
    for family in ProcessingFamily::ALL {
        let metadata = camera(family);
        let mut edited = camera_defaults(&metadata);
        edited.tone.contrast = 0.4;
        edited.exposure = 0.5;
        edited.sharpen_amount = Some(0.5);
        edited.parameters.output_size = Some([1200, 800]);
        let mut preview = camera_defaults(&metadata);
        preview.parameters.processing_quality = crate::render::ProcessingQuality::Speed;
        preview.parameters.preview_region = Some([16, 16, 32, 32]);
        preview.parameters.patch_storage = Some([0, 0, 80, 80]);
        let mut export = camera_defaults(&metadata);
        export.parameters.output_size = Some([600, 400]);
        export.parameters.tiff_color_space = Some(crate::render::TiffColorSpace::ProPhotoRgb);
        for base in [preview, export] {
            let (rebuilt, skipped) = apply(&entries(&edited, family), &base, &metadata.record);
            assert!(skipped.is_empty(), "{family:?}: {skipped:?}");
            assert_eq!(rebuilt.parameters, base.parameters);
            assert_eq!(
                rebuilt.photographic_recipe(),
                edited.photographic_recipe(),
                "{family:?}"
            );
        }
    }
}

#[test]
fn every_choice_and_switch_flag_reaches_its_field() {
    for control in CONTROLS {
        for flag in control.flags {
            let name = format!("--{}", flag.name);
            match (flag.form, control.widest()) {
                (Form::Value, Value::Choice(choices)) => {
                    for (spelling, saved) in choices {
                        let found = lookup(&name).unwrap();
                        assert_eq!(
                            found.entries(Some(spelling)).unwrap()[0],
                            (control.id, Json::from(*saved))
                        );
                    }
                }
                (Form::Value, Value::Switch) | (Form::OnOff(..), _) => {
                    let on = lookup(&name).unwrap();
                    let off = lookup(&format!("--no-{}", flag.name)).unwrap();
                    assert!(!on.takes_value() && off.negated);
                    assert_ne!(on.entries(None).unwrap()[0], off.entries(None).unwrap()[0]);
                }
                _ => (),
            }
        }
    }
    assert!(
        lookup("--no-contrast").is_none(),
        "only switches have an off form"
    );
    assert!(lookup("--no-such-flag").is_none());
}

/// A custom value is checked before it reaches the recipe, which would turn
/// a non-finite number into a missing value.
#[test]
fn custom_values_refuse_non_finite_numbers_and_name_their_flag() {
    for (flag, value) in [
        ("--sharpen", "inf"),
        ("--haze-color", "NaN,1,1"),
        ("--mono-mix", "1,inf,1"),
        ("--contrast", "NaN"),
    ] {
        let error = lookup(flag)
            .unwrap()
            .entries(Some(value))
            .unwrap_err()
            .to_string();
        assert!(error.starts_with(flag), "{error}");
    }
}

#[test]
fn partial_edits_keep_refused_choices_intact() {
    for (family, ev) in [(Quattro, 5.1), (Merrill, 128.), (Classic, 128.)] {
        let metadata = camera(family);
        let mut before = camera_defaults(&metadata);
        before.exposure_auto = true;
        before.exposure = 0.25;
        let edits = [
            (EXPOSURE.into(), Json::from(ev)),
            (AUTO_EXPOSURE.into(), Json::Bool(false)),
            ("/rotation".into(), serde_json::json!({"turns":1})),
            ("/crop".into(), serde_json::json!({"bounds":[0.,0.,0.,0.]})),
            ("/tone/shadows".into(), Json::from(0.25)),
        ]
        .into();
        let (updated, skipped) = apply(&edits, &before, &metadata.record);
        assert_eq!(updated.rotation, before.rotation);
        assert_eq!(updated.crop, before.crop);
        assert_eq!(updated.exposure, before.exposure);
        assert!(updated.exposure_auto);
        assert_eq!(updated.tone.shadows, 0.25);
        assert_eq!(skipped.len(), 2);
        for id in [EXPOSURE, "/crop"] {
            let skip = skipped.iter().find(|skip| skip.id == id).unwrap();
            assert_eq!(skip.value, edits[id]);
            assert!(skip.why.reported());
        }
    }
}

#[test]
fn sharpening_flags_bind_the_saved_fields_read_by_the_panel() {
    let mut edits = Entries::new();
    for (flag, value, id) in [
        ("--no-sharpening-section", None, "/sharpening_enabled"),
        ("--sharpen", Some("1.5"), "/sharpen_amount"),
        (
            "--sharpen-method",
            Some("universal"),
            "/photographic/sharpening/method",
        ),
        (
            "--universal-sharpen",
            Some("2.5"),
            "/photographic/sharpening/amount",
        ),
        (
            "--sharpen-radius",
            Some("1.25"),
            "/photographic/sharpening/radius",
        ),
        (
            "--sharpen-threshold",
            Some("0.125"),
            "/photographic/sharpening/threshold",
        ),
        (
            "--halo-suppression",
            Some("0.75"),
            "/photographic/sharpening/halo_suppression",
        ),
    ] {
        let given = lookup(flag).unwrap().entries(value).unwrap();
        assert_eq!(given[0].0, id);
        edits.insert(id.to_owned(), given[0].1.clone());
    }
    for family in ProcessingFamily::ALL {
        let metadata = camera(family);
        let (edited, skipped) = apply(&edits, &camera_defaults(&metadata), &metadata.record);
        assert!(skipped.is_empty(), "{skipped:?}");
        let saved = crate::sidecar::encode(&edited).unwrap();
        let reopened = crate::sidecar::decode(&saved).unwrap();
        assert!(!Settings::SHARPENING_ENABLED.read(&reopened));
        assert_eq!(Settings::SHARPEN_AMOUNT.read(&reopened), Some(1.5));
        let sharp = &reopened.photographic.sharpening;
        assert_eq!(
            UniversalSharpening::METHOD.read(sharp),
            crate::render::PhotographicMethod::Universal
        );
        assert_eq!(UniversalSharpening::AMOUNT.read(sharp), 2.5);
        assert_eq!(UniversalSharpening::RADIUS.read(sharp), 1.25);
        assert_eq!(UniversalSharpening::THRESHOLD.read(sharp), 0.125);
        assert_eq!(UniversalSharpening::HALO_SUPPRESSION.read(sharp), 0.75);
    }
}

#[test]
fn universal_sharpening_keeps_the_saved_ranges_on_every_family() {
    for family in ProcessingFamily::ALL {
        for (field, expected) in [
            ("amount", [0., 4.]),
            ("radius", [0.3, 4.]),
            ("threshold", [0., 0.2]),
            ("halo_suppression", [0., 1.]),
        ] {
            let id = format!("/photographic/sharpening/{field}");
            assert_eq!(number_range(family, &id), Some(expected), "{family:?} {id}");
        }
    }
}
