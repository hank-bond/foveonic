//! Loads checked-in fixtures of Foveonic's own stage output and rewrites them on request.
//!
//! Set `FOVEONIC_UPDATE_FIXTURES=1` and run the fixture tests to record current output after
//! an intentional behaviour change. Tests then write their fixture instead of checking it.

use std::path::PathBuf;

/// Environment variable that switches fixture tests from checking to rewriting.
const UPDATE_VARIABLE: &str = "FOVEONIC_UPDATE_FIXTURES";

/// Parses a fixture in `tests/data` at compile time.
macro_rules! fixture {
    ($name:literal) => {
        serde_json::from_str::<serde_json::Value>(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/",
            $name
        )))
        .unwrap()
    };
}
pub(crate) use fixture;

/// Whether this run rewrites fixtures from current output instead of checking them.
pub(crate) fn updating() -> bool {
    std::env::var_os(UPDATE_VARIABLE).is_some()
}

/// Applies `change` to the fixture file in `tests/data` and saves it.
///
/// Reads the file at run time so several tests can record different fields of one fixture.
pub(crate) fn update(name: &str, change: impl FnOnce(&mut serde_json::Value)) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    let mut value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    change(&mut value);
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();
    eprintln!("updated {}", path.display());
}

/// Asserts that `actual` has the fixture array's length and stays within `tolerance` of it.
pub(crate) fn assert_near(
    label: &str,
    actual: &[f32],
    expected: &serde_json::Value,
    tolerance: f32,
) {
    let expected = expected.as_array().unwrap();
    assert_eq!(actual.len(), expected.len(), "{label} length");
    for (i, (a, e)) in actual.iter().zip(expected).enumerate() {
        let e = e.as_f64().unwrap() as f32;
        assert!((a - e).abs() <= tolerance, "{label} {i}: {a} vs {e}");
    }
}
