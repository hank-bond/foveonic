//! Prepares local contrast and adaptive sharpening on native or working sensor grids.
use super::WorkingGrid;
use crate::{
    nodes::finish::{proportional_sharpen, wavelet_contrast},
    source::{Metadata, Result},
};
const LCE_PADDING_ALIGNMENT: u32 = 128;
const LCE_RELATIVE_BOUND: f32 = 0.35;
const LOWEST_UNSHARP_BASE: f32 = 0.15;
const LOWEST_UNSHARP_MIX: f32 = 0.3;
// LOW uses a 0.12 wavelet base instead of 0.15 and a sqrt(0.5) sharpening gain.
const LOW_LOWEST_UNSHARP_SCALE: f32 = 0.8;
pub(super) const LOW_SHARPEN_SCALE: f32 = std::f32::consts::FRAC_1_SQRT_2;
const HIGH_BOX_RADII: [u32; 2] = [7, 3];
const LOW_BOX_RADII: [u32; 2] = [3, 2];
const BOX_STRENGTHS: [f32; 2] = [0.2, 0.1];
const LOWEST_GAUSSIAN_VARIANCE: f64 = 9.;
const SHARPEN_DETAIL_LIMIT: f32 = 2000.;
const SHARPEN_LUMA_LIMIT: f32 = 0.35;
const ADAPTIVE_TABLE_LENGTH: usize = 16384;
const DETAIL_LIMITS: [f32; 6] = [100., 100., 100., 100., 25., 25.];
const DETAIL_SLOPES: [f32; 6] = [0.5, 0.55, 0.6, 0.6, 0.7, 0.8];
const LEVEL_FACTORS: [f32; 7] = [0.5333, 0.6667, 0.8667, 1., 1.3, 1.6, 2.];
const SHARPEN_TAILS: [[f64; 4]; 7] = [
    [1., 1., 1., 1.],
    [1.04, 1.05, 1.11, 1.04],
    [1.06, 1.11, 1.25, 1.1],
    [1.08, 1.16, 1.4, 1.16],
    [1.1, 1.21, 1.56, 1.23],
    [1.11, 1.27, 1.73, 1.31],
    [1.13, 1.32, 1.91, 1.39],
];
const KNOT_POSITIONS: [usize; 15] = [
    0, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384,
];
fn extent(metadata: &Metadata, grid: WorkingGrid) -> Result<[u32; 2]> {
    if !super::defects::supported(metadata) {
        return Err("Stage3 requires supported Quattro controls".into());
    }
    Ok(super::output_grid(metadata, grid)?.extent)
}
fn lce_crop(metadata: &Metadata, grid: WorkingGrid) -> Result<[u32; 4]> {
    let area = super::calibration::recorded_window(metadata)?;
    Ok(super::output_grid(metadata, grid)?.filter_bounds(area))
}
pub(super) fn prepare_lce(
    metadata: &Metadata,
    level: usize,
    mode: &str,
    lowest_factor: Option<f32>,
    grid: WorkingGrid,
) -> Result<wavelet_contrast::Prepared> {
    let extent = extent(metadata, grid)?;
    let gains = wavelet_contrast::level_gains(level, mode == "Portrait")?;
    let prepared = wavelet_contrast::Prepared::new(
        extent,
        extent.map(|v| v.div_ceil(LCE_PADDING_ALIGNMENT) * LCE_PADDING_ALIGNMENT),
        lce_crop(metadata, grid)?,
        std::array::from_fn(|i| wavelet_contrast::BandControl {
            gain: gains[i],
            limit: DETAIL_LIMITS[i],
            slope: DETAIL_SLOPES[i],
        }),
        lowest_kernel(
            level,
            mode == "Portrait",
            lowest_factor,
            metadata.is_quattro_low(),
        )?,
        LCE_RELATIVE_BOUND,
    )?;
    prepared.on_sensor_scale(grid.divisor())
}
fn lowest_kernel(
    level: usize,
    portrait: bool,
    supplied_factor: Option<f32>,
    low_resolution: bool,
) -> Result<[f32; 9]> {
    let factor = supplied_factor.unwrap_or(
        *LEVEL_FACTORS
            .get(level)
            .ok_or("unsupported local contrast level")?,
    );
    if !factor.is_finite() || factor <= 0. {
        return Err("invalid lowest-band contrast factor".into());
    }
    let base = if portrait {
        LOWEST_UNSHARP_BASE * 0.8
    } else {
        LOWEST_UNSHARP_BASE
    };
    let base = if low_resolution {
        base * LOW_LOWEST_UNSHARP_SCALE
    } else {
        base
    };
    let amount = (base * LOWEST_UNSHARP_MIX) * factor;
    let gaussian: [f32; 9] = std::array::from_fn(|i| {
        let y = i as i32 / 3 - 1;
        let x = i as i32 % 3 - 1;
        ((-0.5 * f64::from(y * y) / LOWEST_GAUSSIAN_VARIANCE).exp()
            * (-0.5 * f64::from(x * x) / LOWEST_GAUSSIAN_VARIANCE).exp()) as f32
    });
    let total = gaussian.iter().fold(0_f32, |sum, v| sum + v);
    let mut kernel = gaussian.map(|v| -amount * (v / total));
    let center = (amount + 1.) + kernel[4];
    kernel[4] = center;
    Ok(kernel)
}
fn sharpening_table(level: usize, iso_gain: f32, base: f32) -> Result<Vec<f32>> {
    let [a, b, c, d] = *SHARPEN_TAILS
        .get(level)
        .ok_or("unsupported sharpening level")?;
    let mut knots = [1_f64; 15];
    knots[7] = a;
    knots[8] = b;
    knots[9..14].fill(c);
    let logarithm = f64::from(iso_gain.log2());
    let variance = logarithm * logarithm / 36. + 1.;
    let base = f64::from(base);
    for value in &mut knots[..14] {
        *value = if base < 0. {
            *value * 1.15 * base.mul_add(0.5, 1.)
        } else {
            variance.mul_add(base, *value * 1.15)
        };
    }
    knots[14] = if base < 0. {
        base.mul_add(0.5, 1.) * d * 0.5
    } else {
        variance.mul_add(base, d * 0.5)
    };
    let mut table = vec![0.; ADAPTIVE_TABLE_LENGTH];
    for segment in 0..14 {
        let first = KNOT_POSITIONS[segment];
        let last = KNOT_POSITIONS[segment + 1];
        let delta = (knots[segment + 1] - knots[segment]) as f32;
        let origin = knots[segment] as f32;
        for (index, value) in table.iter_mut().enumerate().take(last).skip(first) {
            let position = ((index - first) as f64 / (last - first) as f64) as f32;
            *value = position.mul_add(delta, origin);
        }
    }
    table[ADAPTIVE_TABLE_LENGTH - 1] = knots[14] as f32;
    Ok(table)
}
pub(super) fn prepare_sharpen(
    metadata: &Metadata,
    level: usize,
    base: f32,
    preserve_dark: bool,
    grid: WorkingGrid,
) -> Result<proportional_sharpen::Prepared> {
    let iso_gain = capture_iso_gain(metadata)?;
    let log_iso = iso_gain.log2();
    let absolute_limit = ((log_iso * log_iso) * 8000.) / 36. + SHARPEN_DETAIL_LIMIT;
    proportional_sharpen::Prepared::new(
        extent(metadata, grid)?,
        // The ordinary wrapper leaves SharpData's mode string empty. Its
        // standalone initializer supports Portrait, but this caller does not
        // select that branch. Portrait still changes LCE and reconstruction.
        sharpening_table(level, iso_gain, base)?,
        iso_gain,
        absolute_limit,
        SHARPEN_LUMA_LIMIT,
        (if metadata.is_quattro_low() {
            LOW_SHARPEN_SCALE
        } else {
            1.
        }) * grid.factor().sqrt(),
        preserve_dark,
    )
}
/// Ordinary single-input color sharpening follows the same base as the
/// proportional table. Portrait and high ISO reduce its caller amount.
pub(super) fn color_sharpen_amount(metadata: &Metadata, mode: &str, base: f32) -> Result<f32> {
    let iso_gain = capture_iso_gain(metadata)?;
    let caller_amount = if mode == "Portrait" || iso_gain >= 8. {
        0.5_f32
    } else {
        1.
    };
    let base = f64::from(base);
    let scale = if metadata.is_quattro_low() {
        LOW_SHARPEN_SCALE
    } else {
        1.
    };
    Ok(((base + base * 0.5 * f64::from(caller_amount)) as f32 / iso_gain.sqrt()) * scale)
}

