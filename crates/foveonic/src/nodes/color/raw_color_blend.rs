//! Applies highlight neutralization, adaptive camera-color response and chroma outlier protection.

use super::uv_repair;
use crate::graph::{
    contract::{
        Builder, Image, In, InitialContents, Mask, NodeIdentity, Out, PreparedNode, Run, Sensor,
        Slot, TableSlot, UniformSlot,
    },
    SupportRule, Window,
};
use crate::{
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;
use std::sync::Arc;

/// The chroma outlier clamp reads a 7x7 window (raw_color_blend_chroma.wgsl).
const CHROMA_RADIUS: u32 = 3;

// Channel-relative neutralization knees interpolate with the recovery-strength control.
const MASKED_NEUTRAL_LOW: [f32; 2] = [0.58, 0.4];
const MASKED_NEUTRAL_HIGH: [f32; 2] = [0.8, 0.2];

#[derive(Clone)]
pub(crate) struct Controls {
    pub extent: [u32; 2],
    pub white_balance: [f32; 3],
    pub normalization: f32,
    pub neutral_low: f32,
    pub neutral_high: f32,
    pub matrix: [f64; 9],
    pub input_divisor: f32,
    pub output_gain: f32,
    pub brightness_factor: f32,
    pub brightness_offset: f32,
    pub brightness_gain: f32,
    pub second_exponent: f32,
    pub residual_scale: f32,
    pub hue_strength: [f32; 7],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    neutral: [f32; 4],
    gains: [f32; 4],
    appearance: [f32; 4],
    response: [f32; 4],
    hue_first: [f32; 4],
    hue_last: [f32; 4],
    knees: [f32; 4],
}

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::raw_color_blend_neutralize);
    crate::gpu::bindings!(color::raw_color_blend_response);
}

pub(crate) struct Prepared {
    params: Params,
    matrix: [[f32; 2]; 9],
    tables: Shared<f32>,
}

impl Prepared {
    /// Keeps highlight neutralization and chroma protection, while the response
    /// pass only restores output-code scaling.
    pub(crate) fn without_color_response(mut self) -> Self {
        self.params.response[1] = 1.;
        self
    }

    /// Tables contain 901 brightness, 3072 signed-response and 4096 adaptive values.
    pub(crate) fn new(
        controls: Controls,
        brightness: Vec<f32>,
        signed_response: Vec<f32>,
        adaptive: Vec<f32>,
    ) -> Result<Self> {
        let c = controls;
        if c.extent.contains(&0)
            || u64::from(c.extent[0]) * u64::from(c.extent[1]) > u64::from(u32::MAX) / 3
            || c.white_balance.iter().any(|v| !v.is_finite() || *v == 0.)
            || !c.normalization.is_finite()
            || c.normalization <= 0.
            || !c.neutral_low.is_finite()
            || !c.neutral_high.is_finite()
            || c.neutral_high <= c.neutral_low
            || c.matrix
                .iter()
                .any(|v| !v.is_finite() || !(*v as f32).is_finite())
            || [
                c.input_divisor,
                c.output_gain,
                c.brightness_factor,
                c.brightness_offset,
                c.brightness_gain,
                c.second_exponent,
                c.residual_scale,
            ]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.)
            || c.hue_strength.iter().any(|v| !v.is_finite() || *v < 0.)
            || brightness.len() != 901
            || signed_response.len() != 3072
            || adaptive.len() != 4096
            || brightness
                .iter()
                .chain(&signed_response)
                .chain(&adaptive)
                .any(|v| !v.is_finite())
            || adaptive.iter().any(|v| *v <= 0.)
        {
            return Err("invalid adaptive raw-color parameters or tables".into());
        }
        let mut tables = brightness;
        tables.extend(signed_response);
        tables.extend(adaptive);
        Ok(Self {
            params: Params {
                shape: [c.extent[0], c.extent[1], 0, 0],
                neutral: [
                    c.normalization,
                    c.neutral_low,
                    c.neutral_high - c.neutral_low,
                    0.,
                ],
                gains: [
                    c.white_balance[0],
                    c.white_balance[1],
                    c.white_balance[2],
                    0.,
                ],
                appearance: [
                    c.input_divisor,
                    c.output_gain,
                    c.brightness_factor,
                    c.brightness_offset,
                ],
                response: [c.brightness_gain, 0., c.second_exponent, c.residual_scale],
                hue_first: [
                    c.hue_strength[0],
                    c.hue_strength[1],
                    c.hue_strength[2],
                    c.hue_strength[3],
                ],
                hue_last: [c.hue_strength[4], c.hue_strength[5], c.hue_strength[6], 0.],
                knees: [0.; 4],
            },
            matrix: c.matrix.map(uv_repair::pair),
            tables: tables.into(),
        })
    }

    /// Use a channel-relative median score and a recovered-pixel mask floor.
    pub(crate) fn with_masked_highlights(
        mut self,
        ceilings: [f32; 3],
        strength: f32,
    ) -> Result<Self> {
        if ceilings.iter().any(|v| !v.is_finite() || *v <= 0.)
            || !strength.is_finite()
            || !(0. ..=1.).contains(&strength)
        {
            return Err("invalid mask-aware highlight controls".into());
        }
        self.params.shape[2] = 1;
        let low = strength.mul_add(MASKED_NEUTRAL_LOW[1], MASKED_NEUTRAL_LOW[0]);
        self.params.neutral[1] = low;
        self.params.neutral[2] =
            strength.mul_add(MASKED_NEUTRAL_HIGH[1], MASKED_NEUTRAL_HIGH[0]) - low;
        for (channel, ceiling) in ceilings.into_iter().enumerate() {
            self.params.knees[channel] =
                (ceiling / self.params.neutral[0]) * self.params.gains[channel];
        }
        self.params.knees[3] = strength;
        Ok(self)
    }

    pub(crate) fn requires_highlight_mask(&self) -> bool {
        self.params.shape[2] != 0
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }

    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .slice(&self.matrix)
            .with_shared(&self.tables)
    }
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        self.key()
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |prepared, bytes| prepared.tables.account(bytes));
        Some(())
    }
}

