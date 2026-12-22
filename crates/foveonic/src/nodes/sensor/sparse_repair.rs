//! Repairs sparse RGB defects with optional four-phase blue ghost and pattern passes.

use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, In,
            InitialContents::{Unspecified, Zeroed},
            Out, PreparedNode, Run, Scratch, Sensor, Slot, TableSlot, Transform, UniformSlot,
        },
        SupportRule::Global,
        Window::Whole,
    },
    recipe::{NodeParameters, Shared},
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::sparse_repair);
}

// The sampling grid, GRID in sparse_repair.wgsl.
const GRID_X: u32 = 16;
const GRID_Y: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    offsets: [u32; 4], // plane size, density offset, grid dispatch, grid columns
    controls: [f32; 4],
    noise_rgb: [[f32; 4]; 3],
    noise_blue: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    scratch_words: u32,
    lut: Shared<f32>,
}

impl Prepared {
    /// Selected single-image sparse grid: columns 16,32,... and rows 4,8,... .
    /// Noise triples describe constant, linear and quadratic variance terms.
    pub(crate) fn new(
        extent: [u32; 2],
        noise_rgb: [f32; 9],
        noise_blue: [f32; 3],
        scale: f32,
        preserve: bool,
    ) -> Result<Self> {
        let [width, height] = extent;
        let cells = u64::from(width) * u64::from(height);
        if cells > u64::from(u32::MAX) {
            return Err("sparse repair geometry exceeds shader indexing".into());
        }
        let buckets = u64::from(width.div_ceil(GRID_X)) * u64::from(height);
        let scratch_words = cells * 5 + buckets * 4 + 4;
        if width < 64
            || height < 20
            || scratch_words > u64::from(u32::MAX)
            || noise_rgb.iter().chain(&noise_blue).any(|v| !v.is_finite())
            || !scale.is_finite()
            || scale <= 0.
        {
            return Err("invalid sparse repair controls or geometry".into());
        }
        let n = cells as u32;
        let density = n * 5;
        let lut: Vec<f32> = (0..1024)
            .map(|i| (1. + (f64::from((i as f32 / 1023.) * 3.) * -2.).tanh()) as f32)
            .collect();
        Ok(Self {
            params: Params {
                shape: [width, height, 0, u32::from(preserve)],
                offsets: [n, density, 0, width.div_ceil(GRID_X)],
                // Threshold divisor, ghost-pattern blend, unused, RGB-only flag.
                controls: [scale, 0.75, 0., 0.],
                noise_rgb: std::array::from_fn(|i| {
                    [
                        noise_rgb[i * 3],
                        noise_rgb[i * 3 + 1],
                        noise_rgb[i * 3 + 2],
                        0.,
                    ]
                }),
                noise_blue: [noise_blue[0], noise_blue[1], noise_blue[2], 0.],
            },
            scratch_words: scratch_words as u32,
            lut: lut.into(),
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    fn mask_extent(&self) -> [u32; 2] {
        [self.params.offsets[3], self.extent()[1].div_ceil(GRID_Y)]
    }
    /// Select the native LOW three-component input model. Omitting a HIGH
    /// blue output must not change its six-component repair features.
    pub(crate) fn with_rgb_only(mut self) -> Self {
        self.params.controls[3] = 1.;
        self
    }
    pub(crate) fn rgb_only(&self) -> bool {
        self.params.controls[3] != 0.
    }
    pub(crate) fn blue_extent(&self) -> [u32; 2] {
        let factor = if self.rgb_only() { 1 } else { 2 };
        self.extent().map(|v| v * factor)
    }
}

impl NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(&self.params);
        visitor.shared(&self.lut);
    }
}

pub(crate) struct Ports {
    pub source: In<Self, Sensor>,
    pub rgb: Out<Self, Sensor>,
    pub blue: Transform<Self, CorrectedSensorBlue>,
    work: Option<Work>,
}

struct Work {
    unused_blue: Option<Slot<Ports, f32>>,
    defects: Slot<Ports, [u32; 2]>,
    eligible: Slot<Ports, u32>,
    scratch: Slot<Ports, f32>,
    lut: Option<TableSlot<Ports, f32>>,
    phases: arrayvec::ArrayVec<(Phase, UniformSlot<Ports, Params>), { PHASES.len() }>,
}

enum Blue {
    ThreeComponent {
        unused: Scratch<f32>,
        forwarded: Option<Image<CorrectedSensorBlue>>,
    },
    FourPhase(Image<CorrectedSensorBlue>),
}

#[derive(Clone, Copy)]
enum Phase {
    Initialize,
    HotPixels,
    AugmentMask,
    CountEligible,
    Interpolation,
    SnapshotForClamp,
    DirectionalClamp,
    Density,
    SnapshotForPattern,
    PatternCorrection,
    MedianGuide,
    SmoothResidual,
}

const PHASES: &[Phase] = &[
    Phase::Initialize,
    Phase::HotPixels,
    Phase::AugmentMask,
    Phase::CountEligible,
    Phase::Interpolation,
    Phase::SnapshotForClamp,
    Phase::DirectionalClamp,
    Phase::Density,
    Phase::SnapshotForPattern,
    Phase::PatternCorrection,
    Phase::MedianGuide,
    Phase::SmoothResidual,
];

impl PreparedNode for std::sync::Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = (Option<Image<Sensor>>, Option<Image<CorrectedSensorBlue>>);
    fn node_label(&self) -> &'static str {
        "repair sparse highlight samples"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let geometry = Fixed(self.blue_extent());
        let source = b.input(Sensor, Global, Whole);
        let rgb = b.output("hlp-repair.rgb", Sensor, Inherited);
        let blue = if self.rgb_only() {
            Transform::Pass(b.rewrite(
                "hlp-repair.blue",
                CorrectedSensorBlue,
                geometry,
                Global,
                Whole,
            ))
        } else {
            Transform::Compute {
                input: b.input_grid(CorrectedSensorBlue, geometry, Global, Whole),
                output: b.output("hlp-repair.blue", CorrectedSensorBlue, geometry),
            }
        };
        let complete_blue = !self.rgb_only() && b.needed(blue.output());
        let work = (b.needed(&rgb) || complete_blue).then(|| {
            b.always_written(&rgb);
            let (unused_blue, words) = match &blue {
                // The three-component algorithm never reads either binding.
                Transform::Pass(_) => (
                    Some(b.plane("Unused blue binding", Unspecified, Fixed([1, 1]))),
                    1,
                ),
                Transform::Compute { output, .. } => {
                    b.always_written(output);
                    // RGB-only demand still needs all four phase snapshots for the clamp.
                    let words = if complete_blue {
                        self.scratch_words
                    } else {
                        self.params.offsets[0] * 4
                    };
                    (None, words)
                }
            };
            let phases = if complete_blue {
                PHASES
            } else {
                &PHASES[..=Phase::DirectionalClamp as usize]
            };
            Work {
                unused_blue,
                defects: b.plane("Sparse defect mask", Unspecified, Fixed(self.mask_extent())),
                eligible: b.plane("Sparse eligible count", Unspecified, Fixed([1, 1])),
                scratch: b.plane(
                    "Sparse repair phase snapshots and density",
                    Zeroed,
                    Fixed([words, 1]),
                ),
                lut: complete_blue.then(|| b.table_slot("Ghost pattern response", self.lut.len())),
                phases: phases.iter().map(|&phase| (phase, b.uniform())).collect(),
            }
        });
        Ports {
            source,
            rgb,
            blue,
            work,
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let rgb_needed = ctx.needed(&ports.rgb);
        let blue_needed = ctx.needed(ports.blue.output());
        let Some(work) = ports.work else {
            let forwarded = match ports.blue {
                Transform::Pass(pair) if blue_needed => Some(ctx.forward(pair)?),
                _ => None,
            };
            return Ok((None, forwarded));
        };
        let rgb = ctx.read(ports.source).binding();
        let (blue, mut blue_output) = match ports.blue {
            Transform::Pass(pair) => (
                rgb,
                Blue::ThreeComponent {
                    unused: ctx.acquire(work.unused_blue.expect("three-component binding"))?,
                    forwarded: blue_needed.then(|| ctx.forward(pair)).transpose()?,
                },
            ),
            Transform::Compute { input, output } => (
                ctx.read(input).binding(),
                Blue::FourPhase(ctx.output(output)?),
            ),
        };
        let mut output_rgb = ctx.output(ports.rgb)?;
        let [width, height] = self.extent();
        let [columns, rows] = self.mask_extent();
        let mut defects = ctx.acquire(work.defects)?.flatten();
        let mut eligible = ctx.acquire(work.eligible)?;
        let mut scratch = ctx.acquire(work.scratch)?;
        let lut = work
            .lut
            .map(|slot| ctx.upload_declared(slot, &self.lut))
            .transpose()?;
        let response = lut.as_ref().map_or(rgb, |table| table.binding());
        // The sparse grid separates interpolation stores from neighboring reads.
        // Density reconstructs the ordered mask bits from the mask, which nothing
        // changes after it is filled.
        for (phase, slot) in work.phases {
            let (extent, sparse) = match phase {
                Phase::HotPixels
                | Phase::AugmentMask
                | Phase::CountEligible
                | Phase::Interpolation
                | Phase::DirectionalClamp => ([columns, rows], true),
                Phase::Density => ([columns, height], false),
                _ => ([width, height], false),
            };
            let mut params = self.params;
            params.shape[2] = phase as u32;
            params.offsets[2] = u32::from(sparse);
            shader::SparseRepair {
                input_rgb: rgb,
                input_blue: blue,
                params: &ctx.upload_uniform(slot, &params)?,
                rgb: output_rgb.binding(),
                blue: match &mut blue_output {
                    Blue::FourPhase(output) => output.binding(),
                    Blue::ThreeComponent { unused, .. } => unused.write(),
                },
                defects: defects.write(),
                scratch: scratch.write(),
                response,
                eligible: eligible.write(),
            }
            .dispatch_over(ctx.gpu, extent);
        }
        Ok((
            rgb_needed.then_some(output_rgb),
            match blue_output {
                Blue::FourPhase(output) => blue_needed.then_some(output),
                Blue::ThreeComponent { forwarded, .. } => forwarded,
            },
        ))
    }
}

#[cfg(test)]
#[path = "sparse_repair_test.rs"]
mod tests;
