//! Sharpens integral RGB codes from signed quarter-code detail and an adaptive amount table.
use crate::{
    graph::{
        contract::{Builder, Detail, Image, In, Out, PreparedNode, Run, UnsignedCodeRgb},
        SupportRule, Window,
    },
    recipe::{NodeParameters, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::proportional_sharpen);
}

const DETAIL_TO_RGB_CODES: f32 = 0.25;
// Low-luma protection compares the original RGB luminance in integral codes.
const LOW_LUMA_CUTOFF: f32 = 48.;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    controls: [f32; 4],
    limits: [f32; 4],
}
impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

#[derive(Clone, Debug, NodeParameters)]
pub struct Prepared {
    params: Params,
    table: Shared<f32>,
}

impl Prepared {
    /// Ordinary proportional sharpening derives its amount from the table. Detail
    /// is signed16 in quarter-code units. RGB uses unsigned16 integral codes.
    /// This contract covers source quality below two.
    pub(crate) fn new(
        extent: [u32; 2],
        table: Vec<f32>,
        normalization: f32,
        absolute_limit: f32,
        relative_limit: f32,
        amount_scale: f32,
        preserve_low_luma: bool,
    ) -> Result<Self> {
        let [w, h] = extent;
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > u64::from(u32::MAX) / 3
            || table.is_empty()
            || table.len() > u32::MAX as usize
            || table.iter().any(|v| !v.is_finite() || *v < 0.)
            || [normalization, absolute_limit, relative_limit, amount_scale]
                .iter()
                .any(|v| !v.is_finite())
            || normalization <= 0.
            || absolute_limit < 0.
            || relative_limit < 0.
            || amount_scale < 0.
        {
            return Err("invalid ordinary proportional sharpening controls".into());
        }
        Ok(Self {
            params: Params {
                shape: [w, h, table.len() as u32, u32::from(preserve_low_luma)],
                controls: [
                    normalization,
                    amount_scale,
                    DETAIL_TO_RGB_CODES,
                    LOW_LUMA_CUTOFF,
                ],
                limits: [absolute_limit / normalization, relative_limit, 0., 0.],
            },
            table: table.into(),
        })
    }
}

pub(crate) struct Ports {
    pub rgb: In<Self, UnsignedCodeRgb>,
    pub detail: In<Self, Detail>,
    pub output: Out<Self, UnsignedCodeRgb>,
}

impl PreparedNode for Prepared {
    fn node_label(&self) -> &'static str {
        "apply adaptive proportional sharpening"
    }
    type Ports = Ports;
    type Output = Image<UnsignedCodeRgb>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(1);

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        Ports {
            rgb: b.input(UnsignedCodeRgb, SupportRule::Pointwise, Window::Whole),
            detail: b.input(Detail, SupportRule::Pointwise, Window::Whole),
            output: b.output("sharpen.rgb", UnsignedCodeRgb, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let rgb = ctx.read(ports.rgb);
        let detail = ctx.read(ports.detail);
        let [w, h] = ctx.extent;
        let cells = u64::from(w) * u64::from(h);
        if self.params.shape[..2] != ctx.extent
            || detail.extent() != ctx.extent
            || rgb.buffer().size() != cells * 12
            || detail.buffer().size() != cells * 4
        {
            return Err("proportional sharpening input geometry mismatch".into());
        }
        let mut output = ctx.output(ports.output)?;
        let params = ctx.uniform(&self.params)?;
        let table = ctx.upload_table("Adaptive sharpening amounts", &self.table)?;
        shader::ProportionalSharpen {
            rgb: rgb.binding(),
            detail: detail.binding(),
            p: &params,
            table: table.binding(),
            output: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "proportional_sharpen_test.rs"]
mod tests;