fn capture_iso_gain(metadata: &Metadata) -> Result<f32> {
    let gain = (metadata.scalar("CaptureISO")? / 100.) as f32;
    if !gain.is_finite() || gain <= 0. {
        return Err("invalid spatial-appearance ISO gain".into());
    }
    Ok(gain)
}

pub(super) fn uses_box_contrast(metadata: &Metadata) -> Result<bool> {
    Ok(capture_iso_gain(metadata)? >= 8.)
}

pub(super) fn prepare_box_contrast(
    metadata: &Metadata,
    level: usize,
    grid: WorkingGrid,
) -> Result<crate::nodes::finish::box_contrast::Prepared> {
    if level > 6 {
        return Err("unsupported local contrast level".into());
    }
    let control = level as f32 / 3.;
    let native = if metadata.is_quattro_low() {
        LOW_BOX_RADII
    } else {
        HIGH_BOX_RADII
    };
    let radii = native.map(|radius| radius.div_ceil(grid.divisor()).max(1));
    crate::nodes::finish::box_contrast::Prepared::new(
        extent(metadata, grid)?,
        std::array::from_fn(|i| (radii[i], control * BOX_STRENGTHS[i])),
        capture_iso_gain(metadata)?,
    )
}

// Pinned ordinary conversion globals. These are the reference implementation's
// RGB/XYZ matrices, before the packed-Lab white normalization in the node.
const RGB_TO_XYZ: [f64; 9] = [
    0.41239558896741424,
    0.3575834307637148,
    0.18049264738170157,
    0.21258623078559555,
    0.7151703037034108,
    0.07220049864333623,
    0.019297215491746945,
    0.11918386458084854,
    0.9504971251315798,
];
const XYZ_TO_RGB: [f64; 9] = [
    3.2406, -1.5372, -0.4986, -0.9689, 1.8758, 0.0415, 0.0557, -0.204, 1.057,
];
/// Independent spatial controls selected by the recipe.
#[derive(Clone, Copy)]
pub(super) struct Controls {
    pub contrast_level: usize,
    pub sharpen_level: usize,
    pub sharpen_base: f32,
    pub lowest_band_factor: Option<f32>,
    pub preserve_dark_detail: bool,
    pub grid: WorkingGrid,
    pub region: Option<[u32; 4]>,
}

