//! Applies ordered box-mean local contrast to integral RGB codes with explicit noise and gain bounds.

use crate::{
    graph::{
        contract::{
            Builder, Image, In, InitialContents::Zeroed, Out, PreparedNode, ReadBinding, Run, Slot,
            Uniform, UniformSlot, UnsignedCodeRgb, WriteBinding,
        },
        SupportRule, Window,
    },
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::box_contrast_apply);
    crate::gpu::bindings!(finish::box_contrast_horizontal);
}

// Largest supported radius is seven. Keep both edges and a nonempty interior.
const MAX_RADIUS: u32 = 7;
const MIN_SIDE: u32 = 2 * MAX_RADIUS + 2;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    controls: [f32; 4],
}

/// Owns the ordered pass controls. Pixels outside each radius retain their source.
/// The native physical-edge scratch race is replaced by deterministic source
/// values. The affected margins lie outside the supported cameras' active crop.
pub struct Prepared {
    passes: [Params; 2],
}

impl Prepared {
    pub(crate) fn new(extent: [u32; 2], passes: [(u32, f32); 2], iso_gain: f32) -> Result<Self> {
        if extent.iter().any(|&v| v < MIN_SIDE)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || !iso_gain.is_finite()
            || iso_gain <= 0.
            || passes
                .iter()
                .any(|(radius, amount)| !(1..=MAX_RADIUS).contains(radius) || !amount.is_finite())
        {
            return Err("invalid box local-contrast controls".into());
        }
        Ok(Self {
            passes: passes.map(|(radius, amount)| Params {
                shape: [extent[0], extent[1], radius, 0],
                // Mean coefficient, selected amount, noise deadband and gain bound.
                controls: [
                    1. / (radius * 2 + 1) as f32,
                    amount,
                    3.3333333_f32 * iso_gain,
                    0.1,
                ],
            }),
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.passes[0].shape[0], self.passes[0].shape[1]]
    }
}

impl crate::recipe::NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(&self.passes);
    }
}

pub(crate) struct Ports {
    horizontal: Slot<Self, f32>,
    first: Slot<Self, [f32; 3]>,
    passes: [UniformSlot<Self, Params>; 2],
    pub input: In<Self, UnsignedCodeRgb>,
    pub output: Out<Self, UnsignedCodeRgb>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<UnsignedCodeRgb>;

    fn node_label(&self) -> &'static str {
        "apply averaged local contrast"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        Ports {
            horizontal: b.plane("Rounded horizontal luma mean", Zeroed, Inherited),
            first: b.plane("Box local-contrast RGB", Zeroed, Inherited),
            passes: self.passes.map(|_| b.uniform()),
            input: b.input(
                UnsignedCodeRgb,
                // At the last legal center the horizontal kernel can sample column
                // zero of the next row. That column passes through the earlier box.
                SupportRule::Rows {
                    radius: self.passes.iter().map(|pass| pass.shape[2]).sum::<u32>() + 1,
                },
                Window::Whole,
            ),
            output: b.output("local-contrast.rgb", UnsignedCodeRgb, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let mut horizontal = ctx.acquire(ports.horizontal)?;
        let mut pass = |ctx: &mut Run<Ports>,
                        params: &Uniform<Params>,
                        source: ReadBinding<f32>,
                        destination: WriteBinding<f32>| {
            shader::BoxContrastHorizontal {
                source,
                params,
                destination: horizontal.write(),
            }
            .dispatch(ctx);
            shader::BoxContrastApply {
                source,
                horizontal: horizontal.read(),
                params,
                destination,
            }
            .dispatch(ctx);
        };
        let [first_pass, second_pass] = ports.passes;
        let params = ctx.upload_uniform(first_pass, &self.passes[0])?;
        let mut first = ctx.acquire(ports.first)?.flatten();
        pass(ctx, &params, input.binding(), first.write());
        let params = ctx.upload_uniform(second_pass, &self.passes[1])?;
        let mut output = ctx.output(ports.output)?;
        pass(ctx, &params, first.read(), output.binding());
        Ok(output)
    }
}

#[cfg(test)]
#[path = "box_contrast_test.rs"]
mod tests;
