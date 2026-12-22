//! Filters sensor-layer color differences with scale-aware supports and a local calibration basis.

use super::calibration::{Calibration, Layers, WorkingCalibration, WorkingTables, BLACK_GRID};
use crate::graph::{
    contract::{
        BlackLevels, Builder, Image, In, InitialContents::Zeroed, NodeIdentity, Out, PreparedNode,
        ReadBinding, Run, SensorLayers, Slot, UniformSlot,
    },
    SupportRule::{Global, Halo, Pointwise},
    Window::Whole,
};
use crate::{
    recipe::{Key, NodeParameters},
    render::WorkingGrid,
    source::Result,
};
use foveonic_engine::Geometry::Fixed;
use std::sync::Arc;

mod shader {
    use super::Params;
    use crate::nodes::sensor::calibration::CalibrationParams;
    crate::gpu::bindings!(sensor::multiscale);
}

const PAD_MULTIPLE: u32 = 16;
const MINIMUM_ACTIVE_SIDE: u32 = 65;
const MOMENT_COMPONENTS: u32 = 4;
// Matches the update phase in the shader without changing its packed uniforms.
const UPDATE_PHASE: f32 = 1.;

#[derive(Clone, Copy)]
struct Stage {
    scale: u32,
    radius: u32,
    strength: f32,
}

const STAGES: [Stage; 3] = [
    Stage {
        scale: 16,
        radius: 4,
        strength: 4.,
    },
    Stage {
        scale: 4,
        radius: 4,
        strength: 4.,
    },
    Stage {
        scale: 1,
        radius: 3,
        strength: 1.,
    },
];
const VARIANCE_FLOOR: f32 = 1e-6;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    source: [u32; 4],
    area: [u32; 4],
    stage: [u32; 4],
    controls: [f32; 4],
    noise: [[f32; 4]; 3],
    neutral: [f32; 4],
    sampling: [u32; 4],
}

#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    working: Option<(WorkingGrid, Arc<Calibration>)>,
}

impl Prepared {
    /// Inputs use uncalibrated sensor codes. The active rectangle is half-open.
    /// Noise coefficients are grouped by constant, linear and quadratic terms,
    /// each containing the three layers in their original storage order.
    pub(crate) fn new(
        extent: [u32; 2],
        area: [u32; 4],
        noise: [f32; 9],
        neutral: [f32; 3],
    ) -> Result<Self> {
        let sum = neutral.iter().sum::<f32>();
        if area[0] >= area[2]
            || area[1] >= area[3]
            || area[2] > extent[0]
            || area[3] > extent[1]
            || area[2] - area[0] < MINIMUM_ACTIVE_SIDE
            || area[3] - area[1] < MINIMUM_ACTIVE_SIDE
            || noise.iter().chain(&neutral).any(|v| !v.is_finite())
            || !sum.is_finite()
            || sum.abs() < VARIANCE_FLOOR
            || u64::from(extent[0]) * u64::from(extent[1])
                > u64::from(u32::MAX) / u64::from(MOMENT_COMPONENTS)
        {
            return Err("invalid multiscale sensor filter parameters".into());
        }
        let padded =
            [area[2] - area[0], area[3] - area[1]].map(|v| v.div_ceil(PAD_MULTIPLE) * PAD_MULTIPLE);
        Ok(Self {
            params: Params {
                source: [extent[0], extent[1], padded[0], padded[1]],
                area,
                stage: [0; 4],
                controls: [0., 0., VARIANCE_FLOOR, 0.],
                noise: std::array::from_fn(|i| {
                    [noise[i * 3], noise[i * 3 + 1], noise[i * 3 + 2], 0.]
                }),
                neutral: [neutral[0], neutral[1], neutral[2], sum],
                sampling: [1, 0, 0, 0],
            },
            working: None,
        })
    }

    /// Calibrated area means are normalized locally inside the filter. Native
    /// processing keeps its original code basis and operation order.
    pub(crate) fn on_grid(mut self, grid: WorkingGrid, calibration: Arc<Calibration>) -> Self {
        let d = grid.scale.divisor();
        self.params.source[..2].copy_from_slice(&grid.extent);
        self.params.area = grid.bounds(self.params.area);
        self.params.source[2] =
            (self.params.area[2] - self.params.area[0]).div_ceil(PAD_MULTIPLE) * PAD_MULTIPLE;
        self.params.source[3] =
            (self.params.area[3] - self.params.area[1]).div_ceil(PAD_MULTIPLE) * PAD_MULTIPLE;
        for row in &mut self.params.noise {
            for coefficient in &mut row[..3] {
                *coefficient /= (u64::from(d) * u64::from(d)) as f32;
            }
        }
        self.params.sampling = [d, grid.origin[0], grid.origin[1], 0];
        self.working = Some((grid, calibration));
        self
    }

    pub(crate) fn grid(&self) -> Option<WorkingGrid> {
        self.working.as_ref().map(|(grid, _)| *grid)
    }

