//! Adds signed red-channel detail using a separable five-row binomial support.

use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, InitialContents, PreparedNode, Run, Transform, Unary,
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

type Ports = Unary<CalibratedLayers>;

impl PreparedNode for Params {
    type Ports = Ports;
    type Output = Image<CalibratedLayers>;

    fn node_label(&self) -> &'static str {
        "submit red-layer detail"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent([self.shape[0], self.shape[1]]);
        Unary {
            image: b.transform(
                "red-detail.layers",
                CalibratedLayers,
                Inherited,
                SupportRule::Halo {
                    radius: SUPPORT,
                    alignment: 1,
                },
                Window::Whole,
                self.passes_through(),
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let (input, output) = match ports.image {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => (ctx.read(input), output),
        };
        let mut horizontal = ctx.scratch_plane("Red detail horizontal", InitialContents::Zeroed)?;
        let mut output = ctx.zeroed(output, "Red detail output")?;
        let params = ctx.uniform(self)?;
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
