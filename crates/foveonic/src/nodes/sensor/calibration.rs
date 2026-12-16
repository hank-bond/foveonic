//! Resolves metadata-derived calibration, white balance, camera color, and image geometry.
//!
//! Gain factors, spatial-table selection, shading geometry, and ISO scaling follow Foveonic's metadata preparation.

use super::areas::rectangle;
use crate::{
    color_space::ColorSpace,
    source::{Metadata, Result},
};

pub(crate) const BLACK_CHANNELS: u32 = 3;
pub(crate) const HISTOGRAM_BINS: u32 = 4096;
pub(crate) const BLACK_LEVELS_BYTES: u64 = BLACK_CHANNELS as u64 * size_of::<f32>() as u64;
pub(crate) const HISTOGRAM_BYTES: u64 =
    BLACK_CHANNELS as u64 * HISTOGRAM_BINS as u64 * size_of::<u32>() as u64;

pub(crate) fn black_allocation(
    output_bytes: u64,
    return_histogram: bool,
) -> Option<crate::render::allocation::GpuAllocation> {
    use crate::render::allocation::{uploaded_bytes, GpuAllocation};

    let uniform = uploaded_bytes::<CalibrationParams>(1)?;
    // Levels always read the histogram, even when it stays private.
    let scratch = if return_histogram {
        uniform
    } else {
        uniform.checked_add(HISTOGRAM_BYTES)?
    };
    GpuAllocation::new(output_bytes, scratch)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CalibrationParams {
    pub source: [u32; 4],
    pub dark: [u32; 4],
    pub gains: [f32; 4],
    pub shading: [f32; 4],
    pub shading_geometry: [f32; 4],
    pub grids: [[u32; 4]; 3],
}

#[derive(Clone, Debug)]
pub struct Calibration {
    pub params: CalibrationParams,
    pub grid_values: crate::recipe::Shared<f32>,
}
impl Calibration {
    pub(crate) fn key(&self) -> crate::recipe::Key {
        crate::recipe::Key::pod(&self.params).join(self.grid_values.key())
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ColorParams {
    pub source: [u32; 4],
    pub matrix: [[f32; 4]; 3],
}

/// What the color kernel reads: the output's extent with its input's width,
/// the converted rectangle's corner in the input, and the matrix.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ColorUniform {
    pub source: [u32; 4],
    pub origin: [u32; 4],
    pub matrix: [[f32; 4]; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct EncodeParams {
    /// Optional output-to-storage affine rows. A nonzero fourth slot enables them.
    pub mapping: [[f32; 4]; 2],
    pub source: [u32; 4],
    pub crop: [u32; 4],
    pub output: [u32; 4],
}

/// Original sensor code saturation shared by working-grid clipping classifiers.
pub(crate) fn raw_white(metadata: &Metadata) -> Result<[f32; 3]> {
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

pub fn black(metadata: &Metadata) -> Result<CalibrationParams> {
    let dark = rectangle(metadata, metadata.record.extent.stored, "DarkShieldTop")?;
    let dark_count = (dark[2] - dark[0]) * (dark[3] - dark[1]);
    // Histogram sums use u32 and raw Merrill samples are twelve-bit integers.
    if !(3..=u32::MAX / 4095).contains(&dark_count) {
        return Err("unsupported dark-shield count".into());
    }
    Ok(CalibrationParams {
        source: [
            metadata.width() as u32,
            metadata.height() as u32,
            dark_count,
            0,
        ],
        dark,
        gains: [0.; 4],
        shading: [0.; 4],
        shading_geometry: [0.; 4],
        grids: [[0; 4]; 3],
    })
}

/// Names the one input of `prepare` besides the photograph.
pub(crate) fn key(white_balance: &str) -> crate::recipe::Key {
    crate::recipe::Key::default().slice(white_balance.as_bytes())
}

pub fn prepare(metadata: &Metadata, wb: &str) -> Result<Calibration> {
    let aperture: f32 = metadata
        .record
        .properties
        .get("APERTURE")
        .ok_or("missing aperture")?
        .parse()?;
    let tables = super::spatial_tables::prepare(metadata, aperture)?;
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
    let shading = metadata
        .lists
        .get("WhiteBalanceColorShadingFactor")
        .and_then(|list| list.get(wb))
        .filter(|key| metadata.matrix(key).is_some())
        .map(|key| metadata.fixed::<4>(key))
        .transpose()?
        .unwrap_or([0.; 4]);
    let [left, top, right, bottom] =
        super::merrill_areas::frame_with_whole_margin(metadata)?.map(|edge| edge as f32);
    let half_width = ((right - left) * 0.5).floor();
    let half_height = ((bottom - top) * 0.5).floor();
    let radius = half_width.hypot(half_height);
    if radius <= 0. || !radius.is_finite() {
        return Err("invalid shading geometry".into());
    }
    let black = black(metadata)?;
    let mut grid_values = Vec::new();
    let mut grids = [[0; 4]; 3];
    for (c, table) in tables.into_iter().enumerate() {
        grids[c] = [
            grid_values.len() as u32,
            table.width as u32,
            table.height as u32,
            0,
        ];
        grid_values.extend(table.values);
    }
    Ok(Calibration {
        params: CalibrationParams {
            source: black.source,
            dark: black.dark,
            gains: [gains[0], gains[1], gains[2], 0.],
            shading: shading.map(|v| v as f32),
            shading_geometry: [left + half_width, top + half_height, radius, 0.],
            grids,
        },
        grid_values: grid_values.into(),
    })
}

pub fn color(
    metadata: &Metadata,
    wb: &str,
    mode: &crate::nodes::color::color_mode::Settings,
) -> Result<ColorParams> {
    let key = metadata
        .lists
        .get("WhiteBalanceColorCorrections")
        .and_then(|list| list.get(wb))
        .ok_or("missing white-balance color matrix")?;
    let (_, processing_gain) = crate::noise::processing_gain(metadata)?;
    let matrix = mode.camera_matrix(
        metadata
            .fixed::<9>(key)?
            .map(|v| v * f64::from(processing_gain)),
    );
    if matrix.iter().any(|v| !v.is_finite()) {
        return Err("invalid camera color matrix".into());
    }
    Ok(ColorParams {
        source: [metadata.width() as u32, metadata.height() as u32, 0, 0],
        matrix: std::array::from_fn(|row| {
            [
                matrix[row * 3] as f32,
                matrix[row * 3 + 1] as f32,
                matrix[row * 3 + 2] as f32,
                0.,
            ]
        }),
    })
}

/// Encoding parameters that show an extent's window as the photograph.
pub fn encode(extent: &crate::source::Extent, space: ColorSpace) -> EncodeParams {
    let [width, height] = extent.shown();
    EncodeParams {
        mapping: [[0.; 4]; 2],
        source: [extent.stored[0], extent.stored[1], extent.orientation, 0],
        crop: extent.window,
        output: [width, height, space as u32, 0],
    }
}
