//! Prepares monochrome channel filtering, reconstruction and finishing controls.

use crate::{
    nodes::{
        color::{channel_noise, chromatic_ratio, neighborhood_decorrelate, rgb_prefilter},
        sensor::blue_despeckle,
    },
    source::{Metadata, Result},
};

// The monochrome helper uses this quarter-scale camera-code noise model before
// color conversion. Rows are constant, linear and quadratic R/G/B coefficients.
const CHANNEL_NOISE_MODEL: [f64; 9] = [
    24.362, 15.16425, 1.3026875, 0.04835, 0.0275, 0.0271375, -1.25e-7, -5e-8, 5e-8,
];
#[allow(clippy::approx_constant)] // Calibrated noise coefficient, not LOG10_E.
const BLUE_SPECKLE_MODEL: [f32; 3] = [20.843, 0.4342, 8e-7];
const RANGE_WEIGHT_SCALE: f32 = 2047. / 8.;
const NEIGHBORHOOD_INTENSITY_ORIGIN: f32 = 0.02;
const NEIGHBORHOOD_INTENSITY_STEP: f32 = 6.812652e-5;
const NEIGHBORHOOD_INTENSITY_EXPONENT: f32 = 1.2;
const NEIGHBORHOOD_INTENSITY_LAST: f32 = f32::from_bits(0x3f7ffaa6);
const RANGE_RADIUS: u32 = 7;

pub(super) fn prepare_stage1_on_grid(
    metadata: &Metadata,
    grid: super::WorkingGrid,
) -> Result<channel_noise::Prepared> {
    let extent = super::color_grid(metadata, grid)?.extent;
    let sampling = super::color_scale(metadata, grid);
    let energy = super::pool_noise_energy(super::calibration::color_extent(metadata)?, sampling);
    let model = CHANNEL_NOISE_MODEL.map(|v| v * energy);
    let despeckle = blue_despeckle::NeighborRange::new(
        extent,
        BLUE_SPECKLE_MODEL.map(|v| v * energy as f32),
        1.,
    )?;
    // Channel-ratio repair uses the factory Auto estimate. The color route
    // independently uses fixed daylight for its early technical filter.
    let gains = super::calibration::white_balance(metadata, "Auto")?;
    let ratio = chromatic_ratio::Prepared::new(extent, gains, model)?;
    let (_, range) = super::stage1::conditioning(0., false);
    let intensity = range_intensity();
    let decorrelate = neighborhood_decorrelate::Prepared::new(
        extent,
        model,
        neighborhood_intensity(),
        range.clone(),
        RANGE_WEIGHT_SCALE,
    )?;
    let filter = rgb_prefilter::RangePrepared::new(
        extent,
        model,
        intensity,
        range,
        RANGE_WEIGHT_SCALE,
        RANGE_RADIUS.div_ceil(sampling.divisor()).max(1),
        None,
    )?;
    channel_noise::Prepared::new(extent, despeckle, ratio, decorrelate, filter)
}

/// Monochrome retains neutralization and chroma protection while bypassing the
/// adaptive camera matrix response. Its source helper uses factory Auto gains.
pub(super) fn prepare_stage2(
    metadata: &Metadata,
    extent: [u32; 2],
    highlight_threshold: f32,
    mode: &str,
) -> Result<crate::nodes::color::raw_color_blend::Prepared> {
    Ok(
        super::stage2::prepare(metadata, extent, highlight_threshold, "Auto", mode)?
            .without_color_response(),
    )
}

/// These factors change only the coarsest local-contrast kernel.
pub(super) fn stage3_controls(
    contrast_level: usize,
    sharpen_level: usize,
    sharpen_base: f32,
) -> Result<super::stage3::Controls> {
    const LOWEST_BAND_FACTORS: [f32; 7] = [0.5333, 0.6667, 0.8667, 1., 1.2, 1.4, 1.6];
    let factor = *LOWEST_BAND_FACTORS
        .get(contrast_level)
        .ok_or("unsupported monochrome local contrast level")?;
    Ok(super::stage3::Controls {
        contrast_level,
        sharpen_level,
        sharpen_base,
        lowest_band_factor: Some(factor),
        preserve_dark_detail: false,
        grid: super::WorkingGrid::NATIVE,
        region: None,
    })
}

/// Reconstruction and blue filtering are shared. The channel-mixed route keeps
/// its own ISO-dependent residual response instead of inheriting color limits.
pub(super) fn prepare_stage2b(
    metadata: &Metadata,
    controls: super::stage2b::Controls,
    mode: &str,
) -> Result<super::stage2b::Prepared> {
    let capture_iso = super::stage2b::capture_iso(metadata)?;
    let iso = (capture_iso / 100.) as f32;
    let (sharp, adaptive) =
        residual_controls(iso, controls, mode == "Portrait", metadata.is_quattro_low())?;
    let blend = Some(blue_blend(controls.luma, iso, mode == "Portrait"));
    Ok(super::stage2b::Prepared {
        reconstruct: super::stage2b::prepare_reconstruction(
            metadata,
            controls,
            capture_iso,
            blend,
        )?,
        finish: crate::nodes::color::residual_finish::Params::new(
            super::output_grid(metadata, controls.grid)?.extent,
            iso,
            sharp
                * super::pool_noise_energy(metadata.record.extent.stored, controls.grid).sqrt()
                    as f32,
            0,
            adaptive,
            1.,
        )?,
    })
}

