//! Reconstructs code RGB from color histories and blue at matching or doubled output resolution.
//!
//! Signed guide values retain the reference signed16 wrap in Float32 storage.
//! GPU chroma-gate exponentiation can differ from native expf by one gain ULP;
//! whole-frame comparisons measure the resulting integer-code error explicitly.
//! The doubled route's physical margins use the nonnegative resized guide and
//! unit residual, independently of native allocation aliases.
use super::{histogram_bilateral, scalar_bilateral};
use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, In, InitialContents::Unspecified, LuminanceRatio,
            NodeIdentity, Out, PreparedNode, ReadBinding, Run, Scratch, Sensor, Slot, TableSlot,
            UniformSlot, UnsignedCodeRgb,
        },
        SupportRule::Global,
        Window::Whole,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Fixed;
use std::sync::Arc;

// Kept in the parameter key so same-size and doubled reconstruction never alias.
// Shader entry points are selected on the host. The flag is not a camera mode.
const SAME_SIZE_OUTPUT: f32 = 1.;
const NATIVE_SIZE_OUTPUT: f32 = 2.;
// Minimum accepted low-resolution side for the 5×5 reconstruction neighborhood.
const MIN_SIDE: u32 = 6;
// Four output pixels per input cell, with three Float32 components per output.
const OUTPUT_COMPONENTS_PER_CELL: u32 = 4 * 3;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    /// Chroma suppression, adaptive range flag, reserved, same-size-output flag.
    controls: [f32; 4],
    noise: [f32; 4],
    noise_low: [f32; 4],
}

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::blue_guided_reconstruct);
}

#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    spatial: Shared<[f32; 2]>,
    blue_filter: Option<BlueFilter>,
}

#[derive(Clone, Debug)]
enum BlueFilter {
    Histogram(histogram_bilateral::Prepared),
    Scalar(scalar_bilateral::Prepared),
}
impl BlueFilter {
    fn with_extent(self, extent: [u32; 2]) -> Result<Self> {
        Ok(match self {
            Self::Histogram(filter) => Self::Histogram(filter.with_extent(extent)?),
            Self::Scalar(filter) => Self::Scalar(filter.with_extent(extent)?),
        })
    }
    fn declare(&self, b: &mut Builder<Ports>) -> FilterWork {
        match self {
            Self::Histogram(filter) => FilterWork::Histogram(filter.declare(b)),
            Self::Scalar(filter) => FilterWork::Scalar(filter.declare(b)),
        }
    }
}

enum FilterWork {
    Histogram(histogram_bilateral::Work<Ports>),
    Scalar(scalar_bilateral::Work<Ports>),
}

impl FilterWork {
    fn apply(self, ctx: &mut Run<Ports>, input: ReadBinding<f32>) -> Result<Scratch<f32>> {
        match self {
            Self::Histogram(filter) => filter.apply(ctx, input),
            Self::Scalar(filter) => filter.apply(ctx, input),
        }
    }
}

