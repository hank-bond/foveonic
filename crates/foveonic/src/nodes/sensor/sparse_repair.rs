//! Repairs sparse RGB defects with optional four-phase blue ghost and pattern passes.

use crate::gpu::shader::sensor::sparse_repair as shader;
use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard,
    },
    profile::Profile,
    recipe::{Key, Shared},
    source::Result,
};

// The sampling grid, GRID in sparse_repair.wgsl.
const GRID_X: u32 = 16;
const GRID_Y: u32 = 4;
pub(crate) const WORKGROUP: u32 = 8;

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
    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params).join(self.lut.key())
    }
}

pub(crate) struct Output {
    pub(crate) rgb: ReadGuard,
    /// Present only when requested.
    pub(crate) blue: Option<ReadGuard>,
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

pub(crate) fn apply(
    gpu: &Context,
    rgb: &ReadGuard,
    blue: &ReadGuard,
    prepared: &Prepared,
    blue_requested: bool,
    profile: &mut Profile,
) -> Result<Output> {
    let [width, height] = prepared.extent();
    let n = u64::from(width) * u64::from(height);
    let [bw, bh] = prepared.blue_extent();
    if rgb.size() != n * 12 || blue.size() != u64::from(bw) * u64::from(bh) * 4 {
        return Err("sparse repair inputs do not match their extents".into());
    }
    let mut output_rgb = gpu.storage("Sparse repaired RGB", n * 12)?;
    let blue_bytes = if prepared.rgb_only() { 4 } else { n * 16 };
    let mut output_blue = gpu.storage("Sparse repaired blue", blue_bytes)?;
    let complete_blue = !prepared.rgb_only() && blue_requested;
    // RGB needs every phase up to the clamp; the rest only finish blue.
    let last_phase = if complete_blue {
        Phase::SmoothResidual
    } else {
        Phase::DirectionalClamp
    };
    // Hot-pixel and mask words for each cell of the 16 x 4 sampling grid, the
    // only pixels repair flags.
    const WORDS_PER_CELL: u64 = 2;
    let columns = prepared.params.offsets[3];
    let rows = height.div_ceil(GRID_Y);
    let grid_cells = u64::from(columns) * u64::from(rows);
    let mut defects = gpu.storage(
        "Sparse defect mask",
        grid_cells * WORDS_PER_CELL * size_of::<u32>() as u64,
    )?;
    let mut scratch = gpu.storage(
        "Sparse repair phase snapshots and density",
        if !prepared.rgb_only() && !blue_requested {
            // The first four phase snapshots are the complete RGB dependency.
            // Density and the median guide are later.
            n * 4 * 4 + 4
        } else {
            u64::from(prepared.scratch_words) * 4 + 4
        },
    )?;
    // The response table is read only by blue pattern correction. Earlier
    // phases still require a binding, which can borrow an existing read input.
    let lut = if complete_blue {
        gpu.upload("Ghost pattern response", &prepared.lut)?
    } else {
        rgb.clone()
    };
    // The sparse grid separates interpolation stores from neighboring reads.
    // Density reconstructs the ordered mask bits from the mask, which nothing
    // changes after it is filled.
    let phases = [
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
    let count = last_phase as usize + 1;
    let mut trace = gpu.trace(profile.mode.gpu(), count as u32);
    for phase in phases.into_iter().take(count) {
        let (extent, sparse) = match phase {
            Phase::HotPixels
            | Phase::AugmentMask
            | Phase::CountEligible
            | Phase::Interpolation
            | Phase::DirectionalClamp => ([columns, rows], true),
            Phase::Density => ([columns, height], false),
            _ => ([width, height], false),
        };
        let mut params = prepared.params;
        params.shape[2] = phase as u32;
        params.offsets[2] = u32::from(sparse);
        let uniform = gpu.uniform(&params)?;
        gpu.dispatch(
            shader::SPARSE_REPAIR,
            &mut [
                (0, Read(rgb)),
                (1, Read(blue)),
                (2, Read(&uniform)),
                (3, Write(output_rgb.write())),
                (4, Write(output_blue.write())),
                (5, Write(defects.write())),
                (6, Write(scratch.write())),
                (7, Read(&lut)),
            ],
            extent.map(|v| v.div_ceil(WORKGROUP)),
            &mut trace,
        );
    }
    gpu.finish_trace(&trace, profile)?;
    Ok(Output {
        rgb: output_rgb,
        blue: if !blue_requested {
            None
        } else if prepared.rgb_only() {
            Some(blue.clone())
        } else {
            Some(output_blue)
        },
    })
}

#[cfg(test)]
#[path = "sparse_repair_test.rs"]
mod tests;
