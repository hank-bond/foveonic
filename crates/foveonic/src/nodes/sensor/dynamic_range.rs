//! Reconstructs near-saturated channels from GPU cell colors and ordered global color-ratio fits.

use super::highlight_restoration::Params;
use crate::{
    graph::contract::{
        Image, InitialContents::Zeroed, Mask, Out, ReadBinding, Run, Scratch, Uniform,
    },
    source::Result,
};
mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::dynamic_range);
}

pub(super) const CELL_SIDE: u32 = 16;
const GRID_COMPONENTS: u64 = 4;
const COEFFICIENT_WORDS: u64 = 8;
const COEFFICIENT_BYTES: u64 = COEFFICIENT_WORDS * size_of::<f32>() as u64;

/// Grid of the color cells: one per 16 × 16 block when channels are extended,
/// else one unused.
fn grid_extent(extent: [u32; 2], extend: bool) -> [u32; 2] {
    if extend {
        extent.map(|n| n.div_ceil(CELL_SIDE))
    } else {
        [1, 1]
    }
}

/// The color cells and regression coefficients `prepare` allocates.
pub(super) fn temporary_bytes(extent: [u32; 2], extend: bool) -> u64 {
    let [w, h] = grid_extent(extent, extend);
    u64::from(w) * u64::from(h) * GRID_COMPONENTS * size_of::<f32>() as u64 + COEFFICIENT_BYTES
}

/// Populate the shared directional-restoration work planes without reading image data on the host.
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare<P>(
    ctx: &mut Run<P>,
    pixels: ReadBinding<'_, f32>,
    evidence: ReadBinding<'_, f32>,
    unfiltered: ReadBinding<'_, f32>,
    p: &Uniform<Params>,
    matrix: ReadBinding<'_, [f32; 2]>,
    work: &mut Scratch<f32>,
    green_mask: &mut Image<Mask>,
    flags: Out<P, Mask>,
    extend: bool,
) -> Result<Image<Mask>> {
    let extent = grid_extent(ctx.extent, extend);
    let mut grid = ctx.scratch_plane_over("Highlight color cells", Zeroed, extent)?;
    let mut coefficients = ctx.scratch_plane_over(
        "Highlight color regressions",
        Zeroed,
        [COEFFICIENT_WORDS as u32, 1],
    )?;
    let mut recovery = ctx.zeroed(flags, "Highlight recovery channel flags")?;
    shader::DynamicRangePrepare {
        pixels,
        p,
        work: work.write(),
        green_mask: green_mask.binding(),
        evidence,
        unfiltered,
    }
    .dispatch(ctx);
    if extend {
        shader::DynamicRangeCells {
            p,
            work: work.read(),
            grid: grid.write(),
        }
        .dispatch_over(ctx.gpu, extent);
        shader::DynamicRangeFit {
            p,
            grid: grid.write(),
            coefficients: coefficients.write(),
        }
        .dispatch_groups(ctx.gpu, [1, 1]);
    }
    shader::DynamicRangeApply {
        pixels,
        p,
        matrix,
        work: work.write(),
        grid: grid.read(),
        recovery_mask: recovery.binding(),
        coefficients: coefficients.read(),
        evidence,
        unfiltered,
    }
    .dispatch(ctx);
    Ok(recovery)
}
