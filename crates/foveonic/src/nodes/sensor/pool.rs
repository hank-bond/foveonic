//! Pools corrected numerical signals with complete edge cells and categorical provenance.

use crate::gpu::shader::sensor::{pool, pool_mask};
#[cfg(test)]
use crate::{
    gpu::{Context, ReadGuard},
    profile::Profile,
};
use crate::{
    graph::{
        contract::{Builder, Image, In, Kind, Out, PreparedNode, Rewrite, Run},
        DataType, SupportRule, Window,
    },
    recipe::Key,
    render::Scale,
    source::Result,
};

mod layout {
    use super::Prepared as Params;
    crate::gpu::bindings!(sensor::pool);
    crate::gpu::bindings!(sensor::pool_mask);
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Signal {
    Rgb,
    Blue,
    Mask,
    Flags,
}
impl Signal {
    /// Masks and flags are byte masks (`byte_mask.rs`); means are 32-bit floats.
    pub(crate) fn is_byte_mask(self) -> bool {
        matches!(self, Self::Mask | Self::Flags)
    }
}

/// Independent-noise sigma after a complete d×d area mean. Edge cells can
/// contain fewer native samples. Native correction correlations are excluded.
pub(crate) fn independent_noise_std(scale: Scale) -> f32 {
    scale.factor()
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Prepared {
    shape: [u32; 4],
    // divisor, component count, mean/max/union/signed-mean, declared scale
    controls: [u32; 4],
    origin: [u32; 4],
    // First input sample read, then whether a window limits the input.
    start: [u32; 4],
}

impl Prepared {
    /// Means use only samples covered by the final partial cell. Mask coverage
    /// uses maximum and categorical flags use bitwise union.
    /// The divisor counts input samples per cell along each axis. Working scale
    /// belongs to the photograph, whose components can differ in resolution.
    pub(crate) fn new(
        extent: [u32; 2],
        divisor: u32,
        working_scale: Scale,
        signal: Signal,
    ) -> Result<Self> {
        if !divisor.is_power_of_two()
            || extent.contains(&0)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
        {
            return Err("invalid corrected-signal pooling geometry".into());
        }
        let logical = extent.map(|v| v.div_ceil(divisor));
        Ok(Self {
            shape: [extent[0], extent[1], logical[0], logical[1]],
            controls: [
                divisor,
                if matches!(signal, Signal::Rgb) { 3 } else { 1 },
                match signal {
                    Signal::Mask => 1,
                    Signal::Flags => 2,
                    _ => 0,
                },
                working_scale.divisor(),
            ],
            origin: [0, 0, logical[0], logical[1]],
            start: [0; 4],
        })
    }
    /// Pool only `window` of the input, in whole cells counted from its first
    /// sample. Samples left over past the last whole cell are not read, so no
    /// cell mixes the window with what lies beside it.
    pub(crate) fn window(
        extent: [u32; 2],
        window: [u32; 4],
        divisor: u32,
        working_scale: Scale,
        signal: Signal,
    ) -> Result<Self> {
        let mut pool = Self::new(extent, divisor, working_scale, signal)?;
        let [left, top, right, bottom] = window;
        if left >= right || top >= bottom || right > extent[0] || bottom > extent[1] {
            return Err("pooling window lies outside its input".into());
        }
        let cells = [(right - left) / divisor, (bottom - top) / divisor];
        if cells.contains(&0) {
            return Err("pooling window holds no whole cell".into());
        }
        pool.shape[2..].copy_from_slice(&cells);
        pool.origin[2..].copy_from_slice(&cells);
        pool.start = [left, top, 1, 0];
        Ok(pool)
    }
    /// Classic signed codes narrow once after the completed two-dimensional mean.
    pub(crate) fn with_signed_codes(mut self) -> Self {
        self.controls[2] = 3;
        self
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }
    pub(crate) fn with_extent(mut self, extent: [u32; 2]) -> Result<Self> {
        if extent
            .iter()
            .zip(self.logical_extent())
            .any(|(&extent, logical)| extent < logical)
            || u64::from(extent[0]) * u64::from(extent[1])
                > u64::from(u32::MAX) / u64::from(self.controls[1])
        {
            return Err("invalid corrected-signal padding".into());
        }
        self.shape[2..].copy_from_slice(&extent);
        Ok(self)
    }
    pub(crate) fn with_origin(mut self, origin: [u32; 2]) -> Self {
        self.origin[..2].copy_from_slice(&origin);
        self
    }
    pub(crate) fn working_scale(&self) -> Scale {
        Scale::new(self.controls[3]).expect("validated working scale")
    }
    pub(crate) fn logical_extent(&self) -> [u32; 2] {
        [self.origin[2], self.origin[3]]
    }
    pub(crate) fn output_extent(&self) -> [u32; 2] {
        [self.shape[2], self.shape[3]]
    }
    pub(crate) fn largest_cell_area(&self) -> u64 {
        self.extent()
            .into_iter()
            .map(|side| u64::from(side.min(self.controls[0])))
            .product()
    }
    pub(crate) fn valid_output_geometry(&self) -> bool {
        self.origin[..2]
            .iter()
            .zip(self.output_extent())
            .zip(self.logical_extent())
            .all(|((&origin, extent), logical)| {
                origin.checked_add(logical).is_some_and(|end| end <= extent)
            })
    }
    pub(crate) fn map_view(&self, mut view: crate::image::View) -> crate::image::View {
        let scale = Scale::new(self.controls[0]).expect("validated pooling divisor");
        if self.start[2] != 0 {
            // A windowed pool holds the photograph's whole cells and nothing else.
            let [width, height] = self.logical_extent();
            view.crop = [0, 0, width, height];
            view.extent = if matches!(view.rotation % 360, 90 | 270) {
                [height, width]
            } else {
                [width, height]
            };
        } else {
            view.crop = scale.bounds(view.crop);
            view.extent = scale.extent(view.extent);
        }
        for axis in 0..2 {
            view.crop[axis] += self.origin[axis];
            view.crop[axis + 2] += self.origin[axis];
        }
        view
    }
    pub(crate) fn signal(&self) -> Signal {
        match self.controls[2] {
            1 => Signal::Mask,
            2 => Signal::Flags,
            _ if self.controls[1] == 3 => Signal::Rgb,
            _ => Signal::Blue,
        }
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(self)
    }
    pub(crate) fn passes_through(self) -> bool {
        self.controls[0] == 1
            && self.output_extent() == self.extent()
            && self.origin[..2] == [0, 0]
            && self.start == [0; 4]
    }

    pub(crate) fn corrected(self) -> Corrected {
        let data = match self.signal() {
            Signal::Rgb => DataType::CorrectedSensorRgb,
            Signal::Blue => DataType::CorrectedSensorBlue,
            Signal::Mask | Signal::Flags => DataType::HighlightMask,
        };
        Pool {
            grid: self,
            samples: Samples(data),
        }
    }

    pub(crate) fn layers(self, data: DataType) -> Result<Layers> {
        if !matches!(self.signal(), Signal::Rgb)
            || !matches!(
                data,
                DataType::SensorLayers | DataType::CalibratedLayers | DataType::LinearRgb(_)
            )
        {
            return Err("pool requires triplet layers".into());
        }
        Ok(Pool {
            grid: self,
            samples: Samples(data),
        })
    }
}

// These share a dispatch but have different output names and cache identities.
pub type Corrected = Pool<false>;
pub type Layers = Pool<true>;

pub struct Pool<const LAYERS: bool> {
    grid: Prepared,
    samples: Samples,
}

impl<const LAYERS: bool> Pool<LAYERS> {
    pub(crate) fn grid(&self) -> &Prepared {
        &self.grid
    }
}

impl<const LAYERS: bool> crate::graph::contract::NodeIdentity for Pool<LAYERS> {
    fn node_key(&self, _: &str) -> Key {
        let key = self.grid.key();
        if LAYERS {
            key.slice(format!("{:?}", self.samples.0).as_bytes())
        } else {
            key
        }
    }

    fn account_node(&self, _: &mut crate::recipe::RetainedBytes) -> Option<()> {
        Some(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Samples(DataType);

impl Kind for Samples {
    type Element = u32;
    fn data(self) -> DataType {
        self.0
    }
}

pub(crate) enum Ports {
    Pass(Rewrite<Self, Samples>),
    Compute {
        input: In<Self, Samples>,
        output: Out<Self, Samples>,
    },
}

impl Ports {
    pub(crate) fn input(&self) -> &In<Self, Samples> {
        match self {
            Self::Pass(pair) => pair.input(),
            Self::Compute { input, .. } => input,
        }
    }

    pub(crate) fn output(&self) -> &Out<Self, Samples> {
        match self {
            Self::Pass(pair) => pair.output(),
            Self::Compute { output, .. } => output,
        }
    }
}

impl<const LAYERS: bool> PreparedNode for Pool<LAYERS> {
    fn node_label(&self) -> &'static str {
        if LAYERS {
            "reduce preview layers"
        } else {
            "pool corrected preview signals"
        }
    }
    type Ports = Ports;
    type Output = Image<Samples>;

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let samples = self.samples;
        let name = if LAYERS {
            "preview.layers"
        } else {
            "preview.corrected"
        };
        let geometry = foveonic_engine::Geometry::Fixed(self.grid.output_extent());
        if self.grid.passes_through() {
            Ports::Pass(b.rewrite(name, samples, geometry, SupportRule::Global, Window::Whole))
        } else {
            Ports::Compute {
                input: b.input(samples, SupportRule::Global, Window::Whole),
                output: b.output(name, samples, geometry),
            }
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let grid = &self.grid;
        if grid.extent() != ctx.extent {
            return Err("pool input extent mismatch".into());
        }
        let (input, output) = match ports {
            Ports::Pass(pair) => return ctx.forward(pair),
            Ports::Compute { input, output } => (ctx.read(input), output),
        };
        let bytes = self
            .samples
            .data()
            .byte_len(ctx.extent)
            .and_then(crate::graph::OutputBytes::exact);
        if bytes != Some(input.buffer().size()) || !grid.valid_output_geometry() {
            return Err("corrected-signal pooling input or origin geometry mismatch".into());
        }
        let uniform = ctx.gpu.uniform(grid)?;
        let mut output = ctx.zeroed(output, "Pooled working signal")?;
        // Each edge cell fills its halo, so dispatch over logical cells.
        ctx.gpu.dispatch_unary_image(
            if grid.signal().is_byte_mask() {
                pool_mask::POOL_MASK
            } else {
                pool::POOL_SIGNAL
            },
            input.buffer(),
            &uniform,
            output.write(),
            grid.logical_extent(),
            ctx.profile,
        )?;
        Ok(output)
    }
}

#[cfg(test)]
pub(crate) fn apply(
    gpu: &Context,
    input: &ReadGuard,
    prepared: &Prepared,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let result = crate::graph::contract::run_for_test(
        gpu.executor(),
        "PoolSignal",
        &prepared.corrected(),
        prepared.extent(),
        &[input],
        profile,
    )?;
    Ok(result.buffer().clone())
}

#[cfg(test)]
#[path = "pool_test.rs"]
mod tests;
