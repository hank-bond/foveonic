//! The step from the `ui.preferences` entry in eframe's `app.ron` to the unversioned settings file: it brings presets and family defaults, and removes the cache folder this format's releases left.

use serde_json::Value;

/// The eframe storage key that held all application settings.
const STORAGE_KEY: &str = "ui.preferences";
/// The disk cache folder in the temporary directory, decoded samples included.
const CACHE_FOLDER: &str = "foveonic-decoded-v1";

pub(super) static STEP: super::Step = super::Step {
    label: "Presets and family defaults from Foveonic 0.9",
    find: |storage, _| storage.and_then(read),
    bring,
    remove: |storage, _| {
        if let Some(storage) = storage {
            // Written straight away, so the entry stays removed even when the
            // app does not quit normally.
            storage.remove_string(STORAGE_KEY);
            storage.flush();
        }
    },
    // 0.10 renamed the cache folder, leaving the old one behind.
    clean_up: Some(|temporary| {
        let _ = std::fs::remove_dir_all(temporary.join(CACHE_FOLDER));
    }),
    // The entry with nine presets for three families, a whole-editor family
    // default for Merrill and Saturation family defaults for the others. Their
    // recipes are the camera's for real photographs with Exposure 0.7,
    // Saturation 0.3 and Tone on. 0.9.1 saved them through its own preset
    // code, then read and saved its `app.ron` on quitting. The format stayed
    // the same through 0.9.3, the last release that saved it.
    #[cfg(test)]
    fixture: include_str!("fixtures/unversioned-app.ron"),
    #[cfg(test)]
    place: |file, storage, _| {
        let entries: std::collections::HashMap<String, String> = ron::from_str(file).unwrap();
        for (key, value) in entries {
            storage.set_string(&key, value);
        }
    },
    // The library becomes the settings' editor.
    #[cfg(test)]
    changes: || {
        vec![super::arrival_tests::Change::Moved {
            from: "",
            to: "/editor",
        }]
    },
};

/// The part of the settings this step brings over.
#[derive(serde::Deserialize)]
struct Settings {
    /// The library as JSON text, in the representation photo sidecars used.
    editor: String,
}

/// The presets and family defaults, when there are any.
fn read(storage: &dyn eframe::Storage) -> Option<Value> {
    let settings: Settings = eframe::get_value(storage, STORAGE_KEY)?;
    let library = serde_json::from_str(&settings.editor)
        .inspect_err(|error| {
            foveonic::support::report_error(
                "migrations.unversioned_app_ron",
                error,
                Default::default(),
            );
        })
        .ok()?;
    super::has_library(&library).then_some(library)
}

/// The unversioned settings file's contents with `library` added to `settings`.
fn bring(library: Option<Value>, settings: Option<Value>) -> Option<Value> {
    let Some(library) = library else {
        return settings;
    };
    let mut settings = settings.unwrap_or(Value::Null);
    let editor = super::object(&mut settings)
        .entry("editor")
        .or_insert(Value::Null);
    super::merge_library(editor, library);
    Some(settings)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_cache_folder_it_left_is_removed() {
        let temporary = tempfile::tempdir().unwrap();
        let folder = temporary.path().join(super::CACHE_FOLDER).join("boot");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("photo.decode"), [0; 16]).unwrap();
        (super::STEP.clean_up.unwrap())(temporary.path());
        assert!(!temporary.path().join(super::CACHE_FOLDER).exists());
        assert!(temporary.path().exists(), "only the cache folder goes");
    }

    #[test]
    fn an_entry_without_presets_or_family_defaults_is_not_offered() {
        let found = |library: serde_json::Value| {
            let mut storage = crate::migrations::tests::Storage::default();
            // Written as eframe writes the entry: a RON struct, not a map.
            let entry = format!("(editor:{:?})", library.to_string());
            eframe::Storage::set_string(&mut storage, super::STORAGE_KEY, entry);
            (super::STEP.find)(Some(&storage), None)
        };
        assert!(found(serde_json::json!({"presets": [], "defaults": {"families": {}}})).is_none());
        assert!(found(serde_json::json!({"presets": [{"name": "Kept"}]})).is_some());
        assert!(found(serde_json::json!({"defaults": {"families": {"Merrill": {}}}})).is_some());
    }
}
