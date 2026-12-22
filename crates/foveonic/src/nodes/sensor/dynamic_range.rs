//! Reconstructs near-saturated channels from GPU cell colors and ordered global color-ratio fits.

use super::highlight_restoration::{Params, Ports};
use crate::{
    graph::contract::{
        Builder, Image, InitialContents::Zeroed, Mask, Out, ReadBinding, Run, Scratch, Slot,
        Uniform,
    },
    source::Result,
};
use foveonic_engine::Geometry::Fixed;

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::dynamic_range);
}

const CELL_SIDE: u32 = 16;
const COEFFICIENT_WORDS: u32 = 8;

pub(super) struct Recovery {
    pub flags: Out<Ports, Mask>,
    grid: Slot<Ports, [f32; 4]>,
    coefficients: Slot<Ports, f32>,
    fit: Option<[u32; 2]>,
}

impl Recovery {
    pub(super) fn declare(
        b: &mut Builder<Ports>,
        flags: Out<Ports, Mask>,
        extent: [u32; 2],
        extend: bool,
    ) -> Self {
        let fit = extend.then(|| extent.map(|n| n.div_ceil(CELL_SIDE)));
        Self {
            flags,
            // The apply shader still binds a cell when channel extension is off.
            grid: b.plane(
                "Highlight color cells",
                Zeroed,
                Fixed(fit.unwrap_or([1, 1])),
            ),
            coefficients: b.plane(
                "Highlight color regressions",
                Zeroed,
                Fixed([COEFFICIENT_WORDS, 1]),
            ),
            fit,
        }
    }

    /// Populate the shared directional-restoration work planes without reading image data on the host.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare(
        self,
        ctx: &mut Run<Ports>,
        pixels: ReadBinding<'_, f32>,
        evidence: ReadBinding<'_, f32>,
        unfiltered: ReadBinding<'_, f32>,
        p: &Uniform<Params>,
        matrix: ReadBinding<'_, [f32; 2]>,
        work: &mut Scratch<f32>,
        green_mask: &mut Image<Mask>,
    ) -> Result<Image<Mask>> {
        let mut grid = ctx.acquire(self.grid)?;
        let mut coefficients = ctx.acquire(self.coefficients)?;
        let mut recovery = ctx.zeroed(self.flags, "Highlight recovery channel flags")?;
        shader::DynamicRangePrepare {
            pixels,
            p,
            work: work.write(),
            green_mask: green_mask.binding(),
            evidence,
            unfiltered,
        }
        .dispatch(ctx);
        if let Some(extent) = self.fit {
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
}
