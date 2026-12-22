//! Decorrelates RGB noise through ordered neighborhood updates with supplied variance and weight tables.
//!
//! The reference implementation updates every neighbor after visiting a center.
//! Each GPU destination replays its contributing centers in that same order.

use crate::{
    graph::contract::{
        Builder, InitialContents::Zeroed, ReadBinding, Run, Slot, TableSlot, UniformSlot,
        WriteBinding,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    controls: [f32; 4],
}

pub(crate) struct Prepared {
    params: Params,
    model: [[f32; 2]; 9],
    intensity: Shared<f32>,
    range: Shared<f32>,
}

impl Prepared {
    pub(crate) fn new(
        extent: [u32; 2],
        model: [f64; 9],
        intensity: Vec<f32>,
        range: Vec<f32>,
        strength: f32,
    ) -> Result<Self> {
        if extent.contains(&0)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 7
            || model
                .iter()
                .any(|v| !v.is_finite() || !(*v as f32).is_finite())
            || intensity.len() != 14385
            || intensity.iter().any(|v| !v.is_finite() || *v <= 0.)
            || range.len() != 2048
            || range
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
            || !strength.is_finite()
            || strength <= 0.
        {
            return Err("invalid neighborhood noise parameters".into());
        }
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], 0, 0],
                controls: [strength, 0., 0., 0.],
            },
            model: model.map(|v| {
                let high = v as f32;
                [high, (v - f64::from(high)) as f32]
            }),
            intensity: intensity.into(),
            range: range.into(),
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }

    pub(super) fn account(&self, bytes: &mut RetainedBytes) {
        self.intensity.account(bytes);
        self.range.account(bytes);
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .slice(&self.model)
            .with_shared(&self.intensity)
            .with_shared(&self.range)
    }
}

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::neighborhood_decorrelate);
    crate::gpu::bindings!(color::neighborhood_decorrelate_stats);
}

pub(super) struct Work<P> {
    params: UniformSlot<P, Params>,
    model: TableSlot<P, [f32; 2]>,
    intensity: TableSlot<P, f32>,
    range: TableSlot<P, f32>,
    stats: Slot<P, [f32; 7]>,
}

impl Prepared {
    pub(super) fn declare<P>(&self, b: &mut Builder<P>) -> Work<P> {
        Work {
            params: b.uniform(),
            model: b.table_slot("Neighborhood variance coefficients", self.model.len()),
            intensity: b.table_slot("Neighborhood intensity weights", self.intensity.len()),
            range: b.table_slot("Neighborhood range weights", self.range.len()),
            stats: b.plane(
                "Neighborhood noise statistics",
                Zeroed,
                foveonic_engine::Geometry::Inherited,
            ),
        }
    }

    pub(super) fn apply<P>(
        &self,
        ctx: &mut Run<P>,
        work: Work<P>,
        source: ReadBinding<f32>,
        destination: WriteBinding<f32>,
    ) -> Result<()> {
        let [width, height] = self.extent();
        source.check_size([width, height, 3])?;
        let params = &ctx.upload_uniform(work.params, &self.params)?;
        let model = ctx.upload_declared(work.model, &self.model)?;
        let intensity = ctx.upload_declared(work.intensity, &self.intensity)?;
        let range = ctx.upload_declared(work.range, &self.range)?;

        let mut stats = ctx.acquire(work.stats)?.flatten();
        shader::NeighborhoodNoiseStats {
            source,
            params,
            model: model.binding(),
            intensity: intensity.binding(),
            stats: stats.write(),
        }
        .dispatch(ctx);
        shader::NeighborhoodDecorrelate {
            source,
            params,
            stats: stats.read(),
            range_weights: range.binding(),
            destination,
        }
        .dispatch(ctx);
        Ok(())
    }
}

#[cfg(test)]
#[path = "neighborhood_decorrelate_test.rs"]
mod tests;
