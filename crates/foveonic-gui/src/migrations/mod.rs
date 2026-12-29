//! Brings what earlier versions saved into the current settings format, so the code that reads settings knows only the current one.
//!
//! Each module is one step, named for a format the app no longer reads,
//! which it finds by file name and location alone. A step works on JSON, never
//! on today's types, so it stays as written when those types change. From the
//! oldest format found, each step hands its result to the next, so settings
//! from any earlier version arrive in the current format. Tests check that
//! each step's fixture arrives unchanged apart from what the steps declare.
//! When a change to the saved settings would break that, add a step.
//!
//! A step merges what it brings into what the newer format already holds.
//! What the newer format holds wins, so bringing settings over twice, or
//! after changing settings, adds only what is missing.

mod offer;
mod settings_v1_json;
mod settings_v2_json;
mod settings_v3_json;
mod unversioned_app_ron;
mod unversioned_settings_json;

pub use offer::{Choice, Offer};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod arrival_tests;
#[cfg(test)]
mod tests;

/// One format the app no longer reads, with everything about it. Adding a
/// format adds a module with one of these and its place in `STEPS`.
struct Step {
    /// What the startup question and Settings call what was found.
    label: &'static str,
    /// What was saved in this format, from eframe's storage or the
    /// application's storage folder, when it reads and holds something to bring.
    find: fn(Option<&dyn eframe::Storage>, Option<&Path>) -> Option<Value>,
    /// The next format's settings, `newer`, with `found` brought into them.
    /// What `newer` holds wins.
    bring: fn(found: Option<Value>, newer: Option<Value>) -> Option<Value>,
    /// Deletes what `find` read.
    remove: fn(Option<&mut (dyn eframe::Storage + 'static)>, Option<&Path>),
    /// Removes what this format's releases left that holds nothing of the
    /// person's, in the temporary directory.
    clean_up: Option<fn(temporary: &Path)>,
    /// A file saved in this format by a real release's own code.
    #[cfg(test)]
    fixture: &'static str,
    /// Puts `fixture` where `find` looks.
    #[cfg(test)]
    place: fn(file: &str, storage: &mut dyn eframe::Storage, directory: &Path),
    /// What this step changes on purpose in what it brings.
    #[cfg(test)]
    changes: fn() -> Vec<arrival_tests::Change>,
}

/// Every format the app no longer reads, oldest first. Each step brings its
/// format into the next one's, and the last into the current settings.
static STEPS: [&Step; 5] = [
    &unversioned_app_ron::STEP,
    &unversioned_settings_json::STEP,
    &settings_v1_json::STEP,
    &settings_v2_json::STEP,
    &settings_v3_json::STEP,
];

/// Settings an earlier format holds, found when the app started.
#[derive(Clone, Copy)]
pub struct Source(&'static Step);
impl Source {
    pub fn label(self) -> &'static str {
        self.0.label
    }
}
impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}
impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.label)
    }
}

/// What earlier formats hold, read once when the app starts.
#[derive(Default)]
pub struct Earlier {
    /// Oldest first, as in `STEPS`.
    found: Vec<(Source, Value)>,
    directory: Option<PathBuf>,
}
impl Earlier {
    /// `storage` is eframe's, and `directory` the application's storage folder.
    pub fn find(storage: Option<&dyn eframe::Storage>, directory: Option<&Path>) -> Self {
        Self {
            found: STEPS
                .iter()
                .filter_map(|step| Some((Source(step), (step.find)(storage, directory)?)))
                .collect(),
            directory: directory.map(Path::to_path_buf),
        }
    }
    pub fn sources(&self) -> Vec<Source> {
        self.found.iter().map(|(source, _)| *source).collect()
    }
    /// Settings in the current format with `chosen` brought into `current`,
    /// the settings as they are now. `current` is `None` until settings in the
    /// current format exist, so nothing of the person's is there to keep.
    /// Bringing nothing returns `current`.
    pub fn bring_over(&self, chosen: &[Source], current: Option<Value>) -> Option<Value> {
        let found = |step: &'static Step| {
            self.found
                .iter()
                .find(|(found, _)| *found == Source(step) && chosen.contains(found))
                .map(|(_, value)| value.clone())
        };
        // What each step brings its own into: the next format's settings, and
        // after the last format, the current ones.
        let mut newer = STEPS[1..].iter().map(|step| found(step)).chain([current]);
        STEPS.iter().fold(found(STEPS[0]), |brought, step| {
            (step.bring)(brought, newer.next().flatten())
        })
    }
    /// Forget `source` and delete what it was read from. `storage` is eframe's.
    pub fn remove(
        &mut self,
        source: Source,
        storage: Option<&mut (dyn eframe::Storage + 'static)>,
    ) {
        self.found.retain(|(found, _)| *found != source);
        (source.0.remove)(storage, self.directory.as_deref());
    }
}

