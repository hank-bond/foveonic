//! The step from `settings.v1.json`, whose presets and family defaults held whole recipes, to `settings.v2.json`, where they hold control entries.

use serde_json::{Map, Value};
use std::path::Path;

const FILE: &str = "settings.v1.json";
/// The largest file this format allowed, kept here so the step stays as written.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// Each control a preset or default could hold in this format, by its place
/// in the saved recipe, with the families that offered it: M Merrill, Q
/// Quattro and C Classic. Classic turned its noise controls on and off as a
/// whole, which `/reconstruction` holds as a switch. Crop and rotation sat
/// in no preset or default.
const CONTROLS: &[(&str, &str)] = &[
    ("/white_balance", "MQC"),
    ("/color_mode", "MQC"),
    ("/rendering", "MQC"),
    ("/monochrome/mix", "MQ"),
    ("/monochrome/noise", "MQ"),
    ("/monochrome/banding", "M"),
    ("/monochrome_smoothness", "Q"),
    // Quattro offered it without ever reading it.
    ("/monochrome/detail_enabled", "M"),
    ("/monochrome/texture/fine", "M"),
    ("/monochrome/texture/coarse", "M"),
    ("/monochrome/texture/fine_size", "M"),
    ("/monochrome/texture/coarse_size", "M"),
    ("/exposure", "MQC"),
    ("/exposure_auto", "MQC"),
    ("/exposure_auto_compensation", "MQC"),
    ("/photographic/tone_method", "MQC"),
    ("/photographic/base_response", "MQC"),
    ("/tone/contrast", "MQC"),
    ("/tone/shadows", "MQC"),
    ("/tone/highlights", "MQC"),
    ("/tonal_ranges/blacks", "MQC"),
    ("/tonal_ranges/shadows", "MQC"),
    ("/tonal_ranges/highlights", "MQC"),
    ("/tonal_ranges/whites", "MQC"),
    ("/photographic/brightness", "MQC"),
    ("/photographic/local_contrast", "MQC"),
    ("/dehaze/amount", "MQC"),
    ("/dehaze/shadow", "MQC"),
    ("/white_balance_bias/warmth", "MQC"),
    ("/white_balance_bias/tint", "MQC"),
    ("/white_balance_bias/neutral", "MQC"),
    ("/saturation", "MQC"),
    ("/photographic/saturation_method", "MQC"),
    ("/photographic/perceptual/saturation", "MQC"),
    ("/photographic/perceptual/contrast", "MQC"),
    ("/photographic/perceptual/bands/0/saturation", "MQC"),
    ("/photographic/perceptual/bands/1/saturation", "MQC"),
    ("/photographic/perceptual/bands/2/saturation", "MQC"),
    ("/prevent_color_clipping", "MQC"),
    ("/photographic/color_editor/bands", "MQC"),
    ("/photographic/color_editor/master", "MQC"),
    ("/photographic/color_editor/advanced", "MQC"),
    ("/photographic/sharpening/method", "MQC"),
    ("/photographic/sharpening/amount", "MQC"),
    ("/photographic/sharpening/radius", "MQC"),
    ("/photographic/sharpening/threshold", "MQC"),
    ("/photographic/sharpening/halo_suppression", "MQC"),
    ("/sharpen_amount", "MQC"),
    ("/tone_enabled", "MQC"),
    ("/saturation_enabled", "MQC"),
    ("/color_editor_enabled", "MQC"),
    ("/sharpening_enabled", "MQC"),
    ("/corrections_enabled", "MQC"),
    ("/repair", "MC"),
    ("/despeckle", "MC"),
    ("/merrill_speckles/method", "M"),
    ("/merrill_speckles/threshold", "M"),
    ("/merrill_speckles/size", "M"),
    ("/neutralize_shadows/strength", "M"),
    ("/neutralize_shadows/shadow_ev", "M"),
    ("/neutralize_shadows/color_tolerance", "M"),
    ("/neutralize_shadows/hue_width", "M"),
    ("/highlight_restoration", "MC"),
    ("/highlight_threshold_ev", "M"),
    ("/highlight_mode", "M"),
    ("/color_field/approach", "M"),
    ("/color_field/selectivity", "M"),
    ("/highlight_amount", "Q"),
    ("/row_correction", "M"),
    ("/color_dq_gain", "M"),
    ("/reconstruction", "C"),
    ("/reconstruction/noise_enabled", "MQ"),
    ("/reconstruction/detail_enabled", "MQ"),
    ("/reconstruction/chroma", "MQ"),
    ("/reconstruction/luminance", "MQ"),
    ("/reconstruction/banding", "M"),
    ("/reconstruction/detail", "Q"),
    ("/reconstruction/texture/fine", "M"),
    ("/reconstruction/texture/coarse", "M"),
    ("/reconstruction/texture/fine_size", "M"),
    ("/reconstruction/texture/coarse_size", "M"),
    ("/merrill_noise_method", "M"),
    ("/merrill_banding/enabled", "M"),
    ("/merrill_banding/method", "M"),
    ("/merrill_banding/rows", "M"),
    ("/merrill_banding/columns", "M"),
];

