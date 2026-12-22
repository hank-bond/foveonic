//! Removes directional blue phase patterns through explicit coarse masks and ordered pair corrections.

use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, In,
            InitialContents::{Unspecified, Zeroed},
            Out, PreparedNode, ReadBinding, Run, Scratch, Slot, TableSlot, UniformSlot,
            WriteBinding,
        },
        SupportRule::Global,
        Window::Whole,
    },
    recipe::NodeParameters,
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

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
    empty: TableSlot<Self, u32>,
    unused_samples: Slot<Self, f32>,
    unused_mask: Slot<Self, u32>,
    normalize: Pass<f32>,
    downsample: Pass<f32>,
    smooth: Pass<f32>,
    contrast: Pass<f32>,
    detect: Pass<u32>,
    blockers: Pass<u32>,
    horizontal: Phase,
    vertical: Phase,
    restore: UniformSlot<Self, Params>,
}

struct Pass<T> {
    stage: Stage,
    grid: [u32; 2],
    params: UniformSlot<Ports, Params>,
    target: Slot<Ports, T>,
}

impl<T: bytemuck::Pod> Pass<T> {
    fn new(b: &mut Builder<Ports>, stage: Stage, extent: [u32; 2]) -> Self {
        let initial = match stage {
            Stage::DetectContrast | Stage::Refine => Zeroed,
            _ => Unspecified,
        };
        Self {
            stage,
            grid: extent,
            params: b.uniform(),
            target: b.plane("Blue-pattern workspace", initial, Fixed(extent)),
        }
    }

    fn over(mut self, grid: [u32; 2]) -> Self {
        self.grid = grid;
        self
    }
}

struct Phase {
    vertical: bool,
    means: Pass<f32>,
    field: Pass<f32>,
    clean: Pass<f32>,
    prefix: Pass<u32>,
    refine: Pass<u32>,
    close: [Pass<u32>; 2],
    erode: Option<Pass<u32>>,
    resize: Pass<u32>,
    correct: Pass<f32>,
}

impl Phase {
    fn declare(b: &mut Builder<Ports>, [w, h]: [u32; 2], vertical: bool) -> Self {
        let compact = if vertical { [w, h / 4] } else { [w / 4, h] };
        let lines = [if vertical { h / 4 } else { w / 4 }, 1];
        let clean_grid = if vertical { compact } else { lines };
        Self {
            vertical,
            means: Pass::new(b, Stage::PhaseMeans, compact),
            field: Pass::new(b, Stage::Field, compact),
            clean: Pass::new(b, Stage::CleanRuns, compact).over(clean_grid),
            prefix: Pass::new(b, Stage::BlockerPrefix, compact).over(lines),
            refine: Pass::new(b, Stage::Refine, compact).over(lines),
            close: [Stage::RemoveIsolated, Stage::Dilate].map(|stage| Pass::new(b, stage, compact)),
            erode: (!vertical).then(|| Pass::new(b, Stage::Erode, compact)),
            resize: Pass::new(b, Stage::ResizeMask, [w, h]),
            correct: Pass::new(b, Stage::CorrectPairs, [w, h]),
        }
    }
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
    fn samples(&mut self, pass: Pass<f32>, inputs: Inputs) -> Result<Scratch<f32>> {
        let mut output = self.ctx.acquire(pass.target)?;
        self.step(
            pass.stage,
            pass.params,
            inputs,
            pass.grid,
            Destination::Samples(output.write()),
        )?;
        Ok(output)
    }

    fn mask(&mut self, pass: Pass<u32>, inputs: Inputs) -> Result<Scratch<u32>> {
        let mut output = self.ctx.acquire(pass.target)?;
        self.step(
            pass.stage,
            pass.params,
            inputs,
            pass.grid,
            Destination::Mask(output.write()),
        )?;
        Ok(output)
    }

