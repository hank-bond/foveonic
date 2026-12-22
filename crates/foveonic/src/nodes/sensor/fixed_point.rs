//! Executes signed fixed-point layer correction and nonlinear matrix transforms with explicit numerical contracts.

use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, InitialContents::Unspecified, Kind, NodeIdentity,
            Out, PreparedNode, Run, SensorLayers, Slot, TableSlot, UniformSlot,
        },
        DataType, SupportRule, Window,
    },
    recipe::{Key, NodeParameters, ParameterVisitor, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};
use std::sync::Arc;

mod correction {
    use super::CorrectionParams as Params;
    crate::gpu::bindings!(sensor::fixed_point_correction);
}

mod color {
    use super::TransformParams as Params;
    crate::gpu::bindings!(sensor::fixed_point_color);
}

pub(crate) const EXTRA_DRIFT: u32 = 1;
pub(crate) const ROW_OFFSETS: u32 = 2;
pub(crate) const COLOR_AVERAGE: u32 = 4;
pub(crate) const POST_POLYNOMIAL: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CorrectionParams {
    /// Width, height, gain-knot count, Q14 input multiplier (zero means unchanged).
    pub source: [u32; 4],
    /// Per-channel fractions of the sparse image mean to subtract, before gain.
    pub flare: [f32; 4],
    /// Per-channel multipliers combined with interpolated gain knots.
    pub final_gain: [f32; 4],
    /// Q14 coefficients multiplying the difference from the previous column.
    pub linear: [i32; 4],
    /// Q14 coefficients multiplying the squared column difference shifted down by 14.
    pub quadratic: [i32; 4],
    /// Q14 coefficients multiplying the previous sample at each segment boundary.
    pub segment_scale: [i32; 4],
    /// Additive segment-boundary offsets in sample-code units multiplied by 2^14.
    pub segment_bias: [i32; 4],
    /// Segment period (zero or one disables it), extra-control flags, reserved,
    /// and statistics phase (zero for flare, one for drift, two for row offsets).
    pub controls: [u32; 4],
    /// Top and bottom drift, each slope RGB then mean RGB. Two Float32 words
    /// retain each metadata double because truncation happens after interpolation.
    pub drift: [[f32; 4]; 6],
    /// Exclusive top and bottom shield rectangles in stored-image coordinates.
    pub shields: [[u32; 4]; 2],
    /// Inclusive left and right shield-column spans.
    pub row_spans: [u32; 4],
    /// Active top/bottom rows, estimate-drift flag, preserve-slope flag.
    pub drift_controls: [u32; 4],
    /// Row scale and smoothing alpha, each represented by two Float32 words.
    pub row_filter: [f32; 4],
    /// Nine polynomial terms per output channel, in Q14. Padding is unused.
    pub polynomial: [[i32; 4]; 9],
}

#[derive(Clone)]
pub struct Correction {
    pub params: CorrectionParams,
    /// Row-major Float32 gain knots, vertically interpolated on the host.
    pub knots: Shared<f32>,
}

impl NodeParameters for Correction {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.params);
        visitor.shared(&self.knots);
    }
}

pub(crate) struct CorrectionPorts {
    pub input: In<Self, SensorLayers>,
    pub output: Out<Self, CalibratedLayers>,
    params: UniformSlot<Self, CorrectionParams>,
    knots: TableSlot<Self, f32>,
    offsets: Slot<Self, i32>,
    segments: Slot<Self, [u32; 2]>,
    drift: Option<UniformSlot<Self, CorrectionParams>>,
    rows: Option<UniformSlot<Self, CorrectionParams>>,
    scaled: Option<Slot<Self, [f32; 3]>>,
}

