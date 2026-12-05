//! Checks the Merrill photograph window and image frame against a camera's recorded areas.

use super::*;
use crate::nodes::sensor::areas::tests::metadata;

const ACTIVE: [f64; 4] = [8., 10., 48., 110.];

#[test]
fn a_dp2_merrill_frame_lies_between_its_shields_and_keeps_the_row_margin() {
    // Recorded by a DP2 Merrill: shields at columns 9..=10 and 4824..=4923.
    let dp2 = metadata(
        [4928, 3264],
        &[
            ("ActiveImageArea", [64., 36., 4767., 3171.]),
            ("DarkShieldColRange", [9., 10., 4824., 4923.]),
        ],
    );
    assert_eq!(window(&dp2, [4928, 3264]).unwrap(), [64, 36, 4768, 3172]);
    assert_eq!(frame(&dp2).unwrap(), [16, 4, 4816, 3204]);
    assert_eq!(frame_with_whole_margin(&dp2).unwrap(), [16, 4, 4816, 3204]);
}

#[test]
fn the_frame_stops_at_the_stored_rows_where_the_whole_margin_passes_them() {
    let small = metadata(
        [64, 128],
        &[
            ("ActiveImageArea", ACTIVE),
            ("DarkShieldColRange", [0., 1., 58., 63.]),
        ],
    );
    assert_eq!(window(&small, [64, 128]).unwrap(), [8, 10, 49, 111]);
    assert_eq!(frame(&small).unwrap(), [7, 0, 50, 128]);
    assert_eq!(frame_with_whole_margin(&small).unwrap(), [7, -22, 50, 143]);
}

#[test]
fn a_window_needs_no_shield_columns() {
    let metadata = metadata([64, 128], &[("ActiveImageArea", ACTIVE)]);
    assert_eq!(window(&metadata, [64, 128]).unwrap(), [8, 10, 49, 111]);
    assert!(frame(&metadata).is_err());
}

#[test]
fn shield_columns_that_leave_no_frame_inside_the_sensor_are_rejected() {
    for columns in [
        [0., 2., 7., 63.],
        [0., 30., 30., 63.],
        // Left and right meet at column 36.
        [0., 30., 44., 63.],
        [0., 2., 80., 90.],
        [0., 2.5, 56., 63.],
        [0., -1., 56., 63.],
        [0., f64::NAN, 56., 63.],
    ] {
        let metadata = metadata(
            [64, 128],
            &[("ActiveImageArea", ACTIVE), ("DarkShieldColRange", columns)],
        );
        assert!(frame(&metadata).is_err(), "{columns:?}");
    }
}

#[test]
fn a_frame_may_end_at_the_last_stored_column() {
    let metadata = metadata(
        [64, 128],
        &[
            ("ActiveImageArea", ACTIVE),
            ("DarkShieldColRange", [0., 1., 72., 80.]),
        ],
    );
    assert_eq!(frame(&metadata).unwrap(), [7, 0, 64, 128]);
}
