//! Sharpens integral RGB channels with wrapped neighborhood sums and signal-dependent thresholds.

use crate::{
    graph::{
        contract::{Builder, Image, In, Out, PreparedNode, Run, UnsignedCodeRgb},
        SupportRule, Window,
    },
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::color_sharpen);
}

/// Each sample reads its 3x3 neighbourhood.
const SUPPORT: u32 = 1;
const MAX_SIGNAL: u32 = 16384;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Params {
    shape: [u32; 4],
    controls: [f32; 4],
}

impl Params {
    /// Inputs are unsigned integral RGB codes stored as Float32. Normalization
    /// maps them to the threshold table's 0..16384 signal domain.
    pub(crate) fn new(extent: [u32; 2], normalization: f32, amount: f32) -> Result<Self> {
        let [w, h] = extent;
        if w < 3
            || h < 2
            || u64::from(w) * u64::from(h) > u64::from(u32::MAX) / 3
            || !normalization.is_finite()
            || normalization <= 0.
            || !amount.is_finite()
            || amount < 0.
        {
            return Err("invalid channel sharpening controls".into());
        }
        Ok(Self {
            shape: [w, h, 0, 0],
            controls: [normalization.recip(), amount, 0., 0.],
        })
    }
}

impl crate::recipe::NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

pub(crate) struct Ports {
    pub input: In<Self, UnsignedCodeRgb>,
    pub output: Out<Self, UnsignedCodeRgb>,
}

impl PreparedNode for Params {
    fn node_label(&self) -> &'static str {
        "sharpen individual RGB channels"
    }
    type Ports = Ports;
    type Output = Image<UnsignedCodeRgb>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(1);

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        Ports {
            input: b.input(
                UnsignedCodeRgb,
                SupportRule::Halo {
                    radius: SUPPORT,
                    alignment: 1,
                },
                Window::Whole,
            ),
            output: b.output("color-sharpen.rgb", UnsignedCodeRgb, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let [w, h] = ctx.extent;
        if self.shape[..2] != ctx.extent
            || input.buffer().size() != u64::from(w) * u64::from(h) * 12
        {
            return Err("channel sharpening input geometry mismatch".into());
        }
        let table: Vec<f32> = (0..=MAX_SIGNAL)
            .map(|i| {
                // The reference leaves entry 16384 unwritten. Complete the continuous
                // threshold at its 20-code limit instead of using allocator contents.
                ((MAX_SIGNAL - i) as f32 / MAX_SIGNAL as f32)
                    .powf(4.)
                    .mul_add(380., 20.)
            })
            .collect();

        let table = ctx.upload_table("Channel sharpening thresholds", &table)?;
        let params = ctx.uniform(self)?;
        let mut output = ctx.output(ports.output)?;
        shader::ColorSharpen {
            source: input.binding(),
            p: &params,
            thresholds: table.binding(),
            output: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "color_sharpen_test.rs"]
mod tests;