impl PreparedNode for Arc<Correction> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = CorrectionPorts;
    type Output = Image<CalibratedLayers>;

    fn node_label(&self) -> &'static str {
        "submit fixed-point calibration"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        let [width, height, _, multiplier] = self.params.source;
        b.require_extent([width, height]);
        let drift = self.params.controls[1] & EXTRA_DRIFT != 0;
        let rows = self.params.controls[1] & ROW_OFFSETS != 0;
        // Only row estimation uses the smoothing buffers after the Q14 offsets (see scratch_index).
        const OFFSET_PREFIX_WORDS: u32 = 40;
        const CORRECTION_WORDS: u32 = 9;
        const SMOOTHING_WORDS: u32 = 12;
        let words = if drift {
            let per_row = CORRECTION_WORDS + if rows { SMOOTHING_WORDS } else { 0 };
            OFFSET_PREFIX_WORDS + height * per_row
        } else {
            3
        };
        CorrectionPorts {
            input: b.input(SensorLayers, SupportRule::Global, Window::Whole),
            output: b.output("calibration.layers", CalibratedLayers, Inherited),
            params: b.uniform(),
            knots: b.table_slot("Correction gain knots", self.knots.len()),
            offsets: b.plane(
                "Sparse sampled flare and shield corrections",
                Unspecified,
                Fixed([words, 1]),
            ),
            segments: b.plane(
                "Fixed-point column gain segments",
                Unspecified,
                Fixed([width, 1]),
            ),
            drift: drift.then(|| b.uniform()),
            rows: rows.then(|| b.uniform()),
            scaled: (multiplier != 0)
                .then(|| b.plane("Integer sample scaling", Unspecified, Inherited)),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let [width, height, columns, _] = self.params.source;
        if width < 3
            || height < 3
            || columns < 2
            || self.knots.len() as u64 != u64::from(height) * u64::from(columns) * 3
        {
            return Err(
                "fixed-point correction input or gain-knot geometry does not match its contract"
                    .into(),
            );
        }

        let input = ctx.read(ports.input).binding();
        let params = &ctx.upload_uniform(ports.params, &self.params)?;
        let knots = ctx.upload_declared(ports.knots, &self.knots)?;
        let mut offsets = ctx.acquire(ports.offsets)?;

        // Drift and flare each use one cooperative workgroup per channel.
        const CHANNELS: [u32; 2] = [3, 1];
        if let Some(slot) = ports.drift {
            let mut drift = self.params;
            drift.controls[3] = 1;
            correction::Statistics {
                input_pixels: input,
                params: &ctx.upload_uniform(slot, &drift)?,
                measured_offsets: offsets.write(),
            }
            .dispatch_groups(ctx.gpu, CHANNELS);
        }

        let mut scaled;
        let samples = if let Some(slot) = ports.scaled {
            scaled = ctx.acquire(slot)?.flatten();
            correction::Scale {
                input_pixels: input,
                offsets: offsets.read(),
                params,
                output_pixels: scaled.write(),
            }
            .dispatch(ctx);
            scaled.read()
        } else {
            input
        };
        correction::Statistics {
            input_pixels: samples,
            params,
            measured_offsets: offsets.write(),
        }
        .dispatch_groups(ctx.gpu, CHANNELS);
        if let Some(slot) = ports.rows {
            let mut rows = self.params;
            rows.controls[3] = 2;
            correction::Statistics {
                input_pixels: samples,
                params: &ctx.upload_uniform(slot, &rows)?,
                measured_offsets: offsets.write(),
            }
            .dispatch_groups(ctx.gpu, [1, 1]);
        }
        let mut segments = ctx.acquire(ports.segments)?;
        correction::Segments {
            params,
            column_segments: segments.write(),
        }
        .dispatch_over(ctx.gpu, [1, 1]);
        let mut output = ctx.output(ports.output)?;
        correction::Correct {
            input_pixels: samples,
            offsets: offsets.read(),
            knots: knots.binding(),
            params,
            output_pixels: output.binding(),
            column_segments: segments.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TransformParams {
    /// Width, height, table extent, integer matrix shift.
    pub source: [u32; 4],
    /// Three RGB rows scaled by 2^source[3]. The fourth column is unused.
    pub matrix: [[i32; 4]; 3],
    /// Signed output lower and upper bounds.
    pub bounds: [i32; 4],
}
/// Whether a transform still needs the reconstruction finalizer's signal gain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeScale {
    /// Matrix response was divided out and must be restored before root/detail.
    Normalized,
    /// Required gain is present, or the caller explicitly selected no finalizer gain.
    Ready,
}

pub struct Transform {
    /// Declares the sample scale produced by the supplied matrix coefficients.
    pub output_scale: CodeScale,
    pub params: TransformParams,
    /// Three channel-major signed-code correction tables, each source[2] entries.
    pub tables: Shared<i32>,
}

impl Kind for CodeScale {
    type Element = f32;

    fn data(self) -> DataType {
        match self {
            Self::Normalized => DataType::NormalizedCodeRgb,
            Self::Ready => DataType::LinearCodeRgb,
        }
    }
}

impl NodeIdentity for Arc<Transform> {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&self.params)
            .with_shared(&self.tables)
            .with(&(self.output_scale as u32))
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |prepared, bytes| prepared.tables.account(bytes));
        Some(())
    }
}

pub(crate) struct ColorPorts {
    pub input: In<Self, CalibratedLayers>,
    pub codes: Out<Self, CodeScale>,
    pub corrected: Out<Self, CalibratedLayers>,
    params: UniformSlot<Self, TransformParams>,
    tables: TableSlot<Self, i32>,
}

impl PreparedNode for Arc<Transform> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = ColorPorts;
    type Output = (Image<CodeScale>, Image<CalibratedLayers>);

    fn node_label(&self) -> &'static str {
        "submit fixed-point color"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        let [width, height, _, _] = self.params.source;
        b.require_extent([width, height]);
        let ports = ColorPorts {
            input: b.input(CalibratedLayers, SupportRule::Pointwise, Window::Whole),
            codes: b.output("color.codes", self.output_scale, Inherited),
            corrected: b.output("color.corrected-layers", CalibratedLayers, Inherited),
            params: b.uniform(),
            tables: b.table_slot("Signed nonlinear channel tables", self.tables.len()),
        };
        b.always_written(&ports.codes);
        b.always_written(&ports.corrected);
        ports
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let [width, height, extent, shift] = self.params.source;
        if width == 0
            || height == 0
            || extent < 2
            || !extent.is_power_of_two()
            || !(1..=31).contains(&shift)
            || self.tables.len() as u64 != u64::from(extent) * 3
            || self.params.bounds[0] > self.params.bounds[1]
        {
            return Err(
                "fixed-point color input or lookup geometry does not match its contract".into(),
            );
        }
        let input = ctx.read(ports.input);
        let tables = ctx.upload_declared(ports.tables, &self.tables)?;
        let mut codes = ctx.output(ports.codes)?;
        let mut corrected = ctx.output(ports.corrected)?;
        color::Main {
            input_pixels: input.binding(),
            tables: tables.binding(),
            params: &ctx.upload_uniform(ports.params, &self.params)?,
            output_pixels: codes.binding(),
            corrected_layers: corrected.binding(),
        }
        .dispatch(ctx);
        Ok((codes, corrected))
    }
}

#[cfg(test)]
#[path = "fixed_point_test.rs"]
mod tests;
