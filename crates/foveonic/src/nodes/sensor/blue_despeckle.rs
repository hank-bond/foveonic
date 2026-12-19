//! Repairs immutable blue planes with paired dark-speckle, general-neighborhood, or neighbor-range equations.

use crate::gpu::shader::sensor::blue_despeckle as shader;
use crate::{
    gpu::{Context, ReadGuard, WriteGuard},
    graph::{
        contract::{Builder, CorrectedSensorBlue, Image, In, Out, PreparedNode, Run},
        SupportRule, Window,
    },
    profile::Profile,
    recipe::{Key, NodeParameters},
    source::Result,
};

mod layout {
    use super::Params;
    crate::gpu::bindings!(sensor::blue_despeckle);
}

#[repr(u32)]
enum Stage {
    DarkPairs,
    General,
    NeighborRange,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    bounds: [u32; 4],
    noise: [f32; 4],
    controls: [f32; 4],
}

impl Params {
    fn new(extent: [u32; 2], noise: [f32; 3], threshold: f32, stage: Stage) -> Result<Self> {
        if extent.iter().any(|&v| v < 8)
            || u64::from(extent[0]) * u64::from(extent[1]) + 2 * u64::from(extent[0])
                > u64::from(u32::MAX)
            || noise.iter().any(|v| !v.is_finite())
            || !threshold.is_finite()
            || threshold < 0.
            || matches!(stage, Stage::DarkPairs) && !extent[1].is_multiple_of(2)
        {
            return Err("invalid blue despeckle parameters".into());
        }
        Ok(Self {
            shape: [extent[0], extent[1], stage as u32, 0],
            bounds: [0, 0, extent[0] - 1, extent[1] - 1],
            noise: [noise[0], noise[1], noise[2], 0.],
            controls: [threshold, 0., 0., 0.],
        })
    }

    fn extent(&self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }

    fn dispatch(
        &self,
        gpu: &Context,
        input: &ReadGuard,
        output: WriteGuard<'_>,
        profile: &mut Profile,
    ) -> Result<()> {
        gpu.dispatch_unary_image(
            shader::BLUE_DESPECKLE,
            input,
            &gpu.uniform(self)?,
            output,
            self.extent(),
            profile,
        )
    }
}

pub(crate) struct NeighborRange(Params);

impl NeighborRange {
    pub(crate) fn new(extent: [u32; 2], noise: [f32; 3], threshold: f32) -> Result<Self> {
        Ok(Self(Params::new(
            extent,
            noise,
            threshold,
            Stage::NeighborRange,
        )?))
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        self.0.extent()
    }

    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.0)
    }

    pub(crate) fn apply(
        &self,
        gpu: &Context,
        input: ReadGuard,
        profile: &mut Profile,
    ) -> Result<ReadGuard> {
        let mut output = gpu.output_storage("Despeckled blue", input.size())?;
        gpu.copy(&input, output.write(), input.size());
        self.0.dispatch(gpu, &input, output.write(), profile)?;
        Ok(output)
    }
}

pub struct Prepared(Params);

impl Prepared {
    pub(crate) fn dark_pairs(
        extent: [u32; 2],
        noise: [f32; 3],
        threshold: f32,
        minimum_difference: f32,
    ) -> Result<Self> {
        let mut params = Params::new(extent, noise, threshold, Stage::DarkPairs)?;
        if !minimum_difference.is_finite() || minimum_difference < 0. {
            return Err("invalid blue dark-pair minimum difference".into());
        }
        params.controls[1] = minimum_difference;
        Ok(Self(params))
    }

    /// Bounds are inclusive physical blue coordinates.
    pub(crate) fn general(
        extent: [u32; 2],
        noise: [f32; 3],
        threshold: f32,
        bounds: [u32; 4],
    ) -> Result<Self> {
        let mut params = Params::new(extent, noise, threshold, Stage::General)?;
        if bounds[0] > bounds[2]
            || bounds[1] > bounds[3]
            || bounds[2] >= extent[0]
            || bounds[3] >= extent[1]
        {
            return Err("invalid blue despeckle bounds".into());
        }
        params.bounds = bounds;
        Ok(Self(params))
    }
}

impl NodeParameters for Prepared {
    fn visit(&self, v: &mut impl crate::recipe::ParameterVisitor) {
        v.scalar(&self.0)
    }
}
pub(crate) struct Ports {
    pub input: In<Self, CorrectedSensorBlue>,
    pub output: Out<Self, CorrectedSensorBlue>,
}

impl PreparedNode for Prepared {
    type Ports = Ports;
    type Output = Image<CorrectedSensorBlue>;
    fn node_label(&self) -> &'static str {
        "filter blue speckles"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let (name, radius, alignment) = if self.0.shape[2] == Stage::DarkPairs as u32 {
            // Dark pairs on even rows are judged over an 11x12 window.
            ("luma-despeckle.dark-pairs", 6, 2)
        } else {
            ("luma-despeckle.blue", 2, 1)
        };
        Ports {
            input: b.input(
                CorrectedSensorBlue,
                SupportRule::Halo { radius, alignment },
                Window::Whole,
            ),
            output: b.output(
                name,
                CorrectedSensorBlue,
                foveonic_engine::Geometry::Inherited,
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let mut output = ctx.output(ports.output)?;
        if self.0.extent() != ctx.extent || input.buffer().size() != output.buffer().size() {
            return Err("blue despeckle extent does not match its input".into());
        }
        ctx.gpu
            .copy(input.buffer(), output.write(), input.buffer().size());
        self.0
            .dispatch(ctx.gpu, input.buffer(), output.write(), ctx.profile)?;
        Ok(output)
    }
}

#[cfg(test)]
#[path = "blue_despeckle_test.rs"]
mod tests;
