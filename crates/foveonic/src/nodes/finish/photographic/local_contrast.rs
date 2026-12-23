//! Adjusts six log-brightness texture bands without coupling noise or sharpening.

use super::{luminance, spatial, Params};
use crate::{
    color_space::ColorSpace,
    graph::contract::{
        Builder, Image, In, InitialContents::Unspecified, Linear, Out, PreparedNode, Run, Slot,
        UniformSlot,
    },
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::photographic::local_contrast);
}

const LEVELS: usize = 6;

#[derive(foveonic_derive::NodeParameters)]
pub(crate) struct Prepared {
    space: ColorSpace,
    luma: [f32; 4],
    amount: f32,
    strides: [u32; LEVELS],
}

impl Prepared {
    pub(crate) fn new(space: ColorSpace, amount: f32, sampling: f32, white: f32) -> Self {
        Self {
            space,
            luma: luminance(space).map(|v| v / white),
            amount,
            strides: std::array::from_fn(|level| {
                ((1u32 << level) as f32 * sampling).round().max(1.) as u32
            }),
        }
    }

    /// Each successive five-tap blur reaches two strides in both directions.
    pub(super) fn support(&self) -> u32 {
        2 * self.strides.iter().sum::<u32>()
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Linear>,
    pub output: Out<Self, Linear>,
    state: Slot<Self, [f32; 2]>,
    horizontal: Slot<Self, f32>,
    extract: UniformSlot<Self, Params>,
    blurs: [[UniformSlot<Self, Params>; 2]; LEVELS],
    apply: UniformSlot<Self, Params>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Linear>;

    fn node_label(&self) -> &'static str {
        "linear.local-contrast"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        let (input, output) = spatial(b, self.node_label(), self.space, self.support());
        Ports {
            input,
            output,
            state: b.plane("Local contrast brightness", Unspecified, Inherited),
            horizontal: b.plane("Local contrast horizontal", Unspecified, Inherited),
            extract: b.uniform(),
            blurs: std::array::from_fn(|_| std::array::from_fn(|_| b.uniform())),
            apply: b.uniform(),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let mut output = ctx.output(ports.output)?;
        let [width, height] = ctx.extent;

        let mut p = Params {
            shape: [width, height, 0, 0],
            values: [0.; 4],
            luma: self.luma,
        };
        let mut state = ctx.acquire(ports.state)?;
        let mut horizontal = ctx.acquire(ports.horizontal)?;
        shader::LocalExtract {
            source: input.binding(),
            p: &ctx.upload_uniform(ports.extract, &p)?,
            state: state.write(),
        }
        .dispatch(ctx);

        // The gain table starts with the coarsest band. This filter starts with the finest.
        let gains: [f32; LEVELS] = super::super::wavelet_contrast::photographic_gains();
        for ((stride, gain), passes) in self
            .strides
            .into_iter()
            .zip(gains.into_iter().rev())
            .zip(ports.blurs)
        {
            p.values[0] = (gain - 1.) * self.amount;
            for (axis, slot) in passes.into_iter().enumerate() {
                p.shape = [width, height, stride, axis as u32];
                shader::LocalBlur {
                    p: &ctx.upload_uniform(slot, &p)?,
                    state: state.write(),
                    horizontal: horizontal.write(),
                }
                .dispatch(ctx);
            }
        }

        shader::LocalApply {
            source: input.binding(),
            p: &ctx.upload_uniform(ports.apply, &p)?,
            output: output.binding(),
            state: state.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}
