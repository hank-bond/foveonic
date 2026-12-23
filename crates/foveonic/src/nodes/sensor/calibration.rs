//! Resolves metadata-derived calibration, white balance, camera color, and image geometry.
//!
//! Spatial-table selection, shading geometry, and ISO scaling follow Foveonic's metadata preparation.

use super::areas::rectangle;
use crate::graph::{
    contract::{
        BlackLevels, Builder, CalibratedLayers, Histogram, Image, In, Kind, Out, PreparedNode,
        ReadBinding, Run, SensorLayers, Table, TableSlot, Uniform, UniformSlot, WriteBinding,
    },
    SupportRule::{Global, Pointwise},
    Window::Whole,
};
use crate::{
    color_space::ColorSpace,
    gpu::Context,
    render::WorkingGrid,
    source::{Metadata, Result},
};
use foveonic_engine::Geometry::{Fixed, Inherited};

pub(crate) const BLACK_CHANNELS: u32 = 3;
pub(crate) const HISTOGRAM_BINS: u32 = 4096;
pub(crate) const BLACK_LEVELS_BYTES: u64 = BLACK_CHANNELS as u64 * size_of::<f32>() as u64;
pub(crate) const HISTOGRAM_BYTES: u64 =
    BLACK_CHANNELS as u64 * HISTOGRAM_BINS as u64 * size_of::<u32>() as u64;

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

#[derive(Clone, Debug, foveonic_derive::NodeParameters)]
pub struct Calibration {
    pub params: CalibrationParams,
    pub grid_values: crate::recipe::Shared<f32>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ColorParams {
    pub source: [u32; 4],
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

/// The recipe derives the gains entirely from this white balance and the photograph.
pub(crate) fn key(white_balance: &str) -> crate::recipe::Key {
    crate::recipe::Key::default().slice(white_balance.as_bytes())
}

pub fn prepare(metadata: &Metadata, wb: &str, gains: [f32; 3]) -> Result<Calibration> {
    let aperture: f32 = metadata
        .record
        .properties
        .get("APERTURE")
        .ok_or("missing aperture")?
        .parse()?;
    let tables = super::spatial_tables::prepare(metadata, aperture)?;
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

mod histogram {
    use super::CalibrationParams as Params;
    crate::gpu::bindings!(sensor::black);
}

mod calibrate {
    use super::CalibrationParams;
    crate::gpu::bindings!(sensor::calibrate);
}

pub(crate) const BLACK_GRID: foveonic_engine::Geometry = Fixed([1, BLACK_CHANNELS]);

/// Row Guard and Multiscale filter native sensor codes before calibration
/// or pooled calibrated values after it.
#[derive(Clone, Copy)]
pub(crate) enum Layers {
    Native,
    Calibrated,
}

impl Kind for Layers {
    type Element = f32;
    fn data(self) -> crate::graph::DataType {
        match self {
            Self::Native => SensorLayers.data(),
            Self::Calibrated => CalibratedLayers.data(),
        }
    }
}

pub(crate) struct BlackPorts {
    params: UniformSlot<Self, CalibrationParams>,
    pub input: In<Self, SensorLayers>,
    pub levels: Out<Self, BlackLevels>,
    pub histogram: Out<Self, Histogram>,
}

impl crate::recipe::NodeParameters for CalibrationParams {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self)
    }
}

impl CalibrationParams {
    pub(crate) fn histogram(
        &self,
        gpu: &Context,
        params: &Uniform<Self>,
        pixels: ReadBinding<f32>,
        histogram: WriteBinding<u32>,
    ) {
        histogram::HistogramPass {
            pixels,
            histogram,
            params,
        }
        .dispatch_over(gpu, [self.source[2], 1]);
    }
}

pub(crate) fn black_mean(
    gpu: &Context,
    params: &Uniform<CalibrationParams>,
    histogram: ReadBinding<u32>,
    black: WriteBinding<f32>,
) {
    histogram::MeanPass {
        histogram,
        params,
        black,
    }
    .dispatch_over(gpu, [BLACK_CHANNELS, 1]);
}

impl PreparedNode for CalibrationParams {
    const DECLARES_SCRATCH: bool = true;
    type Ports = BlackPorts;
    type Output = (Option<Image<BlackLevels>>, Image<Histogram>);
    fn node_label(&self) -> &'static str {
        "submit black"
    }