    fn padded_extent(&self) -> [u32; 2] {
        [self.params.source[2], self.params.source[3]]
    }

    fn stages(&self) -> [Stage; STAGES.len()] {
        let d = self.params.sampling[0];
        STAGES.map(|stage| {
            let scale = (stage.scale / d).max(1);
            Stage {
                scale,
                radius: (stage.radius * stage.scale)
                    .div_ceil(d.saturating_mul(scale))
                    .max(1),
                strength: stage.strength,
            }
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.source[0], self.params.source[1]]
    }

    /// Each stage box-filters moments and then coefficients at its radius in
    /// cells of its scale; a reduced stage also averages a cell and samples
    /// its neighbours back. Stages run one after another.
    pub(crate) fn support(&self) -> u32 {
        self.stages()
            .iter()
            .map(|stage| stage.scale * (2 * stage.radius + if stage.scale > 1 { 2 } else { 0 }))
            .sum()
    }

    /// The coarsest stage's cells.
    pub(crate) fn alignment(&self) -> u32 {
        self.stages()[0].scale
    }

    pub(crate) fn key(&self) -> Key {
        let mut key = Key::pod(&self.params);
        if let Some((_, calibration)) = &self.working {
            calibration.visit(&mut key);
        }
        key
    }
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        self.key()
    }

    fn account_node(&self, bytes: &mut crate::recipe::RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |prepared, bytes| {
            if let Some((_, calibration)) = &prepared.working {
                bytes.account_owner(calibration, NodeParameters::visit);
            }
        });
        Some(())
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Layers>,
    pub native: Option<Native>,
    pub output: Out<Self, Layers>,
    working: Option<WorkingCalibration<Self>>,
    params: UniformSlot<Self, Params>,
    current: Slot<Self, [f32; 3]>,
    spare: Slot<Self, [f32; 3]>,
    stages: [StageSlots; STAGES.len()],
}

pub(crate) struct Native {
    pub original: In<Ports, SensorLayers>,
    pub black: In<Ports, BlackLevels>,
}

struct StageSlots {
    stage: Stage,
    extent: [u32; 2],
    params: UniformSlot<Ports, Params>,
    update: UniformSlot<Ports, Params>,
    coarse: Option<Slot<Ports, [f32; 3]>>,
    moments_a: Slot<Ports, [f32; MOMENT_COMPONENTS as usize]>,
    moments_b: Slot<Ports, [f32; 3]>,
    moments_c: Slot<Ports, [f32; 3]>,
    a: Slot<Ports, [f32; 3]>,
    b: Slot<Ports, [f32; 3]>,
    weight: Slot<Ports, [f32; 3]>,
}

impl Stage {
    fn declare(self, b: &mut Builder<Ports>, full: [u32; 2]) -> StageSlots {
        let extent = full.map(|v| v / self.scale);
        let grid = Fixed(extent);
        StageSlots {
            stage: self,
            extent,
            params: b.uniform(),
            update: b.uniform(),
            coarse: (self.scale > 1).then(|| b.plane("Multiscale downsample", Zeroed, grid)),
            moments_a: b.plane("Multiscale moments A", Zeroed, grid),
            moments_b: b.plane("Multiscale moments B", Zeroed, grid),
            moments_c: b.plane("Multiscale moments C", Zeroed, grid),
            a: b.plane("Multiscale coefficients A", Zeroed, grid),
            b: b.plane("Multiscale coefficients B", Zeroed, grid),
            weight: b.plane("Multiscale weights", Zeroed, grid),
        }
    }
}

enum Evidence<'a> {
    Native {
        original: ReadBinding<'a, f32>,
        black: ReadBinding<'a, f32>,
    },
    Calibrated(WorkingTables),
}