/// Remove what earlier formats' releases left that holds nothing of the
/// person's, such as a cache folder. It runs on its own thread without asking.
pub fn clean_up() {
    if let Some(temporary) = foveonic::platform::files::temporary_directory() {
        foveonic::platform::thread::spawn(move || {
            for clean_up in STEPS.iter().filter_map(|step| step.clean_up) {
                clean_up(&temporary);
            }
        });
    }
}

fn read_settings(file: &Path, max_bytes: u64, boundary: &str) -> Option<Value> {
    foveonic::json_file::load::<Value>(file, max_bytes)
        .inspect_err(|error| {
            foveonic::support::report_error(boundary, error.as_ref(), Default::default());
        })
        .ok()
        .flatten()
        .filter(Value::is_object)
}

// Removal follows a click. Keep the filesystem work off the UI thread.
fn remove_settings(directory: Option<&Path>, name: &str, boundary: &'static str) {
    let Some(file) = directory.map(|directory| directory.join(name)) else {
        return;
    };
    foveonic::platform::thread::spawn(move || {
        if let Err(error) = foveonic::json_file::remove(&file) {
            foveonic::support::report_error(boundary, &error, Default::default());
        }
    });
}

/// Add the presets and family defaults of `from` that `into` lacks. Presets
/// are the same when their name, family and scope are, and family defaults
/// go by family. Every library saved up to `settings.v1.json` has this
/// shape. A step whose format changes the library merges it its own way.
fn merge_library(into: &mut Value, from: Value) {
    let into = object(into);
    let same = |a: &Value, b: &Value| {
        ["name", "family", "scope"]
            .into_iter()
            .all(|key| a.get(key) == b.get(key))
    };
    if let Some(Value::Array(presets)) = from.get("presets") {
        let kept = into.entry("presets").or_insert(Value::Null);
        if !kept.is_array() {
            *kept = Value::Array(Vec::new());
        }
        let kept = kept.as_array_mut().expect("made an array above");
        for preset in presets {
            if !kept.iter().any(|kept| same(kept, preset)) {
                kept.push(preset.clone());
            }
        }
    }
    if let Some(Value::Object(families)) = from.pointer("/defaults/families") {
        let defaults = object(into.entry("defaults").or_insert(Value::Null));
        let kept = object(defaults.entry("families").or_insert(Value::Null));
        for (family, recipe) in families {
            kept.entry(family).or_insert_with(|| recipe.clone());
        }
    }
}

/// The object `value` holds. Anything else, which no version saved, is replaced.
fn object(value: &mut Value) -> &mut serde_json::Map<String, Value> {
    if !value.is_object() {
        *value = Value::Object(Default::default());
    }
    value.as_object_mut().expect("made an object above")
}

/// Whether a library holds any preset or family default.
fn has_library(library: &Value) -> bool {
    let any = |value: Option<&Value>| match value {
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(items)) => !items.is_empty(),
        _ => false,
    };
    any(library.get("presets")) || any(library.pointer("/defaults/families"))
}

/// Settings with libraries of control entries merge by preset name,
/// family and top-level setting. Values in the newer file win.
fn merge_settings(mut settings: Value, current: Option<Value>) -> Option<Value> {
    let Some(mut current) = current else {
        return Some(settings);
    };
    let kept = object(&mut current);
    for (key, value) in object(&mut settings) {
        match key.as_str() {
            "editor" => merge_entries(kept.entry(key.clone()).or_insert(Value::Null), value.take()),
            _ => {
                kept.entry(key.clone()).or_insert_with(|| value.take());
            }
        }
    }
    Some(current)
}

/// Add the presets and family defaults of `from` that `into` lacks, by
/// preset name and by family.
fn merge_entries(into: &mut Value, from: Value) {
    let into = object(into);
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
        let kept = object(into.entry("defaults").or_insert(Value::Null));
        for (family, entries) in families {
            kept.entry(family).or_insert_with(|| entries.clone());
        }
    }
}
