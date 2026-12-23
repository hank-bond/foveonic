//! Prepares Quattro reconstruction, luminance filtering and residual detail on native or preview grids.

use crate::{
    graph::{
        contract::{Detail, Mask, OutputId, UnsignedCodeRgb},
        Graph,
    },
    nodes::color::{blue_guided_reconstruct, histogram_bilateral, residual_finish},
    render::ProcessingQuality,
    source::{Metadata, Result},
};

// The ordinary helper replaces its blue variance model with these Double terms.
#[allow(clippy::approx_constant)] // Calibrated noise coefficient, not LOG10_E.
const BLUE_VARIANCE: [f64; 3] = [20.843, 0.4342, 8e-7];
const CHROMA_RESIDUAL_SUPPRESSION: f32 = 0.3;
const BASE_SHARP_THRESHOLD: f32 = 16.;
// Recovered ISO threshold decay. HIGH uses log2 and LOW uses natural log.
const DETAIL_ISO_CURVATURE: f32 = 15.;
const DETAIL_ISO_NORMALIZATION: f32 = 36.;
// Smooth/Crisp presets select these ordinary single-input residual powers.
const RESIDUAL_POWERS: [f32; 7] = [0., 0., 0., 0., 1., 1.25, 1.5];
const BLUE_FILTER_KERNEL: u32 = 11;
const SPEED_BLUE_FILTER_KERNEL: u32 = 7;
const FULL_BLUE_FILTER_ISO: f64 = 800.;
const BLUE_FILTER_RANGE_CUTOFF: f32 = 0.25;
const BLUE_FILTER_STRENGTHS: [f32; 5] = [0.2, 0.125, 0.1, 0.075, 0.05];
// Native Stage2B output-code normalization, independent of the sensor ISO gain.
const DP_BLUE_CODE_WHITE: f32 = 13000.;
const SD_BLUE_CODE_WHITE: f32 = 9000.;
const BLUE_BLEND_LENGTH: usize = 16384;
const BLUE_BLEND_KNOTS: [usize; 15] = [
    0, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384,
];
const BLUE_BLEND_POINTS: [[f64; 15]; 4] = [
    [
        0.33, 0.33, 0.33, 0.33, 0.33, 0.33, 0.33, 0.33, 0.34, 0.34, 0.36, 0.39, 0.43, 0.46, 0.46,
    ],
    [
        0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.51, 0.52, 0.53, 0.56, 0.6, 0.66, 0.7, 0.7,
    ],
    [
        0.62, 0.62, 0.62, 0.62, 0.62, 0.62, 0.62, 0.63, 0.64, 0.66, 0.69, 0.74, 0.82, 0.87, 0.87,
    ],
    [
        0.72, 0.72, 0.72, 0.72, 0.72, 0.72, 0.72, 0.73, 0.74, 0.76, 0.8, 0.86, 0.94, 1., 1.,
    ],
];

/// The native luminance presets and an independent residual-detail multiplier.
#[derive(Clone, Copy, Debug)]
pub(super) struct Controls {
    pub luma: u8,
    pub detail: f32,
    pub residual_level: u8,
    pub grid: super::WorkingGrid,
    pub quality: ProcessingQuality,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            luma: 0,
            detail: 1.,
            residual_level: 6,
            grid: super::WorkingGrid::NATIVE,
            quality: ProcessingQuality::Quality,
        }
    }
}

pub(super) struct Prepared {
    pub reconstruct: blue_guided_reconstruct::Prepared,
    pub finish: residual_finish::Params,
}
impl Prepared {
    pub(super) fn with_extent(mut self, extent: [u32; 2]) -> Result<Self> {
        if !self.reconstruct.doubles_output() || extent.iter().any(|v| !v.is_multiple_of(2)) {
            return Err("regional reconstruction requires a full, even working grid".into());
        }
        self.reconstruct = self.reconstruct.with_extent(extent.map(|v| v / 2))?;
        self.finish = self.finish.with_extent(extent)?;
        Ok(self)
    }
}

