//! Repairs sparse RGB defects with optional four-phase blue ghost and pattern passes.

use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, In,
            InitialContents::{Unspecified, Zeroed},
            Out, PreparedNode, Run, Scratch, Sensor, Transform,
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
    /// Select the native LOW three-component input model. Omitting a HIGH
    /// blue output must not change its six-component repair features.
    pub(crate) fn with_rgb_only(mut self) -> Self {
        self.params.controls[3] = 1.;
        // No snapshots, median or density; the binding still needs one value.
        self.scratch_words = 1;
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

impl PreparedNode for std::sync::Arc<Prepared> {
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
        Ports { source, rgb, blue }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let rgb_needed = ctx.needed(&ports.rgb);
        let blue_needed = ctx.needed(ports.blue.output());
        let rgb = ctx.read(ports.source).binding();
        let (blue, mut phases) = match ports.blue {
            Transform::Pass(pair) => {
                let forwarded = blue_needed.then(|| ctx.forward(pair)).transpose()?;
                if !rgb_needed {
                    return Ok((None, forwarded));
                }
                // The three-component algorithm never reads the phase input.
                (
                    rgb,
                    Blue::ThreeComponent {
                        unused: ctx.scratch_plane_over(
                            "Unused blue binding",
                            Unspecified,
                            [1, 1],
                        )?,
                        forwarded,
                    },
                )
            }
            Transform::Compute { input, output } => (
                ctx.read(input).binding(),
                Blue::FourPhase(ctx.output(output)?),
            ),
        };
        let mut output_rgb = ctx.output(ports.rgb)?;
        let [width, height] = self.extent();
        let complete_blue = !self.rgb_only() && blue_needed;
        let columns = self.params.offsets[3];
        let rows = height.div_ceil(GRID_Y);
        let mut defects = ctx
            .scratch_plane_over::<[u32; 2]>("Sparse defect mask", Unspecified, [columns, rows])?
            .flatten();
        let mut eligible = ctx.scratch_plane_over("Sparse eligible count", Unspecified, [1, 1])?;
        let words = if !self.rgb_only() && !blue_needed {
            // RGB-only demand still needs all four phase snapshots for the clamp.
            width * height * 4
        } else {
            self.scratch_words
        };
        let mut scratch = ctx.scratch_plane_over(
            "Sparse repair phase snapshots and density",
            Zeroed,
            [words, 1],
        )?;
        let lut = complete_blue
            .then(|| ctx.upload_table("Ghost pattern response", &self.lut))
            .transpose()?;
        let response = lut.as_ref().map_or(rgb, |table| table.binding());
        // The sparse grid separates interpolation stores from neighboring reads.
        // Density reconstructs the ordered mask bits from the mask, which nothing
        // changes after it is filled.
        let stages = [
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
        for phase in stages {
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
                params: &ctx.uniform(&params)?,
                rgb: output_rgb.binding(),
                blue: match &mut phases {
                    Blue::FourPhase(output) => output.binding(),
                    Blue::ThreeComponent { unused, .. } => unused.write(),
                },
                defects: defects.write(),
                scratch: scratch.write(),
                response,
                eligible: eligible.write(),
            }
            .dispatch_over(ctx.gpu, extent);
            if matches!(phase, Phase::DirectionalClamp) && !complete_blue {
                break;
            }
        }
        Ok((
            rgb_needed.then_some(output_rgb),
            match phases {
                Blue::FourPhase(output) => blue_needed.then_some(output),
                Blue::ThreeComponent { forwarded, .. } => forwarded,
            },
        ))
    }
}

#[cfg(test)]
#[path = "sparse_repair_test.rs"]
mod tests;