fn blue_blend(step: u8, iso: f32, portrait: bool) -> Vec<f32> {
    if iso < 1. {
        return vec![[0., 0.425, 0.55, 0.725, 0.9][usize::from(step)]; 16384];
    }
    let gain = f64::from([0.5_f32, 0.8, 1., 1.15, 1.4][usize::from(step)]);
    let points = std::array::from_fn(|index| {
        let weight = if portrait {
            if index < 6 {
                0.7
            } else if index < 8 {
                0.6
            } else {
                0.5
            }
        } else if index < 8 {
            0.6
        } else if index < 10 {
            0.5
        } else {
            0.4
        };
        (gain * weight).clamp(f64::from(0.1_f32), 1.)
    });
    super::stage2b::interpolate_blend(points)
}

fn residual_controls(
    iso: f32,
    controls: super::stage2b::Controls,
    portrait: bool,
    low: bool,
) -> Result<(f32, f32)> {
    const RESIDUAL_POWERS: [f32; 7] = [0., 0.1, 0.2, 0.3, 1., 1.25, 1.5];
    const NOISE_THRESHOLD_FACTORS: [f32; 5] = [1., 1., 1.2, 1.5, 2.];
    if !iso.is_finite()
        || iso <= 0.
        || controls.luma > 4
        || controls.residual_level > 6
        || !controls.detail.is_finite()
        || controls.detail < 0.
    {
        return Err("invalid channel-mixed reconstruction controls".into());
    }
    let log_iso = if low { iso.ln() } else { iso.log2() };
    let sharp = ((((log_iso * -15.) * log_iso) / 36. + 16.) * if low { 0.5 } else { 1. })
        * NOISE_THRESHOLD_FACTORS[usize::from(controls.luma)];
    let ramp = (iso - 1.).mul_add(-0.125, 1.);
    let base = 0.3_f32.mul_add(ramp, 1.1).max(1.1);
    let mut power = RESIDUAL_POWERS[usize::from(controls.residual_level)] * controls.detail;
    if portrait {
        power *= 0.8;
    }
    let power = if portrait {
        f64::from(power) / f64::from(1.1401755_f32)
    } else {
        f64::from(power)
    };
    Ok((sharp, power.mul_add(f64::from(base) - 1., 1.) as f32))
}

pub(super) fn prepare_sharpen(
    metadata: &Metadata,
    extent: [u32; 2],
    controls: super::stage3::Controls,
) -> Result<crate::nodes::finish::proportional_sharpen::Prepared> {
    crate::nodes::finish::proportional_sharpen::Prepared::new(
        extent,
        sharpening_table(controls.sharpen_level, controls.sharpen_base)?,
        super::stage3::capture_iso_gain(metadata)?,
        2000.,
        0.2,
        super::stage3::sharpen_scale(metadata) * controls.grid.factor().sqrt(),
        controls.preserve_dark_detail,
    )
}

fn sharpening_table(level: usize, base: f32) -> Result<Vec<f32>> {
    // Source rows cover smoothness levels zero through three, four, five and six.
    const KNOTS: [[f64; 15]; 4] = [
        [
            1., 1., 1., 1., 1., 1., 1., 1.1, 1.2, 1.3, 1.3, 1.3, 1.3, 1.3, 1.1,
        ],
        [
            1., 1., 1., 1., 1., 1., 1., 1.1, 1.2, 1.5, 1.5, 1.5, 1.5, 1.5, 1.2,
        ],
        [
            1., 1., 1., 1., 1., 1., 1.1, 1.2, 1.3, 1.6, 1.7, 1.7, 1.7, 1.7, 1.4,
        ],
        [
            1., 1., 1., 1., 1., 1., 1.1, 1.2, 1.3, 1.7, 2., 2., 2., 2., 1.7,
        ],
    ];
    if level > 6 || !base.is_finite() || !(-2. ..=2.).contains(&base) {
        return Err("invalid channel-mixed sharpening controls".into());
    }
    let knots = KNOTS[level.saturating_sub(3)];
    Ok(super::stage3::adaptive_table(knots, 2., base))
}

fn range_intensity() -> Vec<f32> {
    let mut table: Vec<_> = (0..14384)
        .map(|index| {
            let x = (((index as f32).mul_add(0.0021551724, 1.)) - 1.) / 31.;
            31_f64.mul_add(f64::from(x).powf(4.), 1.) as f32
        })
        .collect();
    table.push(32.);
    table
}

fn neighborhood_intensity() -> Vec<f32> {
    let mut table: Vec<_> = (0..14384)
        .map(|index| {
            let value =
                (index as f32).mul_add(NEIGHBORHOOD_INTENSITY_STEP, NEIGHBORHOOD_INTENSITY_ORIGIN);
            value.powf(NEIGHBORHOOD_INTENSITY_EXPONENT)
        })
        .collect();
    table.push(NEIGHBORHOOD_INTENSITY_LAST);
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditioning_tables_retain_native_domain_and_endpoints() {
        let intensity = neighborhood_intensity();
        assert_eq!(intensity.len(), 14385);
        assert_eq!(intensity[0], 0.02_f32.powf(1.2));
        assert_eq!(intensity[14384].to_bits(), 0x3f7ffaa6);
        assert!(intensity.windows(2).all(|v| v[0] <= v[1]));
    }

    #[test]
    fn channel_mixed_residuals_keep_their_high_iso_response() {
        let controls = super::super::stage2b::Controls {
            luma: 2,
            detail: 1.,
            residual_level: 3,
            ..Default::default()
        };
        let low = residual_controls(1., controls, false, false).unwrap();
        assert_eq!(low.0, 16. * 1.2);
        assert!(low.1 > 1.);
        let high = residual_controls(32., controls, false, false).unwrap();
        assert!(high.1 > 1.);
        assert!(residual_controls(0., controls, false, false).is_err());
    }
}
