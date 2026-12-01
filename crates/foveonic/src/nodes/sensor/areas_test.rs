//! Checks how recorded sensor rectangles are read and validated.

use super::*;
use crate::source::{Matrix, MatrixEncoding};

pub(crate) fn metadata(extent: [usize; 2], areas: &[(&str, [f64; 4])]) -> Metadata {
    let mut metadata = Metadata {
        recorded_extent: None,
        processing_version: None,
        width: extent[0],
        height: extent[1],
        rotation: 0,
        properties: Default::default(),
        lists: Default::default(),
        matrices: Default::default(),
    };
    for (name, values) in areas {
        metadata.matrices.insert(
            (*name).into(),
            Matrix {
                encoding: MatrixEncoding::Uint32,
                representation: "u32",
                dimensions: vec![4],
                values: values.to_vec(),
            },
        );
    }
    metadata
}

#[test]
fn a_recorded_rectangle_keeps_its_corners_and_reads_half_open_inside_the_samples() {
    // Recorded by a dp0 Quattro.
    let dp0 = metadata([5888, 3672], &[("Area", [216., 28., 5639., 3643.])]);
    assert_eq!(recorded(&dp0, "Area").unwrap(), [216, 28, 5639, 3643]);
    assert_eq!(rectangle(&dp0, "Area").unwrap(), [216, 28, 5640, 3644]);
    assert!(rectangle(&dp0, "Missing").is_err());
}

#[test]
fn a_recorded_rectangle_must_be_whole_ordered_and_inside_the_stored_samples() {
    for area in [
        [8., 10., 64., 110.],
        [8., 10., 48., 128.],
        [49., 10., 48., 110.],
        [8.5, 10., 48., 110.],
        [-1., 10., 48., 110.],
        [8., f64::NAN, 48., 110.],
    ] {
        let metadata = metadata([64, 128], &[("Area", area)]);
        assert!(rectangle(&metadata, "Area").is_err(), "{area:?}");
    }
    // The corners alone need not lie inside the samples.
    let outside = metadata([64, 128], &[("Area", [8., 10., 64., 110.])]);
    assert_eq!(recorded(&outside, "Area").unwrap(), [8, 10, 64, 110]);
}