pub(crate) struct Ports {
    params: UniformSlot<Self, Params>,
    neutralized: Slot<Self, [f32; 3]>,
    matrix: TableSlot<Self, [f32; 2]>,
    tables: TableSlot<Self, f32>,
    conversion: UniformSlot<Self, uv_repair::Params>,
    to_yuv: TableSlot<Self, [f32; 2]>,
    to_rgb: TableSlot<Self, [f32; 2]>,
    pub rgb: In<Self, Sensor>,
    pub mask: Option<In<Self, Mask>>,
    pub output: Out<Self, Sensor>,
}

impl PreparedNode for Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Sensor>;

    fn node_label(&self) -> &'static str {
        "apply adaptive raw color"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let halo = SupportRule::Halo {
            radius: CHROMA_RADIUS,
            alignment: 1,
        };
        Ports {
            params: b.uniform(),
            neutralized: b.plane(
                "Highlight neutralized RGB",
                InitialContents::Zeroed,
                Inherited,
            ),
            matrix: b.table_slot("Adaptive camera-color matrix", self.matrix.len()),
            tables: b.table_slot("Adaptive raw-color response tables", self.tables.len()),
            conversion: b.uniform(),
            to_yuv: b.table_slot("RGB/YUV double coefficients", uv_repair::RGB_TO_YUV.len()),
            to_rgb: b.table_slot("RGB/YUV double coefficients", uv_repair::YUV_TO_RGB.len()),
            rgb: b.input(Sensor, halo, Window::Whole),
            mask: self
                .requires_highlight_mask()
                .then(|| b.input(Mask, halo, Window::Whole)),
            output: b.output("raw-color.rgb", Sensor, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let rgb = ctx.read(ports.rgb);
        let mask = ports.mask.map(|p| ctx.read(p));
        let params = ctx.upload_uniform(ports.params, &self.params)?;
        let mut neutralized = ctx.acquire(ports.neutralized)?.flatten();
        if let Some(mask) = mask {
            shader::RawColorNeutralizeMasked {
                source: rgb.binding(),
                params: &params,
                destination: neutralized.write(),
                recovery_mask: mask.binding(),
            }
            .dispatch(ctx);
        } else {
            shader::RawColorNeutralize {
                source: rgb.binding(),
                params: &params,
                destination: neutralized.write(),
            }
            .dispatch(ctx);
        }
        let mut out = ctx.output(ports.output)?;
        shader::RawColorResponse {
            source: neutralized.read(),
            params: &params,
            matrix: ctx.upload_declared(ports.matrix, &self.matrix)?.binding(),
            tables: ctx.bind_shared(ports.tables, &self.tables)?.binding(),
            destination: out.binding(),
        }
        .dispatch(ctx);
        // The response has consumed the neutralized pixels. Alternate the two
        // planes through YUV conversion and chroma limiting.
        let params =
            ctx.upload_uniform(ports.conversion, &uv_repair::conversion_params(ctx.extent)?)?;
        let mut yuv = neutralized;
        uv_repair::UvConvert {
            source: out.read(),
            params: &params,
            matrix: ctx
                .upload_declared(ports.to_yuv, &uv_repair::RGB_TO_YUV.map(uv_repair::pair))?
                .binding(),
            destination: yuv.write(),
        }
        .dispatch(ctx);
        uv_repair::RawColorChroma {
            source: yuv.read(),
            params: &params,
            matrix: ctx
                .upload_declared(ports.to_rgb, &uv_repair::YUV_TO_RGB.map(uv_repair::pair))?
                .binding(),
            destination: out.binding(),
        }
        .dispatch(ctx);
        Ok(out)
    }
}

#[cfg(test)]
#[path = "raw_color_blend_test.rs"]
mod tests;