    fn step(
        &mut self,
        stage: Stage,
        params: UniformSlot<Ports, Params>,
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
            p: &self.ctx.upload_uniform(params, &self.params)?,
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

    fn phase(&mut self, phase: Phase, inputs: Inputs) -> Result<Scratch<f32>> {
        self.params.shape[3] = u32::from(phase.vertical);
        let means = self.samples(phase.means, inputs)?;
        let field = self.samples(
            phase.field,
            Inputs {
                work: means.read(),
                ..inputs
            },
        )?;
        drop(means);
        let clean = self.samples(
            phase.clean,
            Inputs {
                work: field.read(),
                ..inputs
            },
        )?;
        drop(field);
        let prefix = self.mask(phase.prefix, inputs)?;
        let refined = self.mask(
            phase.refine,
            Inputs {
                work: clean.read(),
                mask: prefix.read(),
                ..inputs
            },
        )?;
        drop(clean);
        drop(prefix);
        let mut closed = refined;
        for stage in phase.close.into_iter().chain(phase.erode) {
            closed = self.mask(
                stage,
                Inputs {
                    mask: closed.read(),
                    ..inputs
                },
            )?;
        }
        let full = self.mask(
            phase.resize,
            Inputs {
                mask: closed.read(),
                ..inputs
            },
        )?;
        // The native horizontal pass reads the next scratch plane after its
        // last mask row. Preserve those quarter-mask values as an owned input.
        self.samples(
            phase.correct,
            Inputs {
                mask: full.read(),
                auxiliary: closed.read(),
                ..inputs
            },
        )
    }
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<CorrectedSensorBlue>;
    fn node_label(&self) -> &'static str {
        "correct directional blue patterns"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let extent = self.extent();
        let [w, h] = extent;
        b.require_extent(extent);
        Ports {
            input: b.input(CorrectedSensorBlue, Global, Whole),
            output: b.output("blue-pattern.blue", CorrectedSensorBlue, Inherited),
            empty: b.table_slot("Blue-pattern unused mask", 1),
            unused_samples: b.plane("Unused samples", Unspecified, Fixed([1, 1])),
            unused_mask: b.plane("Unused mask", Unspecified, Fixed([1, 1])),
            normalize: Pass::new(b, Stage::Normalize, extent),
            downsample: Pass::new(b, Stage::Downsample, [w / 2, h / 2]),
            smooth: Pass::new(b, Stage::Smooth, extent),
            contrast: Pass::new(b, Stage::Contrast, extent).over([w, h / 4]),
            detect: Pass::new(b, Stage::DetectContrast, [w, h / 2]).over([w / 4 + h / 4, 1]),
            blockers: Pass::new(b, Stage::ResizeBlockers, extent),
            horizontal: Phase::declare(b, extent, false),
            vertical: Phase::declare(b, extent, true),
            restore: b.uniform(),
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let extent = ctx.extent;
        let input = ctx.read(ports.input).binding();
        let empty = ctx.upload_declared(ports.empty, &[0u32])?;
        let original = Inputs {
            source: input,
            work: input,
            mask: empty.binding(),
            auxiliary: empty.binding(),
        };
        let mut passes = Passes {
            params: self.params,
            unused_samples: ctx.acquire(ports.unused_samples)?,
            unused_mask: ctx.acquire(ports.unused_mask)?,
            ctx,
        };
        let normalized = passes.samples(ports.normalize, original)?;
        let inputs = Inputs {
            source: normalized.read(),
            ..original
        };
        let half = passes.samples(ports.downsample, inputs)?;
        let smooth = passes.samples(
            ports.smooth,
            Inputs {
                source: half.read(),
                ..inputs
            },
        )?;
        drop(half);
        let inputs = Inputs {
            work: smooth.read(),
            ..inputs
        };
        let contrast = passes.samples(ports.contrast, inputs)?;
        let coarse = passes.mask(
            ports.detect,
            Inputs {
                work: contrast.read(),
                ..inputs
            },
        )?;
        drop(contrast);
        let blockers = passes.mask(
            ports.blockers,
            Inputs {
                mask: coarse.read(),
                ..inputs
            },
        )?;
        drop(coarse);
        let inputs = Inputs {
            mask: blockers.read(),
            ..inputs
        };
        let horizontal = passes.phase(ports.horizontal, inputs)?;
        let inputs = Inputs {
            source: horizontal.read(),
            work: smooth.read(),
            mask: blockers.read(),
            ..original
        };
        drop(normalized);
        let vertical = passes.phase(ports.vertical, inputs)?;
        drop(horizontal);
        drop(smooth);
        drop(blockers);
        let mut output = passes.ctx.output(ports.output)?;
        passes.step(
            Stage::RestoreUnits,
            ports.restore,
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
