//! Reconstructs near-saturated channels from GPU cell colors and ordered global color-ratio fits.

use crate::gpu::shader::sensor::dynamic_range as shader;
use crate::{
    gpu::{
        Binding::{Read, Write},
        ReadGuard,
    },
    graph::contract::{Image, Mask, Out, Run},
    source::Result,
};

pub(super) const CELL_SIDE: u32 = 16;
const GRID_COMPONENTS: u64 = 4;
const COEFFICIENT_WORDS: u64 = 8;
const COEFFICIENT_BYTES: u64 = COEFFICIENT_WORDS * size_of::<f32>() as u64;

/// Bytes of the color cells: one per 16 × 16 block when channels are extended,
/// else one unused.
fn grid_bytes([width, height]: [u32; 2], extend: bool) -> u64 {
    let cells = if extend {
        u64::from(width.div_ceil(CELL_SIDE)) * u64::from(height.div_ceil(CELL_SIDE))
    } else {
        1
    };
    cells * GRID_COMPONENTS * size_of::<f32>() as u64
}

/// The color cells and regression coefficients `prepare` allocates.
pub(super) fn temporary_bytes(extent: [u32; 2], extend: bool) -> u64 {
    grid_bytes(extent, extend) + COEFFICIENT_BYTES
}

/// Populate the shared directional-restoration work planes without reading image data on the host.
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare<P>(
    ctx: &mut Run<P>,
    input: &ReadGuard,
    evidence: &ReadGuard,
    unfiltered: &ReadGuard,
    params: &ReadGuard,
    matrix: &ReadGuard,
    work: &mut ReadGuard,
    green_mask: &mut Image<Mask>,
    flags: Out<P, Mask>,
    extend: bool,
) -> Result<Image<Mask>> {
    let gpu = ctx.gpu;
    let extent = ctx.extent;
    let [width, height] = extent;
    let mut grid = gpu.storage("Highlight color cells", grid_bytes(extent, extend))?;
    let mut coefficients = gpu.storage("Highlight color regressions", COEFFICIENT_BYTES)?;
    let mut recovery = ctx.zeroed(flags, "Highlight recovery channel flags")?;
    let mut trace = gpu.trace(ctx.profile.mode.gpu(), 4);
    gpu.dispatch(
        shader::DYNAMIC_RANGE_PREPARE,
        &mut [
            (0, Read(input)),
            (1, Read(params)),
            (3, Write(work.write())),
            (5, Write(green_mask.write())),
            (8, Read(evidence)),
            (10, Read(unfiltered)),
        ],
        [width.div_ceil(8), height.div_ceil(8)],
        &mut trace,
    );
    if extend {
        gpu.dispatch(
            shader::DYNAMIC_RANGE_CELLS,
            &mut [(1, Read(params)), (3, Read(work)), (4, Write(grid.write()))],
            [
                width.div_ceil(CELL_SIDE).div_ceil(8),
                height.div_ceil(CELL_SIDE).div_ceil(8),
            ],
            &mut trace,
        );
        // These small ordered passes preserve which original cells contribute to the fit.
        gpu.dispatch(
            shader::DYNAMIC_RANGE_FIT,
            &mut [
                (1, Read(params)),
                (4, Write(grid.write())),
                (7, Write(coefficients.write())),
            ],
            [1, 1],
            &mut trace,
        );
    }
    gpu.dispatch(
        shader::DYNAMIC_RANGE_APPLY,
        &mut [
            (1, Read(params)),
            (2, Read(matrix)),
            (3, Write(work.write())),
            (4, Read(&grid)),
            (6, Write(recovery.write())),
            (7, Read(&coefficients)),
            (0, Read(input)),
            (8, Read(evidence)),
            (10, Read(unfiltered)),
        ],
        [width.div_ceil(8), height.div_ceil(8)],
        &mut trace,
    );
    gpu.finish_trace(&trace, ctx.profile)?;
    Ok(recovery)
}
