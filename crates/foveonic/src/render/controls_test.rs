//! Checks that the control table agrees with the engine's own value checks.

use super::*;

fn applied(control: &Control, negated: bool, value: Option<&str>) -> Result<Settings> {
    let mut settings = Settings::default();
    control.apply(&mut settings, negated, value, Default::default())?;
    settings.validate_values()?;
    Ok(settings)
}

#[test]
fn flags_are_unique_and_every_one_is_in_help() {
    let help = help();
    for (index, control) in CONTROLS.iter().enumerate() {
        assert!(
            CONTROLS[..index]
                .iter()
                .all(|other| other.flag != control.flag),
            "--{} twice",
            control.flag
        );
        assert!(
            help.contains(&format!("--{} ", control.flag))
                || help.contains(&format!("--{},", control.flag))
        );
    }
}

/// The table's ranges are the engine's: their ends pass the engine's checks
/// and anything beyond them is refused.
#[test]
fn ranges_match_what_the_engine_accepts() {
    for control in CONTROLS {
        let (low, high) = match control.value {
            Value::Number(low, high) | Value::NumberOrAuto(low, high) => (low, high),
            Value::Whole(low, high) => (low as f32, high as f32),
            _ => continue,
        };
        let step = if matches!(control.value, Value::Whole(..)) {
            1.
        } else {
            0.01
        };
        for end in [low, high].into_iter().filter(|end| end.is_finite()) {
            applied(control, false, Some(&end.to_string()))
                .unwrap_or_else(|error| panic!("--{} {end}: {error}", control.flag));
        }
        for beyond in [low - step, high + step]
            .into_iter()
            .filter(|value| value.is_finite())
        {
            assert!(
                applied(control, false, Some(&beyond.to_string())).is_err(),
                "--{} {beyond}",
                control.flag
            );
        }
        assert!(
            applied(control, false, Some("NaN")).is_err(),
            "--{} NaN",
            control.flag
        );
    }
}

#[test]
fn every_choice_switch_and_pointer_reaches_its_field() {
    let defaults = serde_json::to_value(Settings::default()).unwrap();
    for control in CONTROLS {
        match control.value {
            Value::Choice(choices) => {
                for (spelling, saved) in choices {
                    let settings = applied(control, false, Some(spelling)).unwrap();
                    let recipe = serde_json::to_value(settings).unwrap();
                    assert_eq!(
                        recipe.pointer(control.pointer).unwrap(),
                        saved,
                        "--{}",
                        control.flag
                    );
                }
            }
            Value::Switch => {
                for negated in [false, true] {
                    let settings = applied(control, negated, None).unwrap();
                    let recipe = serde_json::to_value(settings).unwrap();
                    assert_eq!(
                        recipe.pointer(control.pointer).unwrap(),
                        &Json::Bool(!negated)
                    );
                }
            }
            _ => (),
        }
        if !control.pointer.is_empty() && !control.fills_reconstruction {
            assert!(
                defaults.pointer(control.pointer).is_some(),
                "--{} names {}",
                control.flag,
                control.pointer
            );
        }
    }
}

#[test]
fn optional_parts_turn_on_with_family_defaults_and_off() {
    let reconstruction = lookup("--reconstruction").unwrap().control;
    let defaults = crate::noise::Controls {
        chroma: 3,
        ..Default::default()
    };
    let mut settings = Settings::default();
    reconstruction
        .apply(&mut settings, false, None, defaults)
        .unwrap();
    assert_eq!(settings.reconstruction, Some(defaults));
    let chroma = lookup("--chroma-noise").unwrap().control;
    chroma
        .apply(&mut settings, false, Some("1"), defaults)
        .unwrap();
    assert_eq!(settings.reconstruction.unwrap().chroma, 1);
    let off = lookup("--no-reconstruction").unwrap();
    assert!(off.negated && !off.takes_value());
    off.control
        .apply(&mut settings, true, None, defaults)
        .unwrap();
    assert_eq!(settings.reconstruction, None);
    assert!(
        lookup("--no-contrast").is_none(),
        "only switches have an off form"
    );
    assert!(lookup("--no-such-flag").is_none());
}

/// A Combined value is checked before the recipe write, which would turn a
/// non-finite number into a missing value.
#[test]
fn combined_values_refuse_non_finite_numbers_and_name_their_flag() {
    for (flag, value) in [
        ("--sharpen", "inf"),
        ("--haze-color", "NaN,1,1"),
        ("--mono-mix", "1,inf,1"),
        ("--adaptive-black-limit", "NaN"),
    ] {
        let error = applied(lookup(flag).unwrap().control, false, Some(value))
            .unwrap_err()
            .to_string();
        assert!(error.starts_with(flag), "{error}");
    }
}

#[test]
fn a_combined_control_also_sets_its_listed_fields() {
    let settings = applied(lookup("--mono-mix").unwrap().control, false, Some("1,1,2")).unwrap();
    assert_eq!(settings.rendering, crate::render::Rendering::Monochrome);
}

#[test]
fn render_parameters_survive_a_recipe_write() {
    let mut settings = Settings::default();
    lookup("--size")
        .unwrap()
        .control
        .apply(&mut settings, false, Some("600x400"), Default::default())
        .unwrap();
    lookup("--contrast")
        .unwrap()
        .control
        .apply(&mut settings, false, Some("0.5"), Default::default())
        .unwrap();
    assert_eq!(settings.parameters.output_size, Some([600, 400]));
    assert_eq!(settings.tone.contrast, 0.5);
}
