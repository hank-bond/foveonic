//! Copies the blue component of immutable RGB codes into a same-size scalar plane.

use crate::{
    gpu::{Context, ReadGuard, WriteGuard},
    graph::{
        contract::{Builder, CorrectedSensorBlue, Image, In, Out, PreparedNode, Run, Sensor},
        SupportRule, Window,
    },
    recipe::NodeParameters,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

#[derive(NodeParameters)]
pub struct Prepared(pub(crate) [u32; 2]);

pub(crate) struct Ports {
    pub input: In<Self, Sensor>,
    pub output: Out<Self, CorrectedSensorBlue>,
}

impl PreparedNode for Prepared {
    fn node_label(&self) -> &'static str {
        "extract blue channel"
    }
    type Ports = Ports;
    type Output = Image<CorrectedSensorBlue>;
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        Ports {
            input: b.input(Sensor, SupportRule::Pointwise, Window::Whole),
            output: b.output("blue-channel.codes", CorrectedSensorBlue, Inherited),
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let [w, h] = ctx.extent;
        if self.0 != ctx.extent
            || ctx.extent.contains(&0)
            || input.buffer().size() != u64::from(w) * u64::from(h) * 12
        {
            return Err("blue-channel extraction input geometry mismatch".into());
        }
        let mut blue = ctx.zeroed(ports.output, "Extracted blue channel")?;
        let uniform = ctx.gpu.uniform(&[w, h, 0, 0])?;
        dispatch(
            ctx.gpu,
            input.buffer(),
            &uniform,
            blue.write(),
            ctx.extent,
            ctx.profile,
        )?;
        Ok(blue)
    }
}

pub(super) fn dispatch(
    gpu: &Context,
    input: &ReadGuard,
    uniform: &ReadGuard,
    output: WriteGuard<'_>,
    extent: [u32; 2],
    profile: &mut crate::profile::Profile,
) -> Result<()> {
    gpu.dispatch_unary_image(
        crate::gpu::shader::color::extract_blue::EXTRACT_BLUE,
        input,
        uniform,
        output,
        extent,
        profile,
    )
}