/// Detail follows capture ISO independently of sensor scaling. Zero luminance
/// skips blue filtering for ordinary non-Portrait modes. Portrait retains its
/// separate adaptive blend even at zero.
pub(super) fn prepare(metadata: &Metadata, controls: Controls, mode: &str) -> Result<Prepared> {
    let capture_iso = capture_iso(metadata)?;
    let output_extent = super::output_grid(metadata, controls.grid)?.extent;
    let iso_gain = (capture_iso / 100.) as f32;
    let low = metadata.is_quattro_low();
    let (sharp_threshold, adaptive) = detail_controls(iso_gain, controls, mode == "Portrait", low)?;
    let sharp_threshold = sharp_threshold
        * super::pool_noise_energy(metadata.record.extent.stored, controls.grid).sqrt() as f32;
    // Standard's zero-level adaptive blend discards the filtered plane.
    // Portrait retains a nonzero blend at level zero, so filtering is required.
    let blend = if controls.luma == 0 && mode != "Portrait" {
        None
    } else {
        Some(blue_blend_table(
            controls.luma,
            iso_gain,
            mode == "Portrait",
        ))
    };
    Ok(Prepared {
        reconstruct: prepare_reconstruction(metadata, controls, capture_iso, blend)?,
        finish: residual_finish::Params::new(
            output_extent,
            iso_gain,
            sharp_threshold,
            0,
            adaptive,
            1.,
        )?,
    })
}

pub(super) fn capture_iso(metadata: &Metadata) -> Result<f64> {
    if !super::defects::supported(metadata) {
        return Err("reconstruction preparation requires supported Quattro input".into());
    }
    let iso = metadata.scalar("CaptureISO")?;
    if !iso.is_finite() || iso <= 0. {
        return Err("invalid reconstruction capture ISO".into());
    }
    Ok(iso)
}

/// A supplied blend table enables blue filtering independently of the slider's
/// numerical level. The caller selects the source response, including level zero.
pub(super) fn prepare_reconstruction(
    metadata: &Metadata,
    controls: Controls,
    capture_iso: f64,
    blend: Option<Vec<f32>>,
) -> Result<blue_guided_reconstruct::Prepared> {
    let step = controls.luma;
    let grid = controls.grid;
    let output_extent = super::output_grid(metadata, grid)?.extent;
    let color_extent = super::color_grid(metadata, grid)?.extent;
    let energy = super::pool_noise_energy(metadata.record.extent.stored, grid);
    let noise = BLUE_VARIANCE.map(|v| v * energy);
    let kernel = |native: u32, sampling: super::WorkingGrid| {
        if sampling.is_native() {
            native
        } else {
            ((native / 2).div_ceil(sampling.divisor()).max(1) * 2 + 1).min(31)
        }
    };
    if super::same_resolution(metadata, grid) {
        let iso_gain = (capture_iso / 100.) as f32;
        let filter = blend
            .map(|adaptive| {
                let strengths = if iso_gain >= 8. {
                    [0.2, 0.5, 1., 1.2, 2.]
                } else {
                    [0.2, 1., 2., 3., 4.]
                };
                crate::nodes::color::scalar_bilateral::Prepared::new(
                    color_extent,
                    // LOW-size support follows the R/G sampling pitch.
                    kernel(5, super::color_scale(metadata, grid)),
                    noise,
                    strengths[usize::from(step)],
                    BLUE_FILTER_RANGE_CUTOFF,
                    low_intensity(step)?,
                    adaptive,
                    if super::calibration::is_interchangeable(metadata) {
                        SD_BLUE_CODE_WHITE
                    } else {
                        DP_BLUE_CODE_WHITE
                    },
                )
            })
            .transpose()?;
        return blue_guided_reconstruct::Prepared::native_size(color_extent, noise, filter);
    }
    let mut window = kernel(BLUE_FILTER_KERNEL, grid);
    if controls.quality == ProcessingQuality::Speed && capture_iso < FULL_BLUE_FILTER_ISO {
        window = window.min(SPEED_BLUE_FILTER_KERNEL);
    }
    let filter = blend
        .map(|table| {
            histogram_bilateral::Prepared::new(
                output_extent,
                window,
                noise,
                BLUE_FILTER_STRENGTHS[usize::from(step)],
                BLUE_FILTER_RANGE_CUTOFF,
                table,
                if super::calibration::is_interchangeable(metadata) {
                    SD_BLUE_CODE_WHITE
                } else {
                    DP_BLUE_CODE_WHITE
                },
            )
        })
        .transpose()?;
    blue_guided_reconstruct::Prepared::new(color_extent, CHROMA_RESIDUAL_SUPPRESSION, noise, filter)
        .map(|prepared| prepared.with_adaptive_range(super::tiger::supported(metadata)))
}

