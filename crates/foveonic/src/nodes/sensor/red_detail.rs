//! Adds signed red-channel detail using a separable five-row binomial support.

use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, InitialContents, Out, PreparedNode, Run, Slot,
            Transform, UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::NodeParameters,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::red_detail);
}

/// A five-tap horizontal filter, then mixing of neighbouring columns (red_detail.wgsl).
const SUPPORT: u32 = 3;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Params {
    /// Width, height, callback strength, reserved.
    pub shape: [u32; 4],
    /// Signed Q14 left/right mixing weights, then reserved values.
    pub weights: [i32; 4],
}

impl Params {
    pub(crate) fn passes_through(&self) -> bool {
        self.shape[2] == 0
    }
}

impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

pub(crate) struct Ports {
    image: Transform<Self, CalibratedLayers>,
    work: Option<(Slot<Self, i32>, UniformSlot<Self, Params>)>,
}

impl Ports {
    pub(crate) fn input(&self) -> &In<Self, CalibratedLayers> {
        self.image.input()
    }

    pub(crate) fn output(&self) -> &Out<Self, CalibratedLayers> {
        self.image.output()
    }
}

impl PreparedNode for Params {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<CalibratedLayers>;

    fn node_label(&self) -> &'static str {
        "submit red-layer detail"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent([self.shape[0], self.shape[1]]);
        let pass = self.passes_through();
        Ports {
            image: b.transform(
                "red-detail.layers",
                CalibratedLayers,
                Inherited,
                SupportRule::Halo {
                    radius: SUPPORT,
                    alignment: 1,
                },
                Window::Whole,
                pass,
            ),
            work: (!pass).then(|| {
                (
                    b.plane("Red detail horizontal", InitialContents::Zeroed, Inherited),
                    b.uniform(),
                )
            }),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let (input, output) = match ports.image {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => (ctx.read(input), output),
        };
        let (horizontal, params) = ports.work.ok_or("missing red detail work")?;
        let mut horizontal = ctx.acquire(horizontal)?;
        let mut output = ctx.zeroed(output, "Red detail output")?;
        let params = ctx.upload_uniform(params, self)?;
        shader::Horizontal {
            source: input.binding(),
            params: &params,
            horizontal_values: horizontal.write(),
        }
        .dispatch(ctx);
        shader::Apply {
            source: input.binding(),
            params: &params,
            horizontal_values: horizontal.read(),
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "red_detail_test.rs"]
mod tests;
