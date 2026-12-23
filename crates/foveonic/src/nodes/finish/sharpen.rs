//! Computes a signed high-pass signal and applies color or monochrome sharpening.

use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{
            Builder, Detail, Image, In, Linear, Out, PreparedNode, Run, ScalarParams, Transform,
            UniformSlot,
        },
        SupportRule, Window,
    },
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::ScalarParams;
    crate::gpu::bindings!(finish::sharp_signal);
    crate::gpu::bindings!(finish::sharpen);
}

/// The high-pass is zero within this many samples of the image edge and
/// otherwise reads its 3x3 neighbourhood, so a sample this far inside every
/// edge of a rectangle matches the whole image.
pub(crate) fn signal_margin(scale: f32) -> u32 {
    (2. * scale).ceil().max(1.) as u32
}

pub(crate) struct SharpSignal {
    pub space: ColorSpace,
    /// One preserves the full-resolution high-pass kernel.
    pub scale: f32,
}

pub(crate) struct SignalPorts {
    params: UniformSlot<Self, ScalarParams>,
    pub input: In<Self, Linear>,
    pub output: Out<Self, Detail>,
}

impl crate::recipe::NodeParameters for SharpSignal {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(&self.scale);
    }
}

impl PreparedNode for SharpSignal {
    const DECLARES_SCRATCH: bool = true;
    fn node_label(&self) -> &'static str {
        "submit native high-pass"
    }
    type Ports = SignalPorts;
    type Output = Image<Detail>;

    fn describe_ports(&self, builder: &mut Builder<SignalPorts>) -> SignalPorts {
        let halo = SupportRule::Halo {
            radius: signal_margin(self.scale),
            alignment: 1,
        };
        SignalPorts {
            params: builder.uniform(),
            input: builder.input(Linear(self.space), halo, Window::Whole),
            output: builder.output("detail.signal", Detail, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<SignalPorts>, ports: SignalPorts) -> Result<Image<Detail>> {
        if !self.scale.is_finite() || self.scale <= 0. || self.scale > 1. {
            return Err("invalid high-pass working scale".into());
        }
        let source = ctx.read(ports.input);
        let mut detail = ctx.output(ports.output)?;
        let params = ScalarParams::new(
            ctx.extent,
            [self.scale, signal_margin(self.scale) as f32, 0., 0.],
        );
        shader::Signal {
            rgb: source.binding(),
            params: &ctx.upload_uniform(ports.params, &params)?,
            output_pixels: detail.binding(),
        }
        .dispatch(ctx);
        Ok(detail)
    }
}

pub(crate) type Color = Sharpen<false>;
pub(crate) type Monochrome = Sharpen<true>;

pub(crate) struct Sharpen<const MONO: bool> {
    pub space: ColorSpace,
    pub amount: f32,
}

impl<const MONO: bool> Sharpen<MONO> {
    pub(crate) fn is_identity(&self) -> bool {
        // Dispatching either kernel at zero would still clamp signed values.
        self.amount <= 0.
    }
}

impl<const MONO: bool> crate::recipe::NodeParameters for Sharpen<MONO> {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(&self.amount);
    }
}

pub(crate) struct Ports {
    params: Option<UniformSlot<Self, ScalarParams>>,
    pub rgb: Transform<Self, Linear>,
    pub detail: In<Self, Detail>,
}

impl<const MONO: bool> PreparedNode for Sharpen<MONO> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Linear>;

    fn node_label(&self) -> &'static str {
        if MONO {
            "submit monochrome sharpening"
        } else {
            "submit sharpen"
        }
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let pass = self.is_identity();
        Ports {
            params: (!pass).then(|| b.uniform()),
            rgb: b.transform(
                "sharpen.rgb",
                Linear(self.space),
                Inherited,
                SupportRule::Pointwise,
                Window::Whole,
                pass,
            ),
            detail: b.input(Detail, SupportRule::Pointwise, Window::Whole),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let (rgb, output) = match ports.rgb {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => (ctx.read(input), output),
        };
        let detail = ctx.read(ports.detail);
        let mut output = ctx.output(output)?;
        let params = ctx.upload_uniform(
            ports.params.ok_or("missing sharpening parameters")?,
            &ScalarParams::new(ctx.extent, [self.amount, 0., 0., 0.]),
        )?;
        if MONO {
            shader::Monochrome {
                rgb: rgb.binding(),
                detail: detail.binding(),
                params: &params,
                output_pixels: output.binding(),
            }
            .dispatch(ctx);
        } else {
            shader::Main {
                rgb: rgb.binding(),
                detail: detail.binding(),
                params: &params,
                output_pixels: output.binding(),
            }
            .dispatch(ctx);
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::contract::{check_allocation, InputGrid};

    #[test]
    fn sharpening_checks_both_grids_even_when_forwarding() {
        let extent = [5, 3];
        let space = ColorSpace::Srgb;
        for amount in [0., 1.] {
            let node = Color { space, amount };
            for swapped in [0, 1] {
                assert!(node
                    .bind(extent, &|_| true, &|slot| {
                        let grid = if swapped == slot { [3, 5] } else { extent };
                        InputGrid {
                            planned: grid,
                            stored: grid,
                            bytes: [180, 60][slot],
                        }
                    })
                    .is_err());
            }
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn sharpening_applies_detail_by_proportion_or_equally() {
        let gpu = crate::gpu::Context::test();
        let space = ColorSpace::Srgb;
        let rgb = gpu.upload("Neutral RGB", &[10_f32; 45]).unwrap();
        let detail = gpu.upload("Signed detail", &[3_f32; 15]).unwrap();
        fn check(
            gpu: &crate::gpu::Context,
            node: impl PreparedNode<Output = Image<Linear>>,
            inputs: &[(&crate::gpu::ReadGuard, [u32; 2])],
            expected: f32,
        ) {
            let result = check_allocation(
                gpu.executor(),
                node.node_label(),
                &node,
                [5, 3],
                inputs,
                &[true],
            );
            let bytes = gpu.readback(result.buffer()).unwrap();
            assert_eq!(bytemuck::cast_slice::<u8, f32>(&bytes), [expected; 45]);
        }
        let inputs = [(&rgb, [5, 3]), (&detail, [5, 3])];
        check(&gpu, Color { space, amount: 1. }, &inputs, 11.);
        check(&gpu, Monochrome { space, amount: 1. }, &inputs, 13.);
    }
}
