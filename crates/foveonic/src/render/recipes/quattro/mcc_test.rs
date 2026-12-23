//! Checks DP model sector metadata and version-based sector correction selection.
use super::*;
use crate::recipe::NodeParameters;

#[test]
fn ordinary_dp_models_share_the_operation_but_keep_their_metadata_sectors() {
    use crate::source::Matrix;
    let matrix = |dimensions, values| Matrix {
        encoding: MatrixEncoding::Float32,
        representation: "f64",
        dimensions,
        values,
    };
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Quattro,
        [5888, 3672],
        Default::default(),
    )
    .calibrated(crate::source::Calibration {
        processing_version: Some([3, 1, 2, 0]),
        matrices: [
            ("CAMERAID".into(), matrix(vec![1], vec![80.])),
            (
                "MultiAxisTable_Standard".into(),
                matrix(
                    vec![2, 5, 21],
                    (0..210).map(|i| if i >= 105 { 1. } else { 0. }).collect(),
                ),
            ),
        ]
        .into(),
        ..Default::default()
    });
    let original = prepare(&metadata, "Standard").unwrap();
    for camera in 80..=83 {
        metadata
            .calibration
            .matrices
            .get_mut("CAMERAID")
            .unwrap()
            .values[0] = f64::from(camera);
        assert!(
            prepare(&metadata, "Standard").unwrap().parameter_key() == original.parameter_key()
        );
    }
    metadata
        .calibration
        .matrices
        .get_mut("MultiAxisTable_Standard")
        .unwrap()
        .values[1] = 2.;
    assert!(prepare(&metadata, "Standard").unwrap().parameter_key() != original.parameter_key());
    metadata.calibration.processing_version = Some([4, 0, 0, 0]);
    assert!(prepare(&metadata, "Standard").is_err());
}

#[test]
fn stored_version_selects_sector_correction_independently_of_table_presence() {
    let mut metadata = crate::source::Metadata::synthetic(
        crate::source::ProcessingFamily::Quattro,
        [5888, 3672],
        Default::default(),
    );
    for (version, expected) in [
        ([3, 0, 2, 0], false),
        ([3, 0, 3, 65535], false),
        ([3, 0, 4, 0], true),
        ([3, 1, 3, 0], true),
        ([4, 0, 1, 0], false),
    ] {
        metadata.calibration.processing_version = Some(version);
        assert_eq!(enabled(&metadata), expected, "{version:?}");
    }
}