    fn describe_ports(&self, b: &mut Builder<BlackPorts>) -> BlackPorts {
        b.require_extent([self.source[0], self.source[1]]);
        let ports = BlackPorts {
            params: b.uniform(),
            input: b.input(SensorLayers, Global, Whole),
            levels: b.output("black.levels", BlackLevels, BLACK_GRID),
            histogram: b.output(
                "black.histogram",
                Histogram,
                Fixed([HISTOGRAM_BINS, BLACK_CHANNELS]),
            ),
        };
        b.always_written(&ports.histogram);
        ports
    }

    fn execute(&self, ctx: &mut Run<BlackPorts>, p: BlackPorts) -> Result<Self::Output> {
        let mut histogram = ctx.zeroed(p.histogram, "Dark-shield histogram")?;
        let params = ctx.upload_uniform(p.params, self)?;
        self.histogram(
            ctx.gpu,
            &params,
            ctx.read(p.input).binding(),
            histogram.binding(),
        );
        let levels = if ctx.needed(&p.levels) {
            let mut black = ctx.output(p.levels)?;
            black_mean(ctx.gpu, &params, histogram.read(), black.binding());
            Some(black)
        } else {
            None
        };
        Ok((levels, histogram))
    }
}

struct CalibrationSlots<P> {
    grid: TableSlot<P, f32>,
    params: UniformSlot<P, CalibrationParams>,
}

impl Calibration {
    fn declare<P>(&self, b: &mut Builder<P>) -> CalibrationSlots<P> {
        CalibrationSlots {
            grid: b.table_slot("Spatial gain grids", self.grid_values.len()),
            params: b.uniform(),
        }
    }

    fn upload<P>(
        &self,
        ctx: &Run<P>,
        slots: CalibrationSlots<P>,
    ) -> Result<(Uniform<CalibrationParams>, Table<f32>)> {
        let grid = ctx.upload_declared(slots.grid, &self.grid_values)?;
        Ok((ctx.upload_uniform(slots.params, &self.params)?, grid))
    }
}

pub(super) struct WorkingCalibration<P> {
    calibration: CalibrationSlots<P>,
    clipping: TableSlot<P, u32>,
}

pub(super) struct WorkingTables {
    pub params: Uniform<CalibrationParams>,
    pub grid: Table<f32>,
    pub clipping: Table<u32>,
}

impl<P> WorkingCalibration<P> {
    pub fn declare(b: &mut Builder<P>, grid: WorkingGrid, c: &Calibration) -> Self {
        let [w, h] = grid.extent;
        let words = super::highlight::clipping_words(w as usize * h as usize);
        Self {
            calibration: c.declare(b),
            clipping: b.table_slot("Working-grid clipping evidence", words),
        }
    }

    pub fn upload(self, ctx: &Run<P>, grid: WorkingGrid, c: &Calibration) -> Result<WorkingTables> {
        let flags = super::highlight::clipping_flags(ctx, Some(grid))?;
        let clipping = ctx.upload_declared(self.clipping, &flags)?;
        let (params, grid) = c.upload(ctx, self.calibration)?;
        Ok(WorkingTables {
            params,
            grid,
            clipping,
        })
    }
}

pub(crate) struct CalibrationPorts {
    calibration: CalibrationSlots<Self>,
    pub layers: In<Self, SensorLayers>,
    pub black: In<Self, BlackLevels>,
    pub output: Out<Self, CalibratedLayers>,
}

impl PreparedNode for Calibration {
    const DECLARES_SCRATCH: bool = true;
    type Ports = CalibrationPorts;
    type Output = Image<CalibratedLayers>;
    fn node_label(&self) -> &'static str {
        "submit calibration"
    }

    fn describe_ports(&self, b: &mut Builder<CalibrationPorts>) -> CalibrationPorts {
        b.require_extent([self.params.source[0], self.params.source[1]]);
        CalibrationPorts {
            calibration: self.declare(b),
            layers: b.input(SensorLayers, Pointwise, Whole),
            black: b.input_grid(BlackLevels, BLACK_GRID, Global, Whole),
            output: b.output("calibration.layers", CalibratedLayers, Inherited),
        }
    }

    fn execute(
        &self,
        ctx: &mut Run<CalibrationPorts>,
        p: CalibrationPorts,
    ) -> Result<Self::Output> {
        let mut output = ctx.zeroed(p.output, "Calibrated sensor layers")?;
        let (params, grid) = self.upload(ctx, p.calibration)?;
        calibrate::Main {
            input_pixels: ctx.read(p.layers).binding(),
            black: ctx.read(p.black).binding(),
            grid_values: grid.binding(),
            calibration: &params,
            output_pixels: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}
