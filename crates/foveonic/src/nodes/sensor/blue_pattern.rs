//! Removes directional blue phase patterns through explicit coarse masks and ordered pair corrections.

use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, In,
            InitialContents::{Unspecified, Zeroed},
            Out, PreparedNode, ReadBinding, Run, Scratch, WriteBinding,
        },
        SupportRule::Global,
        Window::Whole,
    },
    recipe::NodeParameters,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::blue_pattern);
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    // Full blue width/height, processing stage, vertical-pair flag.
    shape: [u32; 4],
    // Correction strength and SensorISO/100 normalization. Remaining words pad.
    controls: [f32; 4],
}
#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
}
impl Prepared {
    pub(crate) fn new(extent: [u32; 2], strength: f32, sensor_iso: f32) -> Result<Self> {
        if extent.iter().any(|v| *v < 16 || !v.is_multiple_of(4))
            || !strength.is_finite()
            || !(0. ..=1.).contains(&strength)
            || !sensor_iso.is_finite()
            || sensor_iso <= 0.
        {
            return Err("invalid blue-pattern geometry, strength or sensor ISO".into());
        }
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], 0, 0],
                controls: [strength, sensor_iso / 100., 0., 0.],
            },
        })
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
}
impl NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(&self.params)
    }
}
#[derive(Clone, Copy)]
#[repr(u32)]
enum Stage {
    Normalize = 0,
    Downsample = 1,
    Smooth = 2,
    Contrast = 3,
    DetectContrast = 4,
    ResizeBlockers = 5,
    Field = 6,
    CleanRuns = 7,
    Refine = 8,
    RemoveIsolated = 9,
    Dilate = 10,
    Erode = 11,
    ResizeMask = 12,
    CorrectPairs = 13,
    RestoreUnits = 14,
    PhaseMeans = 15,
    BlockerPrefix = 16,
}

pub(crate) struct Ports {
    pub input: In<Self, CorrectedSensorBlue>,
    pub output: Out<Self, CorrectedSensorBlue>,
}

#[derive(Clone, Copy)]
struct Inputs<'a> {
    source: ReadBinding<'a, f32>,
    work: ReadBinding<'a, f32>,
    mask: ReadBinding<'a, u32>,
    auxiliary: ReadBinding<'a, u32>,
}