impl Prepared {
    pub(crate) fn new(
        extent: [u32; 2],
        suppression: f32,
        noise: [f64; 3],
        blue_filter: Option<histogram_bilateral::Prepared>,
    ) -> Result<Self> {
        let [w, h] = extent;
        if w < MIN_SIDE
            || h < MIN_SIDE
            || u64::from(w) * u64::from(h)
                > u64::from(u32::MAX) / u64::from(OUTPUT_COMPONENTS_PER_CELL)
            || !suppression.is_finite()
            || !(0. ..=1.).contains(&suppression)
            || blue_filter
                .as_ref()
                .is_some_and(|filter| filter.extent() != [w * 2, h * 2])
            || noise
                .iter()
                .any(|v| !v.is_finite() || !(*v as f32).is_finite() || *v < 0.)
        {
            return Err("invalid blue-guided reconstruction controls".into());
        }
        let mut spatial = vec![];
        for (px, py) in [(false, false), (false, true), (true, false), (true, true)] {
            for y in -2..=2 {
                for x in -2..=2 {
                    let dx = x as f64 + if px { -0.25 } else { 0.25 };
                    let dy = y as f64 + if py { -0.25 } else { 0.25 };
                    let distance = dx.hypot(dy) as f32;
                    spatial.push([distance, (-distance).exp()]);
                }
            }
        }
        Ok(Self {
            params: Params {
                shape: [w, h, w * 2, h * 2],
                controls: [suppression, 0., 0., 0.],
                noise: [noise[0] as f32, noise[1] as f32, noise[2] as f32, 0.],
                noise_low: [
                    (noise[0] - f64::from(noise[0] as f32)) as f32,
                    (noise[1] - f64::from(noise[1] as f32)) as f32,
                    (noise[2] - f64::from(noise[2] as f32)) as f32,
                    0.,
                ],
            },
            spatial: spatial.into(),
            blue_filter: blue_filter.map(BlueFilter::Histogram),
        })
    }
    /// Average the doubled blue plane onto the color grid, then derive its
    /// residual against the guide and pack the existing color without upsampling.
    pub(crate) fn same_size(
        extent: [u32; 2],
        noise: [f64; 3],
        filter: Option<histogram_bilateral::Prepared>,
    ) -> Result<Self> {
        if filter
            .as_ref()
            .is_some_and(|filter| filter.extent() != extent)
        {
            return Err("same-size reconstruction filter geometry mismatch".into());
        }
        let mut value = Self::new(extent, 0., noise, None)?;
        value.params.controls[3] = SAME_SIZE_OUTPUT;
        value.blue_filter = filter.map(BlueFilter::Histogram);
        Ok(value)
    }
    /// Reconstruct from RGB and blue recorded on the same physical grid.
    pub(crate) fn native_size(
        extent: [u32; 2],
        noise: [f64; 3],
        filter: Option<scalar_bilateral::Prepared>,
    ) -> Result<Self> {
        if filter.as_ref().is_some_and(|f| f.extent() != extent) {
            return Err("native reconstruction filter extent mismatch".into());
        }
        let mut value = Self::same_size(extent, noise, None)?;
        value.params.controls[3] = NATIVE_SIZE_OUTPUT;
        value.blue_filter = filter.map(BlueFilter::Scalar);
        Ok(value)
    }
    pub(crate) fn with_adaptive_range(mut self, enabled: bool) -> Self {
        self.params.controls[1] = f32::from(u8::from(enabled));
        self
    }
    pub(crate) fn output_extent(&self) -> [u32; 2] {
        if !self.doubles_output() {
            self.extent()
        } else {
            self.extent().map(|v| v * 2)
        }
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(crate) fn blue_extent(&self) -> [u32; 2] {
        if self.params.controls[3] == NATIVE_SIZE_OUTPUT {
            self.extent()
        } else {
            self.extent().map(|v| v * 2)
        }
    }
    pub(crate) fn doubles_output(&self) -> bool {
        self.params.controls[3] == 0.
    }
    pub(crate) fn with_extent(mut self, extent: [u32; 2]) -> Result<Self> {
        if extent.iter().any(|&v| v < MIN_SIDE)
            || u64::from(extent[0]) * u64::from(extent[1])
                > u64::from(u32::MAX) / u64::from(OUTPUT_COMPONENTS_PER_CELL)
        {
            return Err("invalid regional reconstruction extent".into());
        }
        self.params.shape = [extent[0], extent[1], extent[0] * 2, extent[1] * 2];
        let output_extent = self.output_extent();
        self.blue_filter = self
            .blue_filter
            .map(|f| f.with_extent(output_extent))
            .transpose()?;
        Ok(self)
    }
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        let key = Key::pod(&self.params).with_shared(&self.spatial);
        match &self.blue_filter {
            Some(BlueFilter::Histogram(filter)) => key.with(&1_u32).join(filter.key()),
            Some(BlueFilter::Scalar(filter)) => key.with(&2_u32).join(filter.key()),
            None => key.with(&0_u32),
        }
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |p, bytes| {
            p.spatial.account(bytes);
            match &p.blue_filter {
                Some(BlueFilter::Histogram(filter)) => filter.account(bytes),
                Some(BlueFilter::Scalar(filter)) => filter.account(bytes),
                None => {}
            }
        });
        Some(())
    }
}

enum Reconstruction {
    Doubled {
        spatial: TableSlot<Ports, [f32; 2]>,
        signed: Slot<Ports, [f32; 3]>,
        repaired: Slot<Ports, f32>,
    },
    Reduced {
        averaged: Option<Slot<Ports, f32>>,
    },
}

pub(crate) struct Ports {
    params: UniformSlot<Self, Params>,
    reconstruction: Reconstruction,
    filter: Option<FilterWork>,
    pub guide: In<Self, Sensor>,
    pub preprocessed: In<Self, Sensor>,
    pub color: In<Self, Sensor>,
    pub blue: In<Self, CorrectedSensorBlue>,
    pub rgb: Out<Self, UnsignedCodeRgb>,
    pub residual: Out<Self, LuminanceRatio>,
}

