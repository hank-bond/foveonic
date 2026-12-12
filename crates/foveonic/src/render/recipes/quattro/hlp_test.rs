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
    let source = Source::open(
        std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
            .join("dp2-quattro.x3f"),
    )
    .unwrap();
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

/// Replaces the values of the calibration matrix `name`, matched without case.
fn set(metadata: &mut Metadata, name: &str, values: &[f64]) {
    let matrix = metadata
        .calibration
        .matrices
        .iter_mut()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, matrix)| matrix)
        .unwrap_or_else(|| panic!("the original records {name}"));
    matrix.values = values.to_vec();
}

#[test]
#[ignore = "requires QUATTRO_X3F, an ordinary DP Quattro original"]
fn older_camera_software_other_bodies_and_tilted_rays_take_another_route() {
    let original = original();
    assert!(supported(&original));
    let mut older = original.clone();
    set(&mut older, "CamsysVersion", &[0., 3., 1.]);
    assert!(!supported(&older));
    assert!(prepare(&older).is_err());
    let mut other = original.clone();
    set(&mut other, "CAMERAID", &[90.]);
    assert!(!supported(&other));
    let mut tilted = original;
    tilted.calibration.matrices.insert(
        "ChiefRayAngle".into(),
        Matrix {
            encoding: MatrixEncoding::Float32,
            representation: "f32",
            dimensions: vec![1],
            values: vec![1.],
        },
    );
    assert!(!supported(&tilted));
}

#[test]
#[ignore = "requires QUATTRO_X3F, an ordinary DP Quattro original"]
fn dp_quattro_prepares_sparse_gains_for_high_and_low_storage() {
    let high = original();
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