/// Retain full physical planes here. Generic finishing owns the active crop.
/// Local contrast and sharpening have independently selected reference levels.
pub(super) fn build(
    graph: &mut crate::graph::Graph,
    metadata: &Metadata,
    rgb: usize,
    detail: usize,
    mode: &str,
    controls: Controls,
) -> Result<usize> {
    use crate::graph::Operation;
    let converted = build_contrast(graph, metadata, rgb, mode, controls)?;
    let prepared = prepare_sharpen(
        metadata,
        controls.sharpen_level,
        controls.sharpen_base,
        controls.preserve_dark_detail,
        controls.grid,
    )?;
    let prepared = if let Some(rect) = controls.region {
        prepared.with_extent([rect[2] - rect[0], rect[3] - rect[1]])?
    } else {
        prepared
    };
    graph.add(
        Operation::ProportionalSharpen(std::sync::Arc::new(prepared)),
        &[converted, detail],
    )
}

/// Composes the shared local-contrast operations before a supplied sharpening response.
pub(super) fn build_contrast(
    graph: &mut crate::graph::Graph,
    metadata: &Metadata,
    rgb: usize,
    mode: &str,
    controls: Controls,
) -> Result<usize> {
    use crate::{
        graph::Operation,
        nodes::color::packed_lab::{Direction, Prepared},
    };
    let extent = if let Some(rect) = controls.region {
        [rect[2] - rect[0], rect[3] - rect[1]]
    } else {
        extent(metadata, controls.grid)?
    };
    let converted = if uses_box_contrast(metadata)? {
        let prepared = prepare_box_contrast(metadata, controls.contrast_level, controls.grid)?;
        let prepared = if controls.region.is_some() {
            prepared.with_extent(extent)?
        } else {
            prepared
        };
        graph.add(
            Operation::BoxContrast(std::sync::Arc::new(prepared)),
            &[rgb],
        )?
    } else {
        let lab = graph.add(
            Operation::PackedLab(Prepared::new(extent, Direction::Forward, RGB_TO_XYZ)?),
            &[rgb],
        )?;
        let prepared = prepare_lce(
            metadata,
            controls.contrast_level,
            mode,
            controls.lowest_band_factor,
            controls.grid,
        )?;
        let prepared = if let Some(rect) = controls.region {
            prepared.on_region(rect)?
        } else {
            prepared
        };
        let adjusted = graph.add(
            Operation::WaveletContrast(std::sync::Arc::new(prepared)),
            &[lab],
        )?;
        graph.add(
            Operation::PackedLab(Prepared::new(extent, Direction::Inverse, XYZ_TO_RGB)?),
            &[adjusted],
        )?
    };
    Ok(converted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_lab_ports_require_explicit_conversion() {
        use crate::{
            graph::{DataType, Graph, Operation},
            nodes::color::packed_lab::{Direction, Prepared},
        };
        let mut graph = Graph::default();
        let rgb = graph
            .add(
                Operation::RenderedInput {
                    data: DataType::UnsignedCodeRgb,
                },
                &[],
            )
            .unwrap();
        assert!(graph
            .add(
                Operation::PackedLab(
                    Prepared::new([128, 128], Direction::Inverse, XYZ_TO_RGB).unwrap()
                ),
                &[rgb]
            )
            .is_err());
        let lab = graph
            .add(
                Operation::PackedLab(
                    Prepared::new([128, 128], Direction::Forward, RGB_TO_XYZ).unwrap(),
                ),
                &[rgb],
            )
            .unwrap();
        assert_eq!(graph.outputs[lab].data, DataType::PackedLabCodes);
        assert!(graph
            .add(
                Operation::PackedLab(
                    Prepared::new([128, 128], Direction::Forward, RGB_TO_XYZ).unwrap()
                ),
                &[lab]
            )
            .is_err());
    }
}