impl PreparedNode for Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = (Image<UnsignedCodeRgb>, Image<LuminanceRatio>);

    fn node_label(&self) -> &'static str {
        if self.doubles_output() {
            "reconstruct full-resolution color"
        } else {
            "reconstruct same-resolution color"
        }
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let grid = Fixed(self.output_extent());
        let rgb = b.output("reconstruction.rgb", UnsignedCodeRgb, grid);
        let residual = b.output("reconstruction.residual", LuminanceRatio, grid);
        b.always_written(&rgb);
        b.always_written(&residual);
        let reconstruction = if self.doubles_output() {
            Reconstruction::Doubled {
                spatial: b.table_slot("Quarter-cell spatial weights", self.spatial.len()),
                signed: b.plane("Signed code guide", Unspecified, grid),
                repaired: b.plane("Blue outlier correction", Unspecified, grid),
            }
        } else {
            Reconstruction::Reduced {
                averaged: (self.blue_extent() != self.extent())
                    .then(|| b.plane("Averaged calibrated blue", Unspecified, grid)),
            }
        };
        // Filtering affects only the residual. The signed guide reads repaired blue.
        let filter = self
            .blue_filter
            .as_ref()
            .filter(|_| b.needed(&residual))
            .map(|filter| filter.declare(b));
        Ports {
            params: b.uniform(),
            reconstruction,
            filter,
            guide: b.input(Sensor, Global, Whole),
            preprocessed: b.input(Sensor, Global, Whole),
            color: b.input(Sensor, Global, Whole),
            blue: b.input_grid(
                CorrectedSensorBlue,
                Fixed(self.blue_extent()),
                Global,
                Whole,
            ),
            rgb,
            residual,
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let source = ctx.read(ports.guide).binding();
        let color = ctx.read(ports.color).binding();
        let blue = ctx.read(ports.blue).binding();
        let params = &ctx.upload_uniform(ports.params, &self.params)?;
        match ports.reconstruction {
            Reconstruction::Reduced { averaged } => {
                let mut mean;
                let mut blue = blue;
                if let Some(slot) = averaged {
                    mean = ctx.acquire(slot)?;
                    shader::ReducedBlue {
                        params,
                        blue,
                        repaired: mean.write(),
                    }
                    .dispatch(ctx);
                    blue = mean.read();
                }

                if let Some(filter) = ports.filter {
                    mean = filter.apply(ctx, blue)?;
                    blue = mean.read();
                }
                let mut rgb = ctx.output(ports.rgb)?;
                let mut residual = ctx.output(ports.residual)?;
                shader::ReducedRestore {
                    params,
                    source,
                    color,
                    blue,
                    rgb: rgb.binding(),
                    residual: residual.binding(),
                }
                .dispatch(ctx);
                Ok((rgb, residual))
            }
            Reconstruction::Doubled {
                spatial,
                signed,
                repaired,
            } => {
                let extent = self.output_extent();
                let spatial = ctx.upload_declared(spatial, &self.spatial)?;
                // Two words per sample at half width occupy exactly one full RGB plane.
                let mut rgb = ctx.output(ports.rgb)?;
                let mut signed = ctx.acquire(signed)?.flatten();
                let mut repaired = ctx.acquire(repaired)?;
                shader::BlueGuideVertical {
                    params,
                    source: ctx.read(ports.preprocessed).binding(),
                    vertical: rgb.binding(),
                }
                .dispatch_over(ctx.gpu, [ctx.extent[0], extent[1]]);
                shader::BlueOutliers {
                    params,
                    blue,
                    repaired: repaired.write(),
                }
                .dispatch_over(ctx.gpu, extent);
                shader::BlueGuideHorizontal {
                    params,
                    blue: repaired.read(),
                    vertical: rgb.read(),
                    signed_guide: signed.write(),
                }
                .dispatch_over(ctx.gpu, extent);
                if let Some(filter) = ports.filter {
                    repaired = filter.apply(ctx, repaired.read())?;
                }
                let mut residual = ctx.output(ports.residual)?;
                shader::BlueGuidedRestore {
                    params,
                    source,
                    color,
                    spatial: spatial.binding(),
                    blue: repaired.read(),
                    signed_guide: signed.read(),
                    rgb: rgb.binding(),
                    residual: residual.binding(),
                }
                .dispatch_over(ctx.gpu, extent);
                Ok((rgb, residual))
            }
        }
    }
}
#[cfg(test)]
#[path = "blue_guided_reconstruct_test.rs"]
mod tests;
