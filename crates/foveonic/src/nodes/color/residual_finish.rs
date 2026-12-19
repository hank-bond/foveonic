//! Applies residual gains and derives signed detail from reconstructed unsigned code RGB, damped by a highlight mask it can double where it reads it.

use crate::{
    graph::{
        contract::{
            Builder, Detail, Image, In, LuminanceRatio, Mask, Out, PreparedNode, Rewrite, Run,
            UnsignedCodeRgb,
        },
        SupportRule, Window,
    },
    recipe::{NodeParameters, ParameterVisitor},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::residual_finish);
}

/// Detail reads each sample's eight neighbours and is zero on the outer edge.
const SUPPORT: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Params {
    shape: [u32; 4],
    controls: [f32; 4],
}

impl Params {
    pub(crate) fn new(
        extent: [u32; 2],
        scale: f32,
        threshold: f32,
        mode: u32,
        adaptive: f32,
        mask_control: f32,
    ) -> Result<Self> {
        let [w, h] = extent;
        if w < 3
            || h < 3
            || u64::from(w) * u64::from(h) > u64::from(u32::MAX) / 3
            || ![scale, threshold, adaptive, mask_control]
                .iter()
                .all(|v| v.is_finite())
            || scale <= 0.
            || threshold < 0.
            || adaptive < 0.
        {
            return Err("invalid residual finishing controls".into());
        }
        Ok(Self {
            shape: [w, h, mode, 0],
            controls: [scale, threshold, adaptive, mask_control],
        })
    }

    fn extent(&self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }

    pub(crate) fn with_extent(mut self, extent: [u32; 2]) -> Result<Self> {
        if extent.iter().any(|&v| v < 3)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
        {
            return Err("invalid regional residual extent".into());
        }
        self.shape[..2].copy_from_slice(&extent);
        Ok(self)
    }

    /// Detail reads a mask of half its width and height, doubling it with
    /// the selected cubic phases where it reads it.
    pub(crate) fn with_half_size_mask(mut self) -> Self {
        self.shape[3] = 1;
        self
    }

    fn half_size_mask(&self) -> bool {
        self.shape[3] != 0
    }
}

pub struct Rgb {
    pub params: Params,
    pub wait_for_reconstruction: bool,
}

impl NodeParameters for Rgb {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.params.extent());
        let [_, _, adaptive_gain, _] = self.params.controls;
        visitor.scalar(&adaptive_gain);
    }
}

impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        let [scale, threshold, _, mask_control] = self.controls;
        visitor.scalar(&self.shape);
        visitor.scalar(&[scale, threshold, mask_control]);
    }
}

pub(crate) struct RgbPorts {
    pub rgb: Rewrite<Self, UnsignedCodeRgb>,
    pub gain: In<Self, LuminanceRatio>,
}

impl PreparedNode for Rgb {
    type Ports = RgbPorts;
    type Output = Image<UnsignedCodeRgb>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(1);

    fn node_label(&self) -> &'static str {
        "finish reconstruction residual"
    }

    fn describe_ports(&self, b: &mut Builder<RgbPorts>) -> RgbPorts {
        RgbPorts {
            rgb: b.rewrite(
                "residual.rgb",
                UnsignedCodeRgb,
                Inherited,
                SupportRule::Pointwise,
                Window::Whole,
            ),
            gain: b.input(LuminanceRatio, SupportRule::Pointwise, Window::Whole),
        }
    }

    fn execute(&self, ctx: &mut Run<RgbPorts>, ports: RgbPorts) -> Result<Self::Output> {
        let gain = ctx.read(ports.gain);
        if self.params.extent() != ctx.extent || !gain.matches_grid(LuminanceRatio, ctx.extent) {
            return Err("residual RGB grid mismatch".into());
        }
        let params = &ctx.uniform(&self.params)?;
        let mut target = ctx.rewrite_or_output(ports.rgb)?;
        let (source, destination) = target.bindings();
        let residual = gain.binding();
        if let Some(source) = source {
            shader::ResidualFinish {
                source,
                residual,
                params,
                destination,
            }
            .dispatch(ctx);
        } else {
            shader::ResidualFinishInPlace {
                residual,
                params,
                destination,
            }
            .dispatch(ctx);
        }
        Ok(target.output)
    }
}

pub(crate) struct DetailPorts {
    pub rgb: In<Self, UnsignedCodeRgb>,
    pub gain: In<Self, LuminanceRatio>,
    pub mask: In<Self, Mask>,
    pub output: Out<Self, Detail>,
}

impl PreparedNode for Params {
    type Ports = DetailPorts;
    type Output = Image<Detail>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(1);

    fn node_label(&self) -> &'static str {
        "derive signed residual detail"
    }

    fn describe_ports(&self, b: &mut Builder<DetailPorts>) -> DetailPorts {
        let halo = SupportRule::Halo {
            radius: SUPPORT,
            alignment: 1,
        };
        DetailPorts {
            rgb: b.input(UnsignedCodeRgb, halo, Window::Whole),
            gain: b.input(LuminanceRatio, halo, Window::Whole),
            mask: b.input(
                Mask,
                if self.half_size_mask() {
                    SupportRule::Global
                } else {
                    SupportRule::Pointwise
                },
                Window::Whole,
            ),
            output: b.output("reconstruction.detail", Detail, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<DetailPorts>, ports: DetailPorts) -> Result<Self::Output> {
        let rgb = ctx.read(ports.rgb);
        let gain = ctx.read(ports.gain);
        let mask = ctx.read(ports.mask);
        let [w, h] = ctx.extent;
        if self.extent() != ctx.extent
            || !rgb.matches_grid(UnsignedCodeRgb, ctx.extent)
            || !gain.matches_grid(LuminanceRatio, ctx.extent)
        {
            return Err("residual detail grid mismatch".into());
        }
        let grid = if self.half_size_mask() {
            if !w.is_multiple_of(2) || !h.is_multiple_of(2) {
                return Err("half-size mask requires even residual dimensions".into());
            }
            [w / 2, h / 2]
        } else {
            ctx.extent
        };
        if !mask.matches_grid(Mask, grid) {
            return Err("residual detail mask geometry mismatch".into());
        }
        let mut output = ctx.output(ports.output)?;
        shader::ResidualSharp {
            source: rgb.binding(),
            residual: gain.binding(),
            mask: mask.binding(),
            params: &ctx.uniform(self)?,
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "residual_finish_test.rs"]
pub(crate) mod tests;
