//! Checks that everything each earlier format's fixture holds arrives in today's settings file, except what the steps declare they change.

use super::tests::Storage;
use super::*;
use crate::preferences::AppSettings;
use std::collections::BTreeSet;

/// What a step changes on purpose in what it brings. Everything else must
/// arrive in today's settings unchanged. Paths are JSON pointers into the
/// settings as the steps before have left them, with plain names as keys.
pub(super) enum Change {
    /// The value at `from` now sits at `to`.
    Moved {
        from: &'static str,
        to: &'static str,
    },
    /// The value at `path` becomes `to` where it is `from`.
    Converted {
        path: &'static str,
        from: Value,
        to: Value,
    },
    /// Today's settings no longer have the value at `path`, whatever it was.
    Dropped(&'static str),
    /// The value at `path` becomes what `by` makes of it, as when a format
    /// changes the shape of a whole part.
    Rebuilt {
        path: &'static str,
        by: fn(Value) -> Value,
    },
}
impl Change {
    /// Change `settings` as the step does. Returns whether this change applied.
    fn apply(&self, settings: &mut Value) -> bool {
        match self {
            Change::Moved { from, to } => match take(settings, from) {
                Some(value) => {
                    *entry_at(settings, to) = value;
                    true
                }
                None => false,
            },
            Change::Converted { path, from, to } => {
                match settings.pointer_mut(path).filter(|value| *value == from) {
                    Some(value) => {
                        *value = to.clone();
                        true
                    }
                    None => false,
                }
            }
            Change::Dropped(path) => take(settings, path).is_some(),
            Change::Rebuilt { path, by } => match settings.pointer_mut(path) {
                Some(value) => {
                    *value = by(value.take());
                    true
                }
                None => false,
            },
        }
    }
}

/// Remove the value at `path`, the key with it.
fn take(settings: &mut Value, path: &str) -> Option<Value> {
    match path.rsplit_once('/') {
        None => Some(settings.take()),
        Some((parent, key)) => settings.pointer_mut(parent)?.as_object_mut()?.remove(key),
    }
}

/// The value at `path`, made with the objects leading to it.
fn entry_at<'a>(settings: &'a mut Value, path: &str) -> &'a mut Value {
    path.split('/').skip(1).fold(settings, |at, key| {
        if at.is_null() {
            *at = Value::Object(Default::default());
        }
        at.as_object_mut()
            .unwrap_or_else(|| panic!("{path} passes through something that is not an object"))
            .entry(key)
            .or_insert(Value::Null)
    })
}

#[test]
fn everything_each_format_saved_arrives_unchanged_except_what_its_steps_change() {
    let mut applied = BTreeSet::new();
    for (first, step) in STEPS.iter().enumerate() {
        let differences = differences(first, step.fixture, &mut applied);
        assert!(
            differences.is_empty(),
            "what the fixture of {:?} holds arrives changed:\n{}",
            step.label,
            differences.join("\n")
        );
    }
    // A change no fixture exercises is untested, or no longer happens.
    for (index, step) in STEPS.iter().enumerate() {
        for change in 0..(step.changes)().len() {
            assert!(
                applied.contains(&(index, change)),
                "no fixture exercises change {change} of {:?}",
                step.label
            );
        }
    }
}

#[test]
fn a_saved_value_that_today_does_not_read_is_reported_where_it_was() {
    // As if today's settings renamed the editing limit without adding a step.
    let settings = unversioned_settings_json::STEP.fixture;
    let renamed = settings.replace("\"multi_edit_limit\":", "\"editing_limit\":");
    let first = STEPS
        .iter()
        .position(|step| std::ptr::eq(*step, &unversioned_settings_json::STEP))
        .unwrap();
    let differences = differences(first, &renamed, &mut BTreeSet::new());
    assert_eq!(differences.len(), 1, "{differences:?}");
    assert!(
        differences[0].starts_with("/editing_limit: ") && differences[0].ends_with(" is missing"),
        "{differences:?}"
    );
}

/// Where what `file` saved, in the format of `STEPS[first]`, arrives
/// differently after the steps from there, other than by what they declare
/// they change. Each declared change that applied goes into `applied` as its
/// step's and its own position.
fn differences(first: usize, file: &str, applied: &mut BTreeSet<(usize, usize)>) -> Vec<String> {
    let step = STEPS[first];
    let mut storage = Storage::default();
    let directory = tempfile::tempdir().unwrap();
    (step.place)(file, &mut storage, directory.path());
    let found = Earlier::find(Some(&storage), Some(directory.path()));
    let mut expected = found
        .found
        .iter()
        .find(|(source, _)| *source == Source(step))
        .map(|(_, value)| value.clone())
        .expect("the step reads what was saved");
    for (index, step) in STEPS.iter().enumerate().skip(first) {
        for (change, declared) in (step.changes)().iter().enumerate() {
            if declared.apply(&mut expected) {
                applied.insert((index, change));
            }
        }
    }
    let arrived = saved_by_today(found.bring_over(&found.sources(), None).unwrap());
    let mut differences = Vec::new();
    compare(&expected, &arrived, "", &mut differences);
    differences
}

/// `brought` as today's app saves it after reading it.
fn saved_by_today(brought: Value) -> Value {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(foveonic::shared_settings::FILE);
    let mut settings = AppSettings::at(Some(path.clone()));
    settings.replace_with(brought).unwrap();
    settings.commit(false);
    drop(settings);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Record where `arrived` lacks or differs from what `expected` holds at
/// `path`. What only `arrived` holds is a setting added since. A key saved as
/// null that today's file leaves out has lost nothing.
fn compare(expected: &Value, arrived: &Value, path: &str, differences: &mut Vec<String>) {
    match (expected, arrived) {
        (Value::Object(expected), Value::Object(arrived)) => {
            for (key, value) in expected {
                let path = format!("{path}/{key}");
                match arrived.get(key) {
                    Some(arrived) => compare(value, arrived, &path, differences),
                    None if value.is_null() => {}
                    None => differences.push(format!("{path}: {value} is missing")),
                }
            }
        }
        (Value::Array(expected), Value::Array(arrived)) if expected.len() == arrived.len() => {
            for (index, (expected, arrived)) in expected.iter().zip(arrived).enumerate() {
                compare(expected, arrived, &format!("{path}/{index}"), differences);
            }
        }
        _ if expected == arrived => {}
        _ => differences.push(format!("{path}: {expected} became {arrived}")),
    }
}