/// LOW keeps the native one-to-one working scale. Its scalar worker selects
/// these variance weights by the reversed code value, independently of blending.
fn low_intensity(step: u8) -> Result<Vec<f32>> {
    let gain = *([0.5_f32, 0.8, 1., 1.15, 1.4]
        .get(usize::from(step))
        .ok_or("invalid LOW luminance step")?);
    let mut points = [1.5_f64; 15];
    points[11] = f64::from(1.3_f32);
    points[12] = 1.125;
    points[13] = 1.;
    points[14] = 1.;
    if step != 2 {
        let gain = f64::from(gain / 1.5);
        points[..11].fill((1.5 / gain).clamp(f64::from(0.1_f32), 3.));
        points[11] = (f64::from(1.3_f32) / gain).clamp(f64::from(0.1_f32), 3.);
        points[12] = (1.125 / gain).clamp(f64::from(0.1_f32), 3.);
        points[13] = (1. / gain).clamp(f64::from(0.1_f32), 3.);
    }
    Ok(interpolate_blend(points))
}

fn blue_blend_table(step: u8, iso_gain: f32, portrait: bool) -> Vec<f32> {
    if iso_gain < 1. {
        // Below reference ISO the caller selects its constant-alpha blend.
        return vec![[0., 0.425, 0.55, 0.725, 0.9][usize::from(step)]; BLUE_BLEND_LENGTH];
    }
    // Portrait uses a separate blend shape. Its gain comes from the ordinary
    // HI level table, independent of capture ISO and residual-detail strength.
    let points = if portrait {
        let gain = f64::from([0.5_f32, 0.8, 1., 1.15, 1.4][usize::from(step)]);
        std::array::from_fn(|index| {
            (gain
                * if index < 6 {
                    0.7
                } else if index < 8 {
                    0.6
                } else {
                    0.5
                })
            .clamp(f64::from(0.1_f32), 1.)
        })
    } else {
        BLUE_BLEND_POINTS[usize::from(step - 1)]
    };
    interpolate_blend(points)
}

pub(super) fn interpolate_blend(points: [f64; 15]) -> Vec<f32> {
    let mut result = vec![0.; BLUE_BLEND_LENGTH];
    for segment in 0..14 {
        let start = BLUE_BLEND_KNOTS[segment];
        let end = BLUE_BLEND_KNOTS[segment + 1];
        let delta = (points[segment + 1] - points[segment]) as f32;
        let origin = points[segment] as f32;
        for (index, value) in result.iter_mut().enumerate().take(end).skip(start) {
            let position = ((index - start) as f64 / (end - start) as f64) as f32;
            *value = position.mul_add(delta, origin);
        }
    }
    result[BLUE_BLEND_LENGTH - 1] = points[14] as f32;
    result
}

fn detail_controls(
    iso_gain: f32,
    controls: Controls,
    portrait: bool,
    low_resolution: bool,
) -> Result<(f32, f32)> {
    if !iso_gain.is_finite()
        || iso_gain <= 0.
        || controls.luma > 4
        || controls.residual_level > 6
        || !controls.detail.is_finite()
        || controls.detail < 0.
    {
        return Err("invalid reconstruction noise or detail controls".into());
    }
    // LOW uses its natural-log threshold and half-strength detail. HIGH
    // retains its logarithm-base-two response at every working scale.
    // Keep each expression's evaluation order for the reviewed integer output.
    let log_iso = iso_gain.log2();
    let mut sharp = if low_resolution {
        (BASE_SHARP_THRESHOLD
            - DETAIL_ISO_CURVATURE * iso_gain.ln().powi(2) / DETAIL_ISO_NORMALIZATION)
            / 2.
    } else {
        ((log_iso * -DETAIL_ISO_CURVATURE) * log_iso) / DETAIL_ISO_NORMALIZATION
            + BASE_SHARP_THRESHOLD
    };
    sharp *= [1., 1., 1.2, 1.5, 2.][usize::from(controls.luma)];
    if iso_gain >= 8. && !low_resolution {
        sharp *= 1.5;
    }
    let ramp = (iso_gain - 1.).mul_add(-0.125, 1.);
    let adaptive_base = 0.3_f32.mul_add(ramp, 1.1).max(1.1);
    let mut power = RESIDUAL_POWERS[usize::from(controls.residual_level)] * controls.detail;
    if iso_gain > 8. || portrait {
        power *= 0.75;
    }
    let mut power = f64::from(power);
    if portrait || (iso_gain >= 8. && power > f64::from(1.3_f32)) {
        power /= f64::from(1.1401755_f32);
    }
    let base = if iso_gain > 16. {
        1.
    } else {
        f64::from(adaptive_base)
    };
    let adaptive = power.mul_add(base - 1., 1.) as f32;
    Ok((sharp, adaptive))
}

