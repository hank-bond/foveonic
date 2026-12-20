//! Maps signed linear codes into root space and extracts detail with a signed separable filter.

use crate::{
    graph::{
        contract::{
            Builder, Detail, Image, In, InitialContents, LinearCodeRgb, Out, PreparedNode, Run,
            SignedCodeRgb,
        },
        SupportRule, Window,
    },
    recipe::{NodeParameters, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::root_detail);
}

/// A separable five-tap filter reads two samples on either side.
const SIGNAL_SUPPORT: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    /// Width, height, horizontal-first flag, reserved.
    shape: [u32; 4],
    /// Visible left/top inclusive and right/bottom exclusive sensor coordinates.
    crop: [u32; 4],
    /// Q12 center, first-neighbor and second-neighbor taps, then Q14 green weight.
    weights: [i32; 4],
}

impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

#[derive(NodeParameters, Clone)]
pub struct Prepared {
    params: Params,
    tables: Shared<i32>,
}

impl Prepared {
    /// Buffers retain sensor geometry. Detail borders clamp to the visible crop.
    /// Scale is filter variance in working pixels squared, with native variance one.
    pub(crate) fn new(
        extent: [u32; 2],
        crop: [u32; 4],
        green_weight: f64,
        green_limit: i32,
        scale: f64,
    ) -> Result<Self> {
        if extent.contains(&0)
            || crop[0] >= crop[2]
            || crop[1] >= crop[3]
            || crop[2] > extent[0]
            || crop[3] > extent[1]
            || !green_weight.is_finite()
            || !scale.is_finite()
            || scale <= 0.
            || !(0..=32767).contains(&green_limit)
        {
            return Err("invalid root/detail geometry or controls".into());
        }
        let t = (scale * 0.25).min(0.5);
        // The symmetric five-tap kernel sums to 4096 (Q12 unity).
        let q2 = (t * t * 4096. + 0.5) as i32;
        let q1 = ((t - 2. * t * t) * 2. * 4096. + 0.5) as i32;
        let mut tables = super::signed_response::root();
        // Append 1000 Float32 bit patterns after the 65536 signed-code root entries.
        // The reference green-correction ramp has midpoint code 160 and scale 40.
        let half_limit = green_limit / 2;
        tables.extend(
            (0..1000)
                .map(|i| (((i as f64 / 40. - 4.).tanh() + 1.) * f64::from(half_limit)) as f32)
                .map(|v| v.to_bits() as i32),
        );
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], 0, 0],
                crop,
                weights: [4096 - 2 * (q1 + q2), q1, q2, (green_weight * 16384.) as i32],
            },
            tables: tables.into(),
        })
    }
    /// Select horizontal then vertical rounding while retaining sensor coordinates.
    /// A recipe can use this when presentation transposes the image axes.
    pub(crate) fn with_horizontal_first(mut self) -> Self {
        self.params.shape[2] = 1;
        self
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
}

pub(crate) struct Ports {
    pub input: In<Self, LinearCodeRgb>,
    pub rgb: Out<Self, SignedCodeRgb>,
    pub detail: Out<Self, Detail>,
}

impl PreparedNode for Prepared {
    fn node_label(&self) -> &'static str {
        "submit root-space detail"
    }
    type Ports = Ports;
    type Output = (Image<SignedCodeRgb>, Image<Detail>);
    const LOCAL_TRACE_PASSES: Option<u32> = Some(3);

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let input = b.input(LinearCodeRgb, SupportRule::Pointwise, Window::Whole);
        let rgb = b.output("root.rgb", SignedCodeRgb, Inherited);
        let detail = b.output_with_support_rule(
            "detail.signal",
            Detail,
            Inherited,
            SupportRule::Halo {
                radius: SIGNAL_SUPPORT,
                alignment: 1,
            },
        );
        Ports { input, rgb, detail }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        if self.extent() != ctx.extent {
            return Err("root detail extent mismatch".into());
        }
        let source = ctx.read(ports.input);
        let mut rgb = ctx.zeroed(ports.rgb, "Root-space signed RGB")?;
        let mut mono = ctx.scratch_plane("Root-space weighted mono", InitialContents::Zeroed)?;
        let mut vertical =
            ctx.scratch_plane("Signed detail first pass", InitialContents::Zeroed)?;
        let mut detail = ctx.zeroed(ports.detail, "Signed detail")?;
        let params = &ctx.uniform(&self.params)?;
        let tables = &ctx.upload_table("Root and green response tables", &self.tables)?;
        shader::RootMap {
            source: source.binding(),
            params,
            tables,
            rgb: rgb.binding(),
            mono: mono.write(),
        }
        .dispatch(ctx);
        shader::DetailVertical {
            params,
            mono: mono.read(),
            vertical: vertical.write(),
        }
        .dispatch(ctx);
        shader::DetailHorizontal {
            params,
            mono: mono.read(),
            vertical: vertical.read(),
            detail: detail.binding(),
        }
        .dispatch(ctx);
        Ok((rgb, detail))
    }
}

#[cfg(test)]
#[path = "root_detail_test.rs"]
mod tests;