enum Destination<'a> {
    Samples(WriteBinding<'a, f32>),
    Mask(WriteBinding<'a, u32>),
}

struct Passes<'a, 'gpu> {
    ctx: &'a mut Run<'gpu, Ports>,
    params: Params,
    // Each stage writes either samples or a mask. Reuse one word for the
    // other binding rather than allocating it again for every dispatch.
    unused_samples: Scratch<f32>,
    unused_mask: Scratch<u32>,
}

impl Passes<'_, '_> {
    fn samples(
        &mut self,
        stage: Stage,
        inputs: Inputs,
        grid: [u32; 2],
        extent: [u32; 2],
    ) -> Result<Scratch<f32>> {
        let mut output =
            self.ctx
                .scratch_plane_over("Blue-pattern samples", Unspecified, extent)?;
        self.step(stage, inputs, grid, Destination::Samples(output.write()))?;
        Ok(output)
    }

    fn step(
        &mut self,
        stage: Stage,
        inputs: Inputs,
        grid: [u32; 2],
        target: Destination,
    ) -> Result<()> {
        let (destination, output_mask) = match target {
            Destination::Samples(samples) => (samples, self.unused_mask.write()),
            Destination::Mask(mask) => (self.unused_samples.write(), mask),
        };
        self.params.shape[2] = stage as u32;
        shader::BluePattern {
            p: &self.ctx.uniform(&self.params)?,
            source: inputs.source,
            work: inputs.work,
            mask: inputs.mask,
            auxiliary: inputs.auxiliary,
            destination,
            output_mask,
        }
        .dispatch_over(self.ctx.gpu, grid);
        Ok(())
    }

    fn mask(
        &mut self,
        stage: Stage,
        inputs: Inputs,
        grid: [u32; 2],
        extent: [u32; 2],
    ) -> Result<Scratch<u32>> {
        let initial = match stage {
            Stage::DetectContrast | Stage::Refine => Zeroed,
            _ => Unspecified,
        };
        let mut output = self
            .ctx
            .scratch_plane_over("Blue-pattern mask", initial, extent)?;
        self.step(stage, inputs, grid, Destination::Mask(output.write()))?;
        Ok(output)
    }

    fn phase(&mut self, vertical: bool, inputs: Inputs) -> Result<Scratch<f32>> {
        self.params.shape[3] = u32::from(vertical);
        let [w, h] = self.ctx.extent;
        let compact = if vertical { [w, h / 4] } else { [w / 4, h] };
        let lines = [if vertical { h / 4 } else { w / 4 }, 1];
        let means = self.samples(Stage::PhaseMeans, inputs, compact, compact)?;
        let field = self.samples(
            Stage::Field,
            Inputs {
                work: means.read(),
                ..inputs
            },
            compact,
            compact,
        )?;
        drop(means);
        let clean = self.samples(
            Stage::CleanRuns,
            Inputs {
                work: field.read(),
                ..inputs
            },
            if vertical { compact } else { lines },
            compact,
        )?;
        drop(field);
        let prefix = self.mask(Stage::BlockerPrefix, inputs, lines, compact)?;
        let refined = self.mask(
            Stage::Refine,
            Inputs {
                work: clean.read(),
                mask: prefix.read(),
                ..inputs
            },
            lines,
            compact,
        )?;
        drop(clean);
        drop(prefix);
        let mut closed = refined;
        for stage in [Stage::RemoveIsolated, Stage::Dilate, Stage::Erode] {
            if vertical && matches!(stage, Stage::Erode) {
                break;
            }
            closed = self.mask(
                stage,
                Inputs {
                    mask: closed.read(),
                    ..inputs
                },
                compact,
                compact,
            )?;
        }
        let full = self.mask(
            Stage::ResizeMask,
            Inputs {
                mask: closed.read(),
                ..inputs
            },
            [w, h],
            [w, h],
        )?;
        // The native horizontal pass reads the next scratch plane after its
        // last mask row. Preserve those quarter-mask values as an owned input.
        self.samples(
            Stage::CorrectPairs,
            Inputs {
                mask: full.read(),
                auxiliary: closed.read(),
                ..inputs
            },
            [w, h],
            [w, h],
        )
    }
}

impl PreparedNode for Prepared {
    type Ports = Ports;
    type Output = Image<CorrectedSensorBlue>;
    fn node_label(&self) -> &'static str {
        "correct directional blue patterns"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        Ports {
            input: b.input(CorrectedSensorBlue, Global, Whole),
            output: b.output("blue-pattern.blue", CorrectedSensorBlue, Inherited),
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let extent = ctx.extent;
        let [w, h] = extent;
        let input = ctx.read(ports.input).binding();
        let empty = ctx.upload_table("Blue-pattern unused mask", &[0u32])?;
        let original = Inputs {
            source: input,
            work: input,
            mask: empty.binding(),
            auxiliary: empty.binding(),
        };
        let mut passes = Passes {
            params: self.params,
            unused_samples: ctx.scratch_plane_over("Unused samples", Unspecified, [1, 1])?,
            unused_mask: ctx.scratch_plane_over("Unused mask", Unspecified, [1, 1])?,
            ctx,
        };
        let normalized = passes.samples(Stage::Normalize, original, extent, extent)?;
        let inputs = Inputs {
            source: normalized.read(),
            ..original
        };
        let half_grid = [w / 2, h / 2];
        let half = passes.samples(Stage::Downsample, inputs, half_grid, half_grid)?;
        let smooth = passes.samples(
            Stage::Smooth,
            Inputs {
                source: half.read(),
                ..inputs
            },
            extent,
            extent,
        )?;
        drop(half);
        let inputs = Inputs {
            work: smooth.read(),
            ..inputs
        };
        let contrast = passes.samples(Stage::Contrast, inputs, [w, h / 4], extent)?;
        let coarse = passes.mask(
            Stage::DetectContrast,
            Inputs {
                work: contrast.read(),
                ..inputs
            },
            [w / 4 + h / 4, 1],
            [w, h / 2],
        )?;
        drop(contrast);
        let blockers = passes.mask(
            Stage::ResizeBlockers,
            Inputs {
                mask: coarse.read(),
                ..inputs
            },
            extent,
            extent,
        )?;
        drop(coarse);
        let inputs = Inputs {
            mask: blockers.read(),
            ..inputs
        };
        let horizontal = passes.phase(false, inputs)?;
        let inputs = Inputs {
            source: horizontal.read(),
            work: smooth.read(),
            mask: blockers.read(),
            ..original
        };
        drop(normalized);
        let vertical = passes.phase(true, inputs)?;
        drop(horizontal);
        drop(smooth);
        drop(blockers);
        let mut output = passes.ctx.output(ports.output)?;
        passes.step(
            Stage::RestoreUnits,
            Inputs {
                source: vertical.read(),
                ..original
            },
            extent,
            Destination::Samples(output.binding()),
        )?;
        Ok(output)
    }
}

#[cfg(test)]
#[path = "blue_pattern_test.rs"]
mod tests;
