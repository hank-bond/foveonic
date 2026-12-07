//! Prepares shared highlight restoration, Tiger channel limits and ordinary blue mismatch controls.
use crate::{
    nodes::sensor::{blue_mismatch, highlight_restoration},
    source::{Metadata, Result},
};
fn rectangle(metadata: &Metadata) -> Result<[u32; 4]> {
    let area = super::calibration::recorded_window(metadata)?;
    let divisor = if metadata.is_quattro_low() { 1 } else { 2 };
    Ok([
        area[0] / divisor,
        area[1] / divisor,
        area[2].div_ceil(divisor),
        area[3].div_ceil(divisor),
    ])
}
pub(super) fn prepare_blue(metadata: &Metadata) -> Result<blue_mismatch::Prepared> {
    if !super::defects::supported(metadata) || super::tiger::supported(metadata) {
        return Err("blue mismatch requires the ordinary Quattro route".into());
    }
    if (super::calibration::normalization(metadata)? - 1.).abs() >= f32::EPSILON {
        return Err("blue mismatch is bypassed outside unit sensor normalization".into());
    }
    let r = rectangle(metadata)?;
    let threshold = if super::calibration::is_ordinary_sd(metadata) {
        14295.
    } else {
        13995.
    };
    blue_mismatch::Prepared::new(
        [
            u32::try_from(metadata.width())?,
            u32::try_from(metadata.height())?,
        ],
        [r[0] * 2 + 1, r[1] * 2 + 1, r[2] * 2, r[3] * 2],
        threshold,
    )
}
pub(super) fn prepare_restoration(metadata: &Metadata) -> Result<highlight_restoration::Prepared> {
    if !super::defects::supported(metadata) {
        return Err("highlight restoration requires a supported Quattro route".into());
    }
    let prepared = highlight_restoration::Prepared::new(
        super::calibration::color_extent(metadata)?,
        rectangle(metadata)?,
        super::calibration::normalization(metadata)?,
        metadata.fixed::<3>("AutoWBGain")?.map(|v| v as f32),
        metadata.fixed::<9>("AutoCCMatrix")?,
    )?;
    if super::tiger::supported(metadata) {
        super::tiger::highlight_limits(metadata, prepared)
    } else {
        Ok(prepared)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nonunit_restoration_is_prepared_while_blue_mismatch_is_explicitly_bypassed() {
        use crate::source::{Matrix, MatrixEncoding};
        let matrix = |values: Vec<f64>| Matrix {
            encoding: MatrixEncoding::Float32,
            representation: "f64",
            dimensions: vec![values.len()],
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
                ("CAMERAID".into(), matrix(vec![81.])),
                ("SensorISO".into(), matrix(vec![100.])),
                ("CaptureISO".into(), matrix(vec![400.])),
                ("WhiteBalance".into(), matrix(vec![1.])),
                (
                    "ActiveImageArea".into(),
                    matrix(vec![20., 20., 5400., 3600.]),
                ),
                ("AutoWBGain".into(), matrix(vec![1., 1., 1.])),
                (
                    "AutoCCMatrix".into(),
                    matrix(vec![1., 0., 0., 0., 1., 0., 0., 0., 1.]),
                ),
            ]
            .into(),
            ..Default::default()
        });
        let unit = prepare_restoration(&metadata).unwrap();
        assert!(prepare_blue(&metadata).is_ok());
        for sensor_iso in [50., 200.] {
            metadata
                .calibration
                .matrices
                .get_mut("SensorISO")
                .unwrap()
                .values[0] = sensor_iso;
            assert!(prepare_restoration(&metadata).unwrap().key() != unit.key());
            assert!(prepare_blue(&metadata).is_err());
        }
    }
}
