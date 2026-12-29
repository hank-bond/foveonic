//! Exercises threshold migration with version 2 writer output and both earlier paths.

use super::*;
use crate::{
    sidecar,
    source::{Metadata, ProcessingFamily::*},
};
use serde_json::json;
use std::fs;

const FIXTURE: &[u8] = include_bytes!("fixtures/editing-v2.json");

#[test]
fn v2_keeps_all_other_fields_and_wins_over_v1_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("sample.x3f");
    let path = sidecar::versioned_path(&input, 2);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, FIXTURE).unwrap();
    fs::write(sidecar::v1::path(&input), b"unreadable").unwrap();
    assert!(sidecar::has_earlier(&input));
    let record = Metadata::synthetic(Merrill, [1, 1], Default::default()).record;
    let recipe = sidecar::load_with_summary(&input, || Ok(&record))
        .unwrap()
        .recipe()
        .unwrap();
    let mut expected = read(FIXTURE).unwrap();
    let fields = expected.as_object_mut().unwrap();
    assert_eq!(fields.remove(MERRILL), Some(json!(1.25)));
    assert_eq!(fields.remove(QUATTRO), Some(Value::Null));
    fields.insert(THRESHOLD.into(), json!(0.8125));
    let written: Value = serde_json::from_slice(&sidecar::encode(&recipe).unwrap()).unwrap();
    assert_eq!(written["recipe"], expected);
    assert!(!sidecar::path(&input).exists());
    fs::create_dir_all(sidecar::path(&input).parent().unwrap()).unwrap();
    fs::write(sidecar::path(&input), sidecar::encode(&recipe).unwrap()).unwrap();
    assert!(!sidecar::has_earlier(&input));
    assert_eq!(sidecar::load(&input).unwrap().recipe(), Some(recipe));
    assert_eq!(fs::read(path).unwrap(), FIXTURE);
}

#[test]
fn old_amounts_are_resolved_for_the_photo_including_inactive_methods() {
    for (camera, expected) in [
        (Merrill, json!(0.25)),
        (Quattro, json!(0.4)),
        (Classic, Value::Null),
    ] {
        let old = json!({"highlight_amount":0.4,"highlight_threshold_ev":-1.});
        assert_eq!(
            convert(old, Some(camera)).unwrap(),
            json!({"highlight_threshold":expected})
        );
        assert!(convert(json!({}), Some(camera)).unwrap()[THRESHOLD].is_null());
    }
    for old in [
        json!({"highlight_threshold_ev":-2.1}),
        json!({"highlight_amount":1.1}),
    ] {
        assert!(convert(old, Some(Merrill)).is_err());
    }
    assert!(read(br#"{"format":"foveonic-editing","version":2,"recipe":{"tone":{"contrast":1,"contrast":2}}}"#).is_err());
}
