//! Checks route selection, recorded white balance, the blue correction table and prepared geometry.

use super::*;
use crate::source::{Calibration, Matrix, ProcessingFamily, Source};

fn with_scalars(values: &[(&str, f64)]) -> Metadata {
    let matrices = values
        .iter()
        .map(|&(name, value)| {
            let matrix = Matrix {
                encoding: MatrixEncoding::Float32,
                representation: "f32",
                dimensions: vec![1],
                values: vec![value],
            };
            (name.to_owned(), matrix)
        })
        .collect();
    Metadata::synthetic(ProcessingFamily::Quattro, [64, 64], Default::default()).calibrated(
        Calibration {
            matrices,
            ..Default::default()
        },
    )
}

fn original() -> Metadata {
    let source = Source::open(std::env::var_os("QUATTRO_X3F").unwrap()).unwrap();
    (*source.metadata).clone()
}

#[test]
fn recorded_balance_names_camera_choices_and_defaults_to_auto() {
    assert_eq!(recorded_balance(&with_scalars(&[])).unwrap(), "Auto");
    for (code, name) in [
        (2., "Sunlight"),
        (5., "Incandescent"),
        (11., "ColorTemp"),
        (42., "Auto"),
    ] {
        let metadata = with_scalars(&[("WhiteBalance", code)]);
        assert_eq!(recorded_balance(&metadata).unwrap(), name);
    }
}

#[test]
fn other_cameras_are_not_supported() {
    let metadata = with_scalars(&[("CamsysVersion", 3.)]);
    assert!(!supported(&metadata));
    assert!(prepare(&metadata).is_err());
}

#[test]
#[ignore = "requires QUATTRO_X3F, an ordinary DP Quattro original"]
fn dp_quattro_prepares_sparse_gains_for_high_and_low_storage() {
    let high = original();
    assert!(supported(&high));
    let prepared = prepare(&high).unwrap();
    assert_eq!(
        prepared.extent(),
        super::super::calibration::color_extent(&high).unwrap()
    );
    assert_eq!(prepared.blue_extent(), prepared.extent().map(|v| v * 2));
    let mut low = high.clone();
    low.record.extent.stored = low.record.extent.stored.map(|v| v / 2);
    assert!(low.is_quattro_low());
    let prepared = prepare(&low).unwrap();
    assert_eq!(prepared.blue_extent(), prepared.extent());
}

#[test]
#[ignore = "requires QUATTRO_X3F, an ordinary DP Quattro original"]
fn blue_correction_table_is_complete_and_never_decreases() {
    let lut = correction_lut(&original()).unwrap();
    assert_eq!(lut.len(), 32768);
    assert!(lut.iter().all(|&v| v <= 65535));
    assert!(lut.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
#[ignore = "requires QUATTRO_X3F, an ordinary DP Quattro original"]
fn preparation_rejects_unusable_aperture_and_geometry() {
    let metadata = original();
    let extent = super::super::calibration::color_extent(&metadata).unwrap();
    let special = [0, 0, 16, 4];
    assert!(prepare_for(&metadata, extent, special, 0., "Sunlight").is_err());
    assert!(prepare_for(&metadata, extent, [0, 0, 0, 4], 2.8, "Sunlight").is_err());
    assert!(prepare_for(&metadata, extent, [0, 0, 1, 1], 2.8, "Sunlight").is_err());
}
