//! Decorrelates RGB noise through ordered neighborhood updates with supplied variance and weight tables.
//!
//! The reference implementation updates every neighbor after visiting a center.
//! Each GPU destination replays its contributing centers in that same order.

use crate::{
    graph::contract::{ReadBinding, Run, WriteBinding},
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
pub(super) fn apply(
    ctx: &mut Run<impl Sized>,
    source: ReadBinding<f32>,
    prepared: &Prepared,
    destination: WriteBinding<f32>,
) -> Result<()> {
    let [width, height] = prepared.extent();
    source.check_size([width, height, 3])?;
    let params = &ctx.uniform(&prepared.params)?;
    let model = ctx.upload_table("Neighborhood variance coefficients", &prepared.model)?;
    let intensity = ctx.upload_table("Neighborhood intensity weights", &prepared.intensity)?;
    let range = ctx.upload_table("Neighborhood range weights", &prepared.range)?;

    let mut stats = ctx
        .scratch_plane::<[f32; 7]>(
            "Neighborhood noise statistics",
            crate::graph::contract::InitialContents::Zeroed,
        )?
        .flatten();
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
#[cfg(test)]
#[path = "neighborhood_decorrelate_test.rs"]
mod tests;
