//! Resizes interleaved phase gain maps and corrects blue samples below a supplied threshold.

use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, In, Out, PreparedNode, Run, TableSlot, UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::{NodeParameters, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::{Axis, Params};
    crate::gpu::bindings!(sensor::phase_gain);
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    controls: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Axis {
    index: [u32; 2],
    weight: [f32; 2],
}

impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

#[derive(Clone, Debug, NodeParameters)]
pub struct Prepared {
    params: Params,
    map: Shared<f32>,
    axes: Shared<Axis>,
}

impl Prepared {
    /// Maps contain four interleaved parity phases. Odd trailing image rows and
    /// columns remain unchanged. Threshold equality also preserves the sample.
    pub(crate) fn new(
        extent: [u32; 2],
        map_extent: [u32; 2],
        map: Vec<f32>,
        threshold: f32,
    ) -> Result<Self> {
        if extent.iter().any(|&v| v < 2)
            || map_extent.iter().any(|&v| v < 2 || v % 2 != 0)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX)
            || u64::from(map_extent[0]) * u64::from(map_extent[1]) != map.len() as u64
            || map.iter().any(|v| !v.is_finite() || *v <= 0.)
            || !threshold.is_finite()
        {
            return Err("invalid phase gain map geometry or values".into());
        }
        let mut axes = axis(map_extent[0] / 2, extent[0] / 2);
        axes.extend(axis(map_extent[1] / 2, extent[1] / 2));
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], map_extent[0], map_extent[1]],
                controls: [threshold, 0., 0., 0.],
            },
            map: map.into(),
            axes: axes.into(),
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
}

/// The reference's zero-support triangular resize has exactly two candidate taps,
/// including during reduction. Weight centers and normalization round to Float32.
fn axis(source: u32, destination: u32) -> Vec<Axis> {
    let ratio = destination as f32 / source as f32;
    let reduced = ratio < 1.;
    let correction = 1. - 1. / ratio;
    (1..=destination)
        .map(|position| {
            let center = correction.mul_add(0.5, position as f32 / ratio);
            let base = center.floor();
            let mut result = Axis {
                index: [0; 2],
                weight: [0.; 2],
            };
            for tap in 0..2 {
                let coordinate = base + tap as f32;
                let distance = (center - coordinate).abs();
                result.index[tap] = (coordinate - 1.).clamp(0., (source - 1) as f32) as u32;
                result.weight[tap] = if reduced {
                    ((1. - f64::from((ratio * distance).clamp(0., 1.))) * f64::from(ratio)) as f32
                } else if distance <= 1. {
                    1. - distance
                } else {
                    0.
                };
            }
            let total = result.weight[0] + result.weight[1];
            result.weight[0] /= total;
            result.weight[1] /= total;
            result
        })
        .collect()
}

pub(crate) struct Ports {
    pub input: In<Self, CorrectedSensorBlue>,
    pub output: Out<Self, CorrectedSensorBlue>,
    params: UniformSlot<Self, Params>,
    map: TableSlot<Self, f32>,
    axes: TableSlot<Self, Axis>,
}

impl PreparedNode for std::sync::Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<CorrectedSensorBlue>;

    fn node_label(&self) -> &'static str {
        "apply sensor phase gain maps"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        Ports {
            input: b.input(CorrectedSensorBlue, SupportRule::Pointwise, Window::Whole),
            output: b.output("phase-gain.blue", CorrectedSensorBlue, Inherited),
            params: b.uniform(),
            map: b.table_slot("Phase gain map", self.map.len()),
            axes: b.table_slot("Phase gain resize axes", self.axes.len()),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let mut output = ctx.zeroed(ports.output, "Phase gain corrected blue")?;
        let uniform = ctx.upload_uniform(ports.params, &self.params)?;
        let map = ctx.upload_declared(ports.map, &self.map)?;
        let axes = ctx.upload_declared(ports.axes, &self.axes)?;
        shader::PhaseGain {
            source: input.binding(),
            params: &uniform,
            gain_map: map.binding(),
            axes: axes.binding(),
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "phase_gain_test.rs"]
mod tests;
