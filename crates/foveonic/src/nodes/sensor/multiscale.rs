//! Filters sensor-layer color differences with scale-aware supports and a local calibration basis.

use super::calibration::{Calibration, Layers, BLACK_GRID};
use crate::graph::{
    contract::{
        BlackLevels, Builder, Image, In, InitialContents::Zeroed, NodeIdentity, Out, PreparedNode,
        ReadBinding, Run, Scratch, SensorLayers, Table, Uniform,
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

    fn stages(&self) -> [Stage; 3] {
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
}

pub(crate) struct Native {
    pub original: In<Ports, SensorLayers>,
    pub black: In<Ports, BlackLevels>,
}

fn workspace(ctx: &Run<Ports>, [w, h]: [u32; 2], components: u32) -> Result<Scratch<f32>> {
    ctx.scratch_plane_over("Multiscale workspace", Zeroed, [w * components, h])
}

enum Evidence<'a> {
    Native {
        original: ReadBinding<'a, f32>,
        black: ReadBinding<'a, f32>,
    },
    Calibrated {
        clipping: Table<u32>,
        calibration: Uniform<super::calibration::CalibrationParams>,
        grid: Table<f32>,
    },
}

impl PreparedNode for Arc<Prepared> {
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
        Ports {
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
        let full = [self.params.source[2], self.params.source[3]];
        let mut params = self.params;
        let reduced = if let Some((grid, c)) = &self.working {
            let flags = super::highlight::clipping_flags(ctx, Some(*grid))?;
            Some((ctx.upload_table("Multiscale clipping evidence", &flags)?, c))
        } else {
            None
        };
        let mut current = workspace(ctx, full, 3)?;
        let mut spare = None;
        let uniform = ctx.uniform(&params)?;
        let evidence = if let Some((clipping, c)) = reduced {
            let calibration = ctx.uniform(&c.params)?;
            let grid = ctx.upload_table("Multiscale spatial calibration", &c.grid_values)?;
            shader::MultiscalePrepareCalibrated {
                p: &uniform,
                source: input,
                output_a: current.write(),
                calibration: &calibration,
                grid_values: grid.binding(),
            }
            .dispatch_over(ctx.gpu, full);
            Evidence::Calibrated {
                clipping,
                calibration,
                grid,
            }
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
        for Stage {
            scale,
            radius,
            strength,
        } in self.stages()
        {
            let extent = full.map(|v| v / scale);
            params.stage = [extent[0], extent[1], scale, radius];
            params.controls = [strength, 1. / (scale * scale) as f32, VARIANCE_FLOOR, 0.];
            let p = &ctx.uniform(&params)?;
            let downsampled = if scale == 1 {
                None
            } else {
                let mut coarse = workspace(ctx, extent, 3)?;
                shader::MultiscaleDownsample {
                    p,
                    source: current.read(),
                    output_a: coarse.write(),
                }
                .dispatch_over(ctx.gpu, extent);
                Some(coarse)
            };
            let coarse = downsampled.as_ref().unwrap_or(&current).read();
            // Separate moment planes keep individual buffers small at full resolution.
            let mut moments_a = workspace(ctx, extent, MOMENT_COMPONENTS)?;
            let mut moments_b = workspace(ctx, extent, 3)?;
            let mut moments_c = workspace(ctx, extent, 3)?;
            shader::MultiscaleMoments {
                p,
                source: coarse,
                output_a: moments_a.write(),
                output_b: moments_b.write(),
                output_c: moments_c.write(),
            }
            .dispatch_over(ctx.gpu, extent);
            let mut a = workspace(ctx, extent, 3)?;
            let mut b = workspace(ctx, extent, 3)?;
            let mut weight = workspace(ctx, extent, 3)?;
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
            let update = ctx.uniform(&params)?;
            let mut next = match spare.take() {
                Some(buffer) => buffer,
                None => workspace(ctx, full, 3)?,
            };
            shader::MultiscaleApply {
                p: &update,
                source: current.read(),
                auxiliary_a: delta.read(),
                auxiliary_b: delta.read(),
                auxiliary_c: delta.read(),
                output_a: next.write(),
            }
            .dispatch_over(ctx.gpu, full);
            spare = Some(std::mem::replace(&mut current, next));
        }
        let mut output = ctx.zeroed(ports.output, "Multiscale sensor layers")?;
        let p = &ctx.uniform(&params)?;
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
            Evidence::Calibrated {
                clipping,
                calibration,
                grid,
            } => {
                shader::MultiscaleFinishCalibrated {
                    p,
                    source,
                    output_a,
                    original: input,
                    calibration: &calibration,
                    grid_values: grid.binding(),
                    clipping: clipping.binding(),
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
