//! The step from the unversioned `settings.json` to the current settings file, whose name carries its format version.

use serde_json::Value;
use std::path::Path;

const FILE: &str = "settings.json";
/// The largest file this format allowed, kept here so the step stays as written.
const MAX_BYTES: u64 = 16 * 1024 * 1024;
/// 0.10 saved its cache memory default as this number. 0.11 made the default
/// Automatic and read the number as Automatic, so nobody gets a graphics
/// memory cap they never chose. A number chosen in 0.11 that equals it was
/// read the same way.
const FORMER_DEFAULT_CACHE_MEMORY: u64 = 2048 * 1024 * 1024;

pub(super) static STEP: super::Step = super::Step {
    label: "Settings from Foveonic 0.10 and 0.11",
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
                    "migrations.remove_unversioned_settings_json",
                    &error,
                    Default::default(),
                );
            }
        });
    },
    clean_up: None,
    // `settings.json` as 0.11.0 saved it through its own settings store, with
    // 2 GiB of cache memory chosen: List organizer, five editing targets, and
    // for each family a whole-editor preset "{family} newer look", a Tone
    // preset "Shared tone" and a Tone family default, from the camera's recipe
    // with Exposure -0.4, Saturation 0.6 and Tone on. 0.11 is the last release
    // that saved this format. 0.10 saved the same settings less Help and the
    // display profile.
    #[cfg(test)]
    fixture: include_str!("fixtures/unversioned-settings.json"),
    #[cfg(test)]
    place: |file, _, directory| std::fs::write(directory.join(FILE), file).unwrap(),
    // 2 GiB of cache memory becomes Automatic.
    #[cfg(test)]
    changes: || {
        use super::arrival_tests::Change;
        vec![
            Change::Converted {
                path: "/memory_cache_bytes",
                from: FORMER_DEFAULT_CACHE_MEMORY.into(),
                to: Value::Null,
            },
            // The read-ahead counts, which went with read-ahead after 0.11.
            Change::Dropped("/disk_cache/prefetch_behind"),
            Change::Dropped("/disk_cache/prefetch_ahead"),
        ]
    },
};

fn read(directory: &Path) -> Option<Value> {
    foveonic::json_file::load::<Value>(&directory.join(FILE), MAX_BYTES)
        .inspect_err(|error| {
            foveonic::support::report_error(
                "migrations.unversioned_settings_json",
                error.as_ref(),
                Default::default(),
            );
        })
        .ok()
        .flatten()
        .filter(Value::is_object)
}

/// The current settings with `settings` brought into `current`, or `settings`
/// alone while there are no current settings.
fn bring(settings: Option<Value>, current: Option<Value>) -> Option<Value> {
    let Some(mut settings) = settings else {
        return current;
    };
    if let Some(memory) = settings
        .get_mut("memory_cache_bytes")
        .filter(|memory| memory.as_u64() == Some(FORMER_DEFAULT_CACHE_MEMORY))
    {
        *memory = Value::Null;
    }
    let Some(mut current) = current else {
        return Some(settings);
    };
    let kept = super::object(&mut current);
    for (key, value) in super::object(&mut settings) {
        match key.as_str() {
            "editor" => {
                super::merge_library(kept.entry(key.clone()).or_insert(Value::Null), value.take())
            }
            _ => {
                kept.entry(key.clone()).or_insert_with(|| value.take());
            }
        }
    }
    Some(current)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// It arrives as Automatic, so nobody gets a graphics memory cap they
    /// never chose. Any other number was chosen and stays.
    #[test]
    fn the_former_default_cache_memory_arrives_as_automatic() {
        let memory = |bytes: u64| {
            super::bring(Some(json!({"memory_cache_bytes": bytes})), None).unwrap()
                ["memory_cache_bytes"]
                .clone()
        };
        assert_eq!(memory(super::FORMER_DEFAULT_CACHE_MEMORY), json!(null));
        assert_eq!(memory(1 << 30), json!(1u64 << 30));
        assert_eq!(memory(6 << 30), json!(6u64 << 30));
    }
}