impl PreparedNode for Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Layers>;
    fn node_label(&self) -> &'static str {
        "filter layer color at physical scales"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let filter = Halo {
            radius: self.support(),
            alignment: self.alignment(),
        };
        let native = self.grid().is_none();
        let layers = if native {
            Layers::Native
        } else {
            Layers::Calibrated
        };
        let full = self.padded_extent();
        Ports {
            params: b.uniform(),
            working: self
                .working
                .as_ref()
                .map(|(grid, c)| WorkingCalibration::declare(b, *grid, c)),
            current: b.plane("Multiscale layers", Zeroed, Fixed(full)),
            spare: b.plane("Multiscale updated layers", Zeroed, Fixed(full)),
            stages: self.stages().map(|stage| stage.declare(b, full)),
            input: b.input(layers, filter, Whole),
            native: native.then(|| Native {
                original: b.input(SensorLayers, Pointwise, Whole),
                black: b.input_grid(BlackLevels, BLACK_GRID, Global, Whole),
            }),
            output: b.output("multiscale.layers", layers, Fixed(self.extent())),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input).binding();
        let full = self.padded_extent();
        let mut params = self.params;
        let mut current = ctx.acquire(ports.current)?.flatten();
        let uniform = ctx.upload_uniform(ports.params, &params)?;
        let evidence = if let Some((grid, c)) = &self.working {
            let tables = ports.working.unwrap().upload(ctx, *grid, c)?;
            shader::MultiscalePrepareCalibrated {
                p: &uniform,
                source: input,
                output_a: current.write(),
                calibration: &tables.params,
                grid_values: tables.grid.binding(),
            }
            .dispatch_over(ctx.gpu, full);
            Evidence::Calibrated(tables)
        } else {
            let native = ports.native.unwrap();
            let black = ctx.read(native.black).binding();
            shader::MultiscalePrepare {
                p: &uniform,
                source: input,
                output_a: current.write(),
                black,
            }
            .dispatch_over(ctx.gpu, full);
            Evidence::Native {
                original: ctx.read(native.original).binding(),
                black,
            }
        };
        let mut spare = ctx.acquire(ports.spare)?.flatten();
        for slots in ports.stages {
            let Stage {
                scale,
                radius,
                strength,
            } = slots.stage;
            let extent = slots.extent;
            params.stage = [extent[0], extent[1], scale, radius];
            params.controls = [strength, 1. / (scale * scale) as f32, VARIANCE_FLOOR, 0.];
            let p = &ctx.upload_uniform(slots.params, &params)?;
            let downsampled = if let Some(slot) = slots.coarse {
                let mut coarse = ctx.acquire(slot)?.flatten();
                shader::MultiscaleDownsample {
                    p,
                    source: current.read(),
                    output_a: coarse.write(),
                }
                .dispatch_over(ctx.gpu, extent);
                Some(coarse)
            } else {
                None
            };
            let coarse = downsampled.as_ref().unwrap_or(&current).read();
            // Separate moment planes keep individual buffers small at full resolution.
            let mut moments_a = ctx.acquire(slots.moments_a)?.flatten();
            let mut moments_b = ctx.acquire(slots.moments_b)?.flatten();
            let mut moments_c = ctx.acquire(slots.moments_c)?.flatten();
            shader::MultiscaleMoments {
                p,
                source: coarse,
                output_a: moments_a.write(),
                output_b: moments_b.write(),
                output_c: moments_c.write(),
            }
            .dispatch_over(ctx.gpu, extent);
            let mut a = ctx.acquire(slots.a)?.flatten();
            let mut b = ctx.acquire(slots.b)?.flatten();
            let mut weight = ctx.acquire(slots.weight)?.flatten();
            shader::MultiscaleCoefficients {
                p,
                auxiliary_a: moments_a.read(),
                auxiliary_b: moments_b.read(),
                auxiliary_c: moments_c.read(),
                output_a: a.write(),
                output_b: b.write(),
                output_c: weight.write(),
            }
            .dispatch_over(ctx.gpu, extent);
            // The four-component moment plane has room for averaged weights.
            let mut average_a = moments_b;
            let mut average_b = moments_c;
            let mut average_weight = moments_a;
            shader::MultiscaleAverage {
                p,
                auxiliary_a: a.read(),
                auxiliary_b: b.read(),
                auxiliary_c: weight.read(),
                output_a: average_a.write(),
                output_b: average_b.write(),
                output_c: average_weight.write(),
            }
            .dispatch_over(ctx.gpu, extent);
            let mut delta = a;
            drop((b, weight));
            shader::MultiscaleApply {
                p,
                source: coarse,
                auxiliary_a: average_a.read(),
                auxiliary_b: average_b.read(),
                auxiliary_c: average_weight.read(),
                output_a: delta.write(),
            }
            .dispatch_over(ctx.gpu, extent);
            drop((average_a, average_b, average_weight, downsampled));
            params.controls[3] = UPDATE_PHASE;
            let update = ctx.upload_uniform(slots.update, &params)?;
            shader::MultiscaleApply {
                p: &update,
                source: current.read(),
                auxiliary_a: delta.read(),
                auxiliary_b: delta.read(),
                auxiliary_c: delta.read(),
                output_a: spare.write(),
            }
            .dispatch_over(ctx.gpu, full);
            std::mem::swap(&mut current, &mut spare);
        }
        drop(spare);
        let mut output = ctx.zeroed(ports.output, "Multiscale sensor layers")?;
        let p = &uniform;
        let source = current.read();
        let output_a = output.binding();
        match evidence {
            Evidence::Native { original, black } => shader::MultiscaleFinish {
                p,
                source,
                output_a,
                black,
                original,
            }
            .dispatch(ctx),
            Evidence::Calibrated(tables) => {
                shader::MultiscaleFinishCalibrated {
                    p,
                    source,
                    output_a,
                    original: input,
                    calibration: &tables.params,
                    grid_values: tables.grid.binding(),
                    clipping: tables.clipping.binding(),
                }
                .dispatch(ctx);
            }
        }
        Ok(output)
    }
}

#[cfg(test)]
#[path = "multiscale_test.rs"]
mod tests;
