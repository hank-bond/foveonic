//! Moves partial edits into Noise and Detail and replaces Corrections in the saved panel order.

use serde_json::Value;

const FILE: &str = "settings.v2.json";
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub(super) static STEP: super::Step = super::Step {
    label: "Settings from settings.v2.json",
    find: |_, directory| {
        super::read_settings(
            &directory?.join(FILE),
            MAX_BYTES,
            "migrations.settings_v2_json",
        )
    },
    bring,
    remove: |_, directory| {
        super::remove_settings(directory, FILE, "migrations.remove_settings_v2_json")
    },
    clean_up: None,
    #[cfg(test)]
    fixture: include_str!("fixtures/settings-v2.json"),
    #[cfg(test)]
    place: |file, _, directory| std::fs::write(directory.join(FILE), file).unwrap(),
    #[cfg(test)]
    changes: || {
        use super::arrival_tests::Change::Rebuilt;
        vec![
            Rebuilt {
                path: "/editor",
                by: library,
            },
            Rebuilt {
                path: "/editing_sections",
                by: sections,
            },
        ]
    },
};

fn bring(settings: Option<Value>, current: Option<Value>) -> Option<Value> {
    let Some(mut settings) = settings else {
        return current;
    };
    if let Some(editor) = settings.get_mut("editor") {
        *editor = library(editor.take());
    }
    if let Some(order) = settings.get_mut("editing_sections") {
        *order = sections(order.take());
    }
    super::merge_settings(settings, current)
}

fn library(mut editor: Value) -> Value {
    if let Some(Value::Object(defaults)) = editor.get_mut("defaults") {
        for (family, entries) in defaults {
            if let Value::Object(entries) = entries {
                foveonic::sidecar::convert_v1_entries(entries, Some(family));
            }
        }
    }
    if let Some(Value::Array(presets)) = editor.get_mut("presets") {
        for preset in presets {
            if let Some(Value::Object(entries)) = preset.get_mut("entries") {
                foveonic::sidecar::convert_v1_entries(entries, None);
            }
        }
    }
    editor
}

fn sections(mut order: Value) -> Value {
    if let Some(names) = order.as_array_mut() {
        if let Some(index) = names.iter().position(|name| name == "Corrections") {
            names.splice(
                index..=index,
                [Value::from("Dehaze"), Value::from("HighlightRecovery")],
            );
        }
    }
    order
}

#[cfg(test)]
#[path = "settings_v2_json_test.rs"]
mod tests;