/// The editor section of a control for a family in this format, by the
/// section's saved name. Merrill kept despeckle and row correction with
/// noise, and its detail restoration in a section of its own.
fn section(id: &str, family: &str) -> Option<&'static str> {
    let under = |prefix: &str| {
        id.strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let merrill = family == "Merrill";
    let any = |prefixes: &[&str]| prefixes.iter().any(|prefix| under(prefix));
    Some(if any(&["/white_balance", "/white_balance_bias"]) {
        "WhiteBalance"
    } else if under("/monochrome/mix") {
        "Mix"
    } else if any(&[
        "/tone_enabled",
        "/exposure",
        "/exposure_auto",
        "/exposure_auto_compensation",
        "/tone",
        "/tonal_ranges",
        "/photographic/tone_method",
        "/photographic/base_response",
        "/photographic/brightness",
        "/photographic/local_contrast",
    ]) {
        "Tone"
    } else if any(&[
        "/saturation_enabled",
        "/saturation",
        "/photographic/saturation_method",
        "/photographic/perceptual",
    ]) {
        "Saturation"
    } else if any(&["/color_editor_enabled", "/photographic/color_editor"]) {
        "ColorEditor"
    } else if any(&[
        "/sharpening_enabled",
        "/sharpen_amount",
        "/photographic/sharpening",
    ]) {
        "Sharpening"
    } else if any(&["/despeckle", "/row_correction"]) {
        if merrill {
            "Noise"
        } else {
            "Corrections"
        }
    } else if any(&[
        "/corrections_enabled",
        "/dehaze",
        "/repair",
        "/highlight_restoration",
        "/highlight_amount",
        "/highlight_threshold_ev",
        "/highlight_mode",
        "/color_field",
    ]) {
        "Corrections"
    } else if under("/reconstruction/detail_enabled") {
        if merrill {
            "Detail"
        } else {
            "Noise"
        }
    } else if any(&[
        "/reconstruction/texture",
        "/monochrome/detail_enabled",
        "/monochrome/texture",
    ]) {
        "Detail"
    } else if any(&[
        "/reconstruction",
        "/merrill_noise_method",
        "/merrill_banding",
        "/merrill_speckles",
        "/neutralize_shadows",
        "/color_dq_gain",
        "/monochrome/noise",
        "/monochrome/banding",
        "/monochrome_smoothness",
    ]) {
        "Noise"
    } else {
        return None;
    })
}

pub(super) static STEP: super::Step = super::Step {
    label: "Settings from Foveonic 0.11.1",
    find: |_, directory| directory.and_then(read),
    bring,
    // On its own thread, since the call comes from a click.
    remove: |_, directory| {
        let Some(file) = directory.map(|directory| directory.join(FILE)) else {
            return;
        };
        foveonic::platform::thread::spawn(move || {
            if let Err(error) = foveonic::json_file::remove(&file) {
                foveonic::support::report_error(
                    "migrations.remove_settings_v1_json",
                    &error,
                    Default::default(),
                );
            }
        });
    },
    clean_up: None,
    // The owner's own `settings.v1.json`, with its last folder replaced. It
    // was last written by a build of main before `settings.v2.json`, still
    // in this format, not by 0.11.1. It has no presets and a Tone family
    // default for Merrill. Its tests cover presets with the library 0.11.1
    // brought over from `unversioned-settings.json` unchanged.
    #[cfg(test)]
    fixture: include_str!("fixtures/settings-v1.json"),
    #[cfg(test)]
    place: |file, _, directory| std::fs::write(directory.join(FILE), file).unwrap(),
    #[cfg(test)]
    changes,
};

fn read(directory: &Path) -> Option<Value> {
    foveonic::json_file::load::<Value>(&directory.join(FILE), MAX_BYTES)
        .inspect_err(|error| {
            foveonic::support::report_error(
                "migrations.settings_v1_json",
                error.as_ref(),
                Default::default(),
            );
        })
        .ok()
        .flatten()
        .filter(Value::is_object)
}

/// The current settings with `settings` brought into `current`, or `settings`
/// alone while there are no current settings. Presets go by name and family
/// defaults by family, and what `current` holds wins.
fn bring(settings: Option<Value>, current: Option<Value>) -> Option<Value> {
    let Some(mut settings) = settings else {
        return current;
    };
    if let Some(editor) = settings.get_mut("editor") {
        *editor = library(editor.take());
    }
    let Some(mut current) = current else {
        return Some(settings);
    };
    let kept = super::object(&mut current);
    for (key, value) in super::object(&mut settings) {
        match key.as_str() {
            "editor" => merge(kept.entry(key.clone()).or_insert(Value::Null), value.take()),
            _ => {
                kept.entry(key.clone()).or_insert_with(|| value.take());
            }
        }
    }
    Some(current)
}