/// The caller supplies the current shaded planes; this builder never infers
/// which earlier cached image happens to own their storage.
pub(super) fn build(
    graph: &mut Graph,
    signals: &super::stage2::Signals,
    highlight_mask: OutputId<Mask>,
    prepared: Prepared,
    view: crate::image::View,
    wait_for_reconstruction: bool,
) -> Result<(OutputId<UnsignedCodeRgb>, OutputId<Detail>)> {
    let double_mask = prepared.reconstruct.doubles_output();
    let node = graph.connect(std::sync::Arc::new(prepared.reconstruct), "", |p| {
        Ok([
            p.guide.bind(signals.filtered),
            p.preprocessed.bind(signals.calibrated),
            p.color.bind(signals.processed),
            p.blue.bind(signals.blue),
        ])
    })?;
    let reconstructed = node.id(&node.ports.rgb)?;
    let residual = node.id(&node.ports.residual)?;
    graph.set_view(reconstructed.index(), view);
    graph.set_view(residual.index(), view);
    let detail_params = if double_mask {
        prepared.finish.with_half_size_mask()
    } else {
        prepared.finish
    };
    let node = graph.connect(detail_params, "", |p| {
        Ok([
            p.rgb.bind(reconstructed),
            p.gain.bind(residual),
            p.mask.bind(highlight_mask),
        ])
    })?;
    let detail = node.id(&node.ports.output)?;
    let node = graph.connect(
        residual_finish::Rgb {
            params: prepared.finish,
            wait_for_reconstruction,
        },
        "",
        |p| Ok([p.rgb.input().bind(reconstructed), p.gain.bind(residual)]),
    )?;
    let rgb = node.id(node.ports.rgb.output())?;
    graph.set_view(detail.index(), view);
    graph.set_view(rgb.index(), view);
    Ok((rgb, detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regional_reconstruction_requires_doubled_output() {
        let full =
            blue_guided_reconstruct::Prepared::new([12, 12], 0.3, BLUE_VARIANCE, None).unwrap();
        let fast =
            blue_guided_reconstruct::Prepared::same_size([12, 12], BLUE_VARIANCE, None).unwrap();
        let low =
            blue_guided_reconstruct::Prepared::native_size([12, 12], BLUE_VARIANCE, None).unwrap();
        for reconstruct in [full, fast, low] {
            let doubled = reconstruct.doubles_output();
            let finish =
                residual_finish::Params::new(reconstruct.output_extent(), 1., 16., 0, 1., 1.)
                    .unwrap();
            let resized = Prepared {
                reconstruct,
                finish,
            }
            .with_extent([16, 18]);
            if doubled {
                assert_eq!(resized.unwrap().reconstruct.output_extent(), [16, 18]);
            } else {
                assert!(resized.is_err());
            }
        }
    }

    #[test]
    fn detail_controls_follow_capture_iso_and_preserve_the_unit_route() {
        let unit_adaptive = (f64::from(0.3_f32.mul_add(1., 1.1)) - 1.).mul_add(1.5, 1.) as f32;
        assert_eq!(
            detail_controls(1., Controls::default(), false, false).unwrap(),
            (16., unit_adaptive)
        );
        // Independent actual ISO800 request: SensorISO400, CaptureISO800.
        assert_eq!(
            detail_controls(8., Controls::default(), false, false).unwrap(),
            (18.375, 1.1808933)
        );
        assert_eq!(
            detail_controls(32., Controls::default(), false, false)
                .unwrap()
                .1,
            1.
        );
        assert!(detail_controls(0., Controls::default(), false, false).is_err());
    }
    #[test]
    fn luminance_and_residual_detail_have_independent_controls() {
        // The independent ordinary HI setter fixture at ISO gain one and
        // half-position luminance selects step two and threshold 19.2.
        let selected = Controls {
            luma: 2,
            detail: 1.,
            residual_level: 6,
            grid: super::super::WorkingGrid::NATIVE,
            quality: ProcessingQuality::Quality,
        };
        let (threshold, adaptive) = detail_controls(1., selected, false, false).unwrap();
        assert_eq!(threshold, 19.2);
        let without_detail = detail_controls(
            1.,
            Controls {
                detail: 0.,
                ..selected
            },
            false,
            false,
        )
        .unwrap();
        assert_eq!(without_detail, (threshold, 1.));
        assert!(adaptive > without_detail.1);
        assert!(detail_controls(
            1.,
            Controls {
                luma: 5,
                detail: 1.,
                residual_level: 6,
                grid: super::super::WorkingGrid::NATIVE,
                quality: ProcessingQuality::Quality,
            },
            false,
            false
        )
        .is_err());
        assert!(detail_controls(
            1.,
            Controls {
                luma: 0,
                detail: f32::NAN,
                residual_level: 6,
                grid: super::super::WorkingGrid::NATIVE,
                quality: ProcessingQuality::Quality,
            },
            false,
            false
        )
        .is_err());
    }
}
