//! Checks camera-recorded white-balance aliases stay separate from edit controls.
use super::*;
#[test]
fn camera_recorded_white_balance_names_are_separate_from_edit_controls() {
    use crate::source::{Matrix, MatrixEncoding};
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Quattro,
        [5888, 3672],
        Default::default(),
    )
    .calibrated(crate::source::Calibration {
        processing_version: Some([3, 1, 2, 0]),
        ..Default::default()
    });
    for (number, name) in [
        (0, "Auto"),
        (1, "Auto"),
        (2, "Sunlight"),
        (3, "Shade"),
        (4, "Overcast"),
        (5, "Incandescent"),
        (6, "Fluorescent"),
        (7, "Flash"),
        (8, "Custom"),
        (9, "Auto"),
        (10, "AutoLSP"),
        (11, "ColorTemp"),
        (12, "Auto"),
    ] {
        metadata.calibration.matrices.insert(
            "WhiteBalance".into(),
            Matrix {
                encoding: MatrixEncoding::Uint8,
                representation: "f64",
                dimensions: vec![1],
                values: vec![f64::from(number)],
            },
        );
        assert_eq!(
            super::super::hlp::recorded_balance(&metadata).unwrap(),
            name
        );
    }
}
