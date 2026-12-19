//! Applies anchored linear brightness and post-appearance contrast.

use super::{luminance, Params};
use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{Builder, Image, In, Linear, Mapped, Out, PreparedNode, Run},
        SupportRule, Window,
    },
    recipe::{NodeParameters, ParameterVisitor},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::photographic::tone);
}

pub(crate) struct Ports<T> {
    pub input: In<Self, T>,
    pub output: Out<Self, T>,
}

pub(crate) type Brightness = Curve<Linear>;
pub(crate) type Contrast = Curve<Mapped>;

pub(crate) struct Curve<T> {
    rgb: T,
    amount: f32,
    luma: [f32; 4],
}

impl Brightness {
    pub(crate) fn new(space: ColorSpace, brightness: f32, exposure: f32, white: f32) -> Self {
        const STOPS_PER_UNIT: f32 = 2.;
        // Camera response applies exposure later. Measure exposed luminance here
        // and transfer only the brightness gain to the linear samples.
        Self {
            rgb: Linear(space),
            amount: (STOPS_PER_UNIT * brightness).exp2(),
            luma: luminance(space).map(|v| v * exposure.exp2() / white),
        }
    }
}

impl Contrast {
    pub(crate) fn new(space: ColorSpace, contrast: f64) -> Self {
        // UI contrast spans -2..2. The cubic uses a normalized -1..1 amount.
        const CONTRAST_CONTROL_SCALE: f32 = 0.5;
        Self {
            rgb: Mapped(space),
            amount: contrast as f32 * CONTRAST_CONTROL_SCALE,
            luma: luminance(space),
        }
    }
}

impl<T> NodeParameters for Curve<T> {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.amount);
        visitor.scalar(&self.luma);
    }
}

macro_rules! curve_node {
    ($rgb:ident, $name:literal, $kernel:ident) => {
        impl PreparedNode for Curve<$rgb> {
            type Ports = Ports<$rgb>;
            type Output = Image<$rgb>;
            const LOCAL_TRACE_PASSES: Option<u32> = Some(1);

            fn node_label(&self) -> &'static str {
                $name
            }

            fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
                Ports {
                    input: b.input(self.rgb, SupportRule::Pointwise, Window::Keeps),
                    output: b.output($name, self.rgb, Inherited),
                }
            }

            fn execute(
                &self,
                ctx: &mut Run<Self::Ports>,
                ports: Self::Ports,
            ) -> Result<Self::Output> {
                let input = ctx.read(ports.input);
                if !input.matches_grid(self.rgb, ctx.extent) {
                    return Err("photographic input geometry mismatch".into());
                }
                let [width, height] = ctx.extent;
                let params = Params {
                    shape: [width, height, 0, 0],
                    values: [self.amount, 0., 0., 0.],
                    luma: self.luma,
                };
                let mut output = ctx.output(ports.output)?;
                shader::$kernel {
                    source: input.binding(),
                    p: &ctx.uniform(&params)?,
                    output: output.binding(),
                }
                .dispatch(ctx);
                Ok(output)
            }
        }
    };
}

curve_node!(Linear, "linear.brightness", PhotographicBrightness);
curve_node!(Mapped, "finish.tone", PhotographicTone);
