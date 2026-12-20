//! Adjusts six log-brightness texture bands without coupling noise or sharpening.

use super::{luminance, Params, Ports};
use crate::{
    color_space::ColorSpace,
    graph::contract::{Builder, Image, InitialContents, Linear, PreparedNode, Run},
    source::Result,
};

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

impl PreparedNode for Prepared {
    type Ports = Ports<Linear>;
    type Output = Image<Linear>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(2 * LEVELS as u32 + 2);

    fn node_label(&self) -> &'static str {
        "linear.local-contrast"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        Ports::spatial(b, self.node_label(), self.space, self.support())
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
        let mut state = ctx
            .scratch_plane::<[f32; 2]>("Local contrast brightness", InitialContents::Unspecified)?;
        let mut horizontal =
            ctx.scratch_plane::<f32>("Local contrast horizontal", InitialContents::Unspecified)?;
        shader::LocalExtract {
            source: input.binding(),
            p: &ctx.uniform(&p)?,
            state: state.write(),
        }
        .dispatch(ctx);

        // The gain table starts with the coarsest band. This filter starts with the finest.
        let gains: [f32; LEVELS] = super::super::wavelet_contrast::photographic_gains();
        for (stride, gain) in self.strides.into_iter().zip(gains.into_iter().rev()) {
            p.values[0] = (gain - 1.) * self.amount;
            for axis in 0..2 {
                p.shape = [width, height, stride, axis];
                shader::LocalBlur {
                    p: &ctx.uniform(&p)?,
                    state: state.write(),
                    horizontal: horizontal.write(),
                }
                .dispatch(ctx);
            }
        }

        shader::LocalApply {
            source: input.binding(),
            p: &ctx.uniform(&p)?,
            output: output.binding(),
            state: state.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}
