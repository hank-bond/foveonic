//! Reads Merrill white-balance factors and the sensor color inputs for highlight recovery.
//!
//! Gain factors follow Foveonic’s metadata preparation. Color Field camera inputs
//! follow the N2 implementation credited in the Color Field node.

use crate::{
    nodes::sensor::color_field,
    render::WorkingGrid,
    source::{Metadata, Result},
};

pub(crate) fn gains(metadata: &Metadata, wb: &str) -> Result<[f32; 3]> {
    let key = metadata
        .lists
        .get("WhiteBalanceGains")
        .and_then(|list| list.get(wb))
        .ok_or_else(|| format!("unavailable white balance {wb}"))?;
    let raw = metadata.fixed::<3>(key)?;
    let optional = |name: &str| -> Result<[f64; 3]> {
        if metadata.matrix(name).is_some() {
            metadata.fixed(name)
        } else {
            Ok([1.; 3])
        }
    };
    let fnumber = optional("FnumberGainFact")?;
    let mut temperature = optional("TempGainFact")?;
    if temperature.iter().any(|v| !(0.5..=1.5).contains(v)) {
        temperature = [1.; 3];
    }
    let sensor = optional("SensorAdjustmentGainFact")?;
    let gains: [f32; 3] =
        std::array::from_fn(|c| (2. * raw[c] * fnumber[c] * temperature[c] * sensor[c]) as f32);
    if gains.iter().any(|v| !v.is_finite() || *v <= 0.) {
        return Err("invalid white-balance factors".into());
    }
    Ok(gains)
}

/// Original sensor code saturation shared by working-grid clipping classifiers.
fn raw_white(metadata: &Metadata) -> Result<[f32; 3]> {
    let white = if metadata.matrix("ImageDepth").is_some() {
        let depth = metadata.fixed::<1>("ImageDepth")?[0];
        if depth.fract() != 0. || !(1. ..=16.).contains(&depth) {
            return Err("invalid sensor image depth".into());
        }
        [((1_u32 << depth as u32) - 1) as f32; 3]
    } else {
        metadata.fixed::<3>("RawSaturationLevel")?.map(|v| v as f32)
    };
    if white.iter().any(|v| !v.is_finite() || *v <= 0.) {
        return Err("invalid sensor raw white levels".into());
    }
    Ok(white)
}

pub(super) fn prepare_color_field(
    metadata: &Metadata,
    wb: &str,
    gains: [f32; 3],
    grid: Option<WorkingGrid>,
    recorded_pixels: Option<impl Iterator<Item = u32>>,
    controls: color_field::Controls,
) -> Result<color_field::Prepared> {
    controls.validate()?;
    let matrix_key = metadata
        .lists
        .get("WhiteBalanceColorCorrections")
        .and_then(|v| v.get(wb))
        .ok_or("missing color-field camera matrix")?;
    let cc = metadata.fixed::<9>(matrix_key)?;
    let color = color_field::Color::new(cc, gains)?;
    color_field::prepare(
        color,
        raw_white(metadata)?,
        metadata.record.extent.stored,
        grid,
        recorded_pixels,
        controls,
    )
}

#[cfg(test)]
pub(crate) fn test_color_field(
    metadata: &Metadata,
    settings: &crate::render::RenderRequest,
) -> color_field::Prepared {
    let repair = super::repair::prepare(metadata, settings.recipe.repair.unwrap()).unwrap();
    prepare_color_field(
        metadata,
        &settings.recipe.white_balance,
        gains(metadata, &settings.recipe.white_balance).unwrap(),
        None,
        Some(repair.recorded_pixels()),
        settings.recipe.color_field,
    )
    .unwrap()
}
