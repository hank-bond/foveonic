//! Unifies the highlight threshold in presets and family defaults.

use serde_json::Value;

const FILE: &str = "settings.v3.json";
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub(super) static STEP: super::Step = super::Step {
    label: "Settings from settings.v3.json",
    find: |_, directory| {
        super::read_settings(
            &directory?.join(FILE),
            MAX_BYTES,
            "migrations.settings_v3_json",
        )
    },
    bring,
    remove: |_, directory| {
        super::remove_settings(directory, FILE, "migrations.remove_settings_v3_json")
    },
    clean_up: None,
    #[cfg(test)]
    fixture: include_str!("fixtures/settings-v3.json"),
    #[cfg(test)]
    place: |file, _, directory| std::fs::write(directory.join(FILE), file).unwrap(),
    #[cfg(test)]
    changes: || {
        use super::arrival_tests::Change::Rebuilt;
        vec![Rebuilt {
            path: "/editor",
            by: |mut editor| {
                library(&mut editor, None, &[]);
                editor
            },
        }]
    },
};

fn bring(settings: Option<Value>, current: Option<Value>) -> Option<Value> {
    let Some(mut settings) = settings else {
        return current;
    };
    if let Some(editor) = settings.get_mut("editor") {
        let mut editor = editor.take();
        let preview = settings.pointer_mut("/finder_preview/recipes/Quattro/Preset");
        let kept = current
            .as_ref()
            .and_then(|v| v["editor"]["presets"].as_array())
            .map_or(&[][..], Vec::as_slice);
        library(&mut editor, preview, kept);
        settings["editor"] = editor;
    }
    super::merge_settings(settings, current)
}

fn library(editor: &mut Value, mut preview: Option<&mut Value>, kept: &[Value]) {
    if let Some(Value::Object(defaults)) = editor.get_mut("defaults") {
        for (family, entries) in defaults {
            if let Value::Object(entries) = entries {
                foveonic::sidecar::convert_v2_entries(entries, Some(family));
            }
        }
    }
    let Some(Value::Array(presets)) = editor.get_mut("presets") else {
        return;
    };
    // Newer presets win by name. A superseded preset must not create
    // another copy each time the earlier settings are imported.
    presets.retain(|p| !kept.iter().any(|k| k["name"] == p["name"]));
    let mut names: std::collections::HashSet<_> = presets
        .iter()
        .chain(kept)
        .filter_map(|p| p["name"].as_str().map(str::to_owned))
        .collect();
    let mut copies = Vec::new();
    for preset in presets.iter_mut() {
        let Some(Value::Object(entries)) = preset.get_mut("entries") else {
            continue;
        };
        let Some(quattro) = foveonic::sidecar::convert_v2_entries(entries, None) else {
            continue;
        };
        let Some(name) = preset["name"].as_str() else {
            continue;
        };
        let mut copy = format!("{name} (Quattro)");
        let mut n = 2;
        while !names.insert(copy.clone()) {
            copy = format!("{name} (Quattro {n})");
            n += 1;
        }
        if let Some(selected) = preview.as_deref_mut() {
            if *selected == name {
                *selected = Value::from(copy.clone());
            }
        }
        copies.push(serde_json::json!({"name":copy, "entries":quattro}));
    }
    presets.extend(copies);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_equivalent_pair_of_manual_thresholds_stays_one_preset() {
        let old = serde_json::json!({"editor":{"presets":[{
            "name":"Soft", "entries":{"/highlight_threshold_ev":-1.6,"/highlight_amount":0.1}
        }]}});
        let saved = bring(Some(old), None).unwrap();
        assert_eq!(saved["editor"]["presets"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn importing_again_preserves_newer_presets_and_adds_no_more_copies() {
        use serde_json::json;
        let old = json!({"editor":{"presets":[{
            "name":"Soft", "entries":{"/highlight_threshold_ev":1.,"/highlight_amount":0.4}
        }]}});
        let kept = json!({"name":"Soft (Quattro)", "entries":{"/exposure":1.}});
        let current = json!({"editor":{"presets":[kept]}});
        let saved = bring(Some(old.clone()), Some(current)).unwrap();
        assert_eq!(
            saved["editor"]["presets"],
            json!([
                kept,
                {"name":"Soft","entries":{"/highlight_threshold":0.75}},
                {"name":"Soft (Quattro 2)","entries":{"/highlight_threshold":0.4}}
            ])
        );
        assert_eq!(bring(Some(old), Some(saved.clone())).unwrap(), saved);
    }

    #[test]
    fn default_and_preset_thresholds_migrate_with_their_own_scale() {
        let original: Value = serde_json::from_str(STEP.fixture).unwrap();
        let saved = bring(Some(original.clone()), None).unwrap();
        let mut expected = original;
        for (entries, old, value) in [
            ("/editor/defaults/Merrill", "/highlight_threshold_ev", 0.25),
            ("/editor/defaults/Quattro", "/highlight_amount", 0.4),
            ("/editor/presets/0/entries", "/highlight_threshold_ev", 0.75),
        ] {
            let map = expected
                .pointer_mut(entries)
                .unwrap()
                .as_object_mut()
                .unwrap();
            assert!(map.remove(old).is_some());
            map.insert("/highlight_threshold".into(), Value::from(value));
        }
        assert_eq!(saved, expected);
    }

    #[test]
    fn only_conflicting_thresholds_split_and_finder_keeps_each_cameras_choice() {
        use serde_json::json;
        for (amount, split) in [
            (json!(0.4), true),
            (Value::Null, true),
            (json!(0.75), false),
        ] {
            let mut original: Value = serde_json::from_str(STEP.fixture).unwrap();
            let presets = &mut original["editor"]["presets"];
            let count = presets.as_array().unwrap().len();
            presets[0]["entries"]["/highlight_amount"] = amount.clone();
            let existing = presets[1].clone();
            let saved = bring(Some(original), None).unwrap();
            let presets = &saved["editor"]["presets"];
            assert_eq!(
                presets.as_array().unwrap().len(),
                count + usize::from(split)
            );
            assert_eq!(presets[1], existing);
            assert_eq!(presets[0]["name"], "Soft");
            assert_eq!(presets[0]["entries"]["/highlight_threshold"], 0.75);
            let recipes = &saved["finder_preview"]["recipes"];
            assert_eq!(recipes["Merrill"]["Preset"], "Soft");
            assert_eq!(
                recipes["Quattro"]["Preset"],
                if split { "Soft (Quattro 2)" } else { "Soft" }
            );
            if split {
                let mut expected = presets[0].clone();
                expected["name"] = json!("Soft (Quattro 2)");
                expected["entries"]["/highlight_threshold"] = amount;
                assert_eq!(presets[count], expected);
            }
        }
    }
}