/// The entries `recipe` holds for the controls `family` offered within
/// `scope`, as this format saved a scope: `"All"` or `{"Tool": section}`.
/// The whole editor held every control but crop and rotation. None for a
/// family this format did not have.
fn entries(recipe: &Value, family: &str, scope: &Value) -> Option<Map<String, Value>> {
    let letter = match family {
        "Merrill" => 'M',
        "Quattro" => 'Q',
        "Classic" => 'C',
        _ => return None,
    };
    let tool = scope.get("Tool").and_then(Value::as_str);
    let entries = CONTROLS
        .iter()
        .filter(|(id, families)| {
            families.contains(letter) && tool.is_none_or(|tool| section(id, family) == Some(tool))
        })
        .filter_map(|(id, _)| {
            let value = recipe.pointer(id)?;
            // Classic held its noise controls as present or not.
            let value = if *id == "/reconstruction" {
                Value::Bool(!value.is_null())
            } else {
                value.clone()
            };
            Some(((*id).to_owned(), value))
        })
        .collect();
    Some(entries)
}

/// This format's library with each preset and family default as entries.
/// Presets of one name and scope from several families become one preset
/// where their entries agree. One whose scope or entries differ from the
/// first preset of its name keeps its own, under its name with its family
/// and scope. A preset saved without a scope covered the whole editor.
fn library(library: Value) -> Value {
    let mut presets: Vec<(String, &str, Map<String, Value>)> = Vec::new();
    for preset in library
        .get("presets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(name), Some(family), Some(recipe)) = (
            preset.get("name").and_then(Value::as_str),
            preset.get("family").and_then(Value::as_str),
            preset.get("settings"),
        ) else {
            continue;
        };
        let scope = preset.get("scope").unwrap_or(&Value::Null);
        let Some(entries) = entries(recipe, family, scope) else {
            continue;
        };
        let section = scope.get("Tool").and_then(Value::as_str).unwrap_or("All");
        let agrees = |held_section: &str, held: &Map<String, Value>| {
            held_section == section
                && entries
                    .iter()
                    .all(|(id, value)| held.get(id).is_none_or(|held| held == value))
        };
        match presets.iter_mut().find(|(held, ..)| held == name) {
            Some((_, held_section, held)) if agrees(held_section, held) => held.extend(entries),
            Some(_) => presets.push((format!("{name} ({family} {section})"), section, entries)),
            None => presets.push((name.to_owned(), section, entries)),
        }
    }
    let mut defaults = Map::new();
    let families = library
        .pointer("/defaults/families")
        .and_then(Value::as_object);
    for (family, recipe) in families.into_iter().flatten() {
        let mut held = Map::new();
        if let Some(all) = recipe.get("all").filter(|all| !all.is_null()) {
            held.extend(entries(all, family, &Value::from("All")).unwrap_or_default());
        }
        for (section, tool) in recipe
            .get("tools")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            held.extend(
                entries(tool, family, &serde_json::json!({"Tool": section})).unwrap_or_default(),
            );
        }
        if !held.is_empty() {
            defaults.insert(family.clone(), Value::Object(held));
        }
    }
    let presets = presets
        .into_iter()
        .map(|(name, _, entries)| serde_json::json!({"name": name, "entries": entries}))
        .collect();
    serde_json::json!({"presets": Value::Array(presets), "defaults": defaults})
}

/// Add the presets and family defaults of `from` that `into` lacks, by
/// preset name and by family.
fn merge(into: &mut Value, from: Value) {
    let into = super::object(into);
    if let Some(Value::Array(presets)) = from.get("presets") {
        let kept = into.entry("presets").or_insert(Value::Null);
        if !kept.is_array() {
            *kept = Value::Array(Vec::new());
        }
        let kept = kept.as_array_mut().expect("made an array above");
        for preset in presets {
            if !kept
                .iter()
                .any(|kept| kept.get("name") == preset.get("name"))
            {
                kept.push(preset.clone());
            }
        }
    }
    if let Some(Value::Object(families)) = from.get("defaults") {
        let kept = super::object(into.entry("defaults").or_insert(Value::Null));
        for (family, entries) in families {
            kept.entry(family).or_insert_with(|| entries.clone());
        }
    }
}

/// Every library becomes one of entries. Its own tests check how.
#[cfg(test)]
fn changes() -> Vec<super::arrival_tests::Change> {
    vec![super::arrival_tests::Change::Rebuilt {
        path: "/editor",
        by: library,
    }]
}

#[cfg(test)]
#[path = "settings_v1_json_test.rs"]
mod tests;
