//! Applies sparse blue correction and ordered shading while retaining pre-color scratch samples.

use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, In, Out, PreparedNode, Run, Sensor, TableSlot,
            UniformSlot,
        },
        SupportRule::{Global, Pointwise},
        Window::Whole,
    },
    recipe::{NodeParameters, Shared},
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

mod shader {
    use super::{Gain, Params};
    crate::gpu::bindings!(sensor::hlp_calibration);
}

const BLUE_CAP: f32 = 14300.;
const LUT_ENTRIES: usize = 32768;
// The reference wrapper retains RGB at physical (16*x, 4*y), excluding zero.
const SCRATCH_STEP: [u32; 2] = [16, 4];

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Gain {
    pub ordinary: [f32; 4],
    pub mono: [f32; 4],
    pub red_green: [f32; 4],
    pub blue: [f32; 4],
    pub phases: [f32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    special: [u32; 4],
    controls: [f32; 4],
}
impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

#[derive(Clone, Debug, NodeParameters)]
pub struct Prepared {
    params: Params,
    lut: Shared<u32>,
    gains: Shared<Gain>,
}
impl Prepared {
    /// Gains are row-major over sparse positions. RGB gain pairs retain the
    /// high and low Float32 parts of the prepared double-precision gain.
    pub(crate) fn new(
        extent: [u32; 2],
        special: [u32; 4],
        lut: Vec<u32>,
        gains: Vec<Gain>,
        scale: f32,
    ) -> Result<Self> {
        let [w, h] = extent;
        let [x, y, dx, dy] = special;
        if w <= SCRATCH_STEP[0]
            || h <= SCRATCH_STEP[1]
            || dx == 0
            || dy == 0
            || x >= w
            || y >= h
            || !scale.is_finite()
            || scale <= 0.
            || lut.len() != LUT_ENTRIES
            || lut.iter().any(|&v| v > 65535)
        {
            return Err("invalid sparse calibration geometry or LUT".into());
        }
        let nx = (w - x).div_ceil(dx);
        let ny = (h - y).div_ceil(dy);
        if gains.len() != nx as usize * ny as usize
            || bytemuck::cast_slice::<Gain, f32>(&gains)
                .iter()
                .any(|v| !v.is_finite())
        {
            return Err("invalid sparse calibration gains".into());
        }
        Ok(Self {
            params: Params {
                shape: [w, h, nx, ny],
                special,
                controls: [scale, 1. / scale, BLUE_CAP, 0.],
            },
            lut: lut.into(),
            gains: gains.into(),
        })
    }
    pub(crate) fn with_blue_ceiling(mut self, ceiling: f32) -> Result<Self> {
        if !ceiling.is_finite() || ceiling <= 0. {
            return Err("invalid sparse blue clipping ceiling".into());
        }
        self.params.controls[2] = ceiling;
        Ok(self)
    }
    pub(crate) fn with_same_size_blue(mut self) -> Self {
        self.params.controls[3] = 1.;
        self
    }
    pub(crate) fn blue_extent(&self) -> [u32; 2] {
        let scale = if self.params.controls[3] != 0. { 1 } else { 2 };
        self.extent().map(|v| v * scale)
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(crate) fn scratch_extent(&self) -> [u32; 2] {
        [
            (self.params.shape[0] - 1) / SCRATCH_STEP[0],
            (self.params.shape[1] - 1) / SCRATCH_STEP[1],
        ]
    }
}

pub(crate) struct Ports {
    pub source_rgb: In<Self, Sensor>,
    pub source_blue: In<Self, CorrectedSensorBlue>,
    pub rgb: Out<Self, Sensor>,
    pub blue: Out<Self, CorrectedSensorBlue>,
    pub scratch: Out<Self, Sensor>,
    params: UniformSlot<Self, Params>,
    lut: TableSlot<Self, u32>,
    gains: TableSlot<Self, Gain>,
}

impl PreparedNode for std::sync::Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = (Image<Sensor>, (Image<CorrectedSensorBlue>, Image<Sensor>));
    fn node_label(&self) -> &'static str {
        "calibrate sparse highlight pixels"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let blue = Fixed(self.blue_extent());
        let ports = Ports {
            source_rgb: b.input(Sensor, Pointwise, Whole),
            source_blue: b.input_grid(CorrectedSensorBlue, blue, Global, Whole),
            rgb: b.output("hlp.rgb", Sensor, Inherited),
            blue: b.output_with_support_rule("hlp.blue", CorrectedSensorBlue, blue, Global),
            scratch: b.output_with_support_rule(
                "hlp.scratch",
                Sensor,
                Fixed(self.scratch_extent()),
                Global,
            ),
            params: b.uniform(),
            lut: b.table_slot("Sparse correction LUT", self.lut.len()),
            gains: b.table_slot("Sparse shading gains", self.gains.len()),
        };
        b.always_written(&ports.rgb);
        b.always_written(&ports.blue);
        b.always_written(&ports.scratch);
        ports
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let mut rgb = ctx.output(ports.rgb)?;
        let mut blue = ctx.output(ports.blue)?;
        let mut scratch = ctx.output(ports.scratch)?;
        shader::HlpCalibration {
            rgb: ctx.read(ports.source_rgb).binding(),
            blue: ctx.read(ports.source_blue).binding(),
            p: &ctx.upload_uniform(ports.params, &self.params)?,
            lut: ctx.upload_declared(ports.lut, &self.lut)?.binding(),
            gains: ctx.upload_declared(ports.gains, &self.gains)?.binding(),
            out_rgb: rgb.binding(),
            out_blue: blue.binding(),
            scratch: scratch.binding(),
        }
        .dispatch(ctx);
        Ok((rgb, (blue, scratch)))
    }
}

#[cfg(test)]
#[path = "hlp_calibration_test.rs"]
mod tests;
