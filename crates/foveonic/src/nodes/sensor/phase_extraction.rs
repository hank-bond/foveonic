//! Extracts RGB and blue codes from triplets or phase cells with affine or channel-gain calibration.

use crate::{
    graph::{
        contract::{Builder, Image, In, Kind, Out, PreparedNode, Run},
        DataType, SupportRule, Window,
    },
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::phase_extraction);
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Params {
    /// Cell width and height, calibration mode, optional triplet layout.
    shape: [u32; 4],
    /// Offset, scale, calibrated upper bound, reserved.
    calibration: [f32; 4],
    /// Split Double channel gains. The fourth high component stays positive zero
    /// for the shader's Float32 rounding barriers.
    gain_high: [f32; 4],
    gain_low: [f32; 4],
}

const AFFINE_CALIBRATION: u32 = 1;
const CHANNEL_GAIN_CALIBRATION: u32 = 2;
const CHANNEL_CODE_CEILING: f32 = u16::MAX as f32;

impl Params {
    /// Each cell contains R, G, B00, B01, B10, B11 in row-major order.
    /// The blue output has twice the cell width and height. No calibration,
    /// clipping, normalization or interpolation is applied to sensor codes.
    pub(crate) fn new(width: u32, height: u32) -> Result<Self> {
        let cells = u64::from(width) * u64::from(height);
        if width == 0
            || height == 0
            || width > u32::MAX / 2
            || height > u32::MAX / 2
            || cells > u64::from(u32::MAX) / 6
        {
            return Err("invalid six-sample cell extent".into());
        }
        Ok(Self {
            shape: [width, height, 0, 0],
            calibration: [0., 1., f32::MAX, 0.],
            gain_high: [1., 1., 1., 0.],
            gain_low: [0.; 4],
        })
    }

    /// Applies offset removal and scaling, with an independent mono upper bound.
    /// RGB blue is averaged before correction. Negative codes remain signed.
    pub(crate) fn calibrated(
        width: u32,
        height: u32,
        offset: u32,
        scale: f32,
        mono_cap: f32,
    ) -> Result<Self> {
        let mut result = Self::new(width, height)?;
        if offset > 65535
            || !scale.is_finite()
            || scale <= 0.
            || !mono_cap.is_finite()
            || mono_cap <= 0.
        {
            return Err("invalid six-sample calibration".into());
        }
        result.shape[2] = AFFINE_CALIBRATION;
        result.calibration = [offset as f32, scale, mono_cap, 0.];
        Ok(result)
    }

    /// Round offset removal and scale to Float32 before multiplying each channel
    /// by its Double gain. Cap RGB and all blue phases after that multiplication.
    pub(crate) fn channel_calibrated(
        width: u32,
        height: u32,
        offset: u32,
        scale: f32,
        gains: [f64; 3],
    ) -> Result<Self> {
        let mut result = Self::calibrated(width, height, offset, scale, CHANNEL_CODE_CEILING)?;
        if gains
            .iter()
            .any(|&g| !g.is_finite() || g <= 0. || !(g as f32).is_finite())
        {
            return Err("invalid extraction channel gains".into());
        }
        result.shape[2] = CHANNEL_GAIN_CALIBRATION;
        for (channel, gain) in gains.into_iter().enumerate() {
            let high = gain as f32;
            result.gain_high[channel] = high;
            result.gain_low[channel] = (gain - f64::from(high)) as f32;
        }
        Ok(result)
    }

    pub(crate) fn is_calibrated(&self) -> bool {
        self.shape[2] != 0
    }

    /// Equal-resolution RGB has one blue sample per pixel, without averaging.
    pub(crate) fn with_triplets(mut self) -> Self {
        self.shape[3] = 3;
        self
    }

    pub(crate) fn is_triplets(&self) -> bool {
        self.shape[3] == 3
    }

    fn input_kind(&self) -> Cells {
        Cells {
            triplets: self.is_triplets(),
        }
    }

    pub(crate) fn blue_extent(&self) -> [u32; 2] {
        let scale = if self.is_triplets() { 1 } else { 2 };
        self.extent().map(|v| v * scale)
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }
}

pub(crate) struct Cells {
    triplets: bool,
}

pub(crate) struct Rgb {
    calibrated: bool,
}

pub(crate) struct Blue {
    calibrated: bool,
}

impl Kind for Cells {
    type Element = f32;
    fn data(self) -> DataType {
        if self.triplets {
            DataType::SensorLayers
        } else {
            DataType::PhaseCells
        }
    }
}

impl Kind for Rgb {
    type Element = f32;
    fn data(self) -> DataType {
        if self.calibrated {
            DataType::CorrectedSensorRgb
        } else {
            DataType::SensorRgb
        }
    }
}

impl Kind for Blue {
    type Element = f32;
    fn data(self) -> DataType {
        if self.calibrated {
            DataType::CorrectedSensorBlue
        } else {
            DataType::SensorBlue
        }
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Cells>,
    pub rgb: Out<Self, Rgb>,
    pub blue: Out<Self, Blue>,
}

impl crate::recipe::NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

impl PreparedNode for Params {
    fn node_label(&self) -> &'static str {
        "extract sensor phases"
    }
    type Ports = Ports;
    type Output = (Image<Rgb>, Image<Blue>);
    const LOCAL_TRACE_PASSES: Option<u32> = Some(1);

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let calibrated = self.is_calibrated();
        let (rgb, blue) = if calibrated {
            ("extraction.rgb", "extraction.blue")
        } else {
            ("sensor.rgb", "sensor.blue")
        };
        Ports {
            input: b.input(self.input_kind(), SupportRule::Global, Window::Whole),
            rgb: b.output(rgb, Rgb { calibrated }, Inherited),
            blue: b.output(blue, Blue { calibrated }, Fixed(self.blue_extent())),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        if self.extent() != ctx.extent {
            return Err("phase extraction extent does not match source cells".into());
        }
        let source = ctx.read(ports.input);
        let bytes = self
            .input_kind()
            .data()
            .byte_len(ctx.extent)
            .and_then(crate::graph::OutputBytes::exact);
        if bytes != Some(source.buffer().size()) {
            return Err("sensor input size does not match its extraction layout".into());
        }
        let mut rgb = ctx.zeroed(ports.rgb, "Extracted RGB codes")?;
        let mut blue = ctx.zeroed(ports.blue, "Extracted blue codes")?;
        shader::PhaseExtraction {
            source: source.binding(),
            params: &ctx.uniform(self)?,
            rgb: rgb.binding(),
            blue: blue.binding(),
        }
        .dispatch(ctx);
        Ok((rgb, blue))
    }
}

#[cfg(test)]
#[path = "phase_extraction_test.rs"]
mod tests;
