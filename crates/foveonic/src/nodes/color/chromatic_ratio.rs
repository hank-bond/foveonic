//! Suppresses channel noise by blending RGB ratios toward calibrated quadratic color curves.
//!
//! The finite positive-RGB contract follows the reference implementation's CSR worker.

use crate::{
    graph::contract::{ReadBinding, Run, WriteBinding},
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};

const INTENSITY_ENTRIES: usize = 14_385;
const INTENSITY_STRENGTH: f32 = 52.;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    extent: [u32; 2],
    padding: [u32; 2],
    gains: [f32; 4],
}

pub(crate) struct Prepared {
    params: Params,
    coefficients: Shared<[f32; 2]>,
    intensity: Shared<f32>,
}

impl Prepared {
    /// Model order is constant RGB, linear RGB, quadratic RGB. Gains remain
    /// independent of the model and are undone after each ratio replacement.
    pub(crate) fn new(extent: [u32; 2], gains: [f64; 3], model: [f64; 9]) -> Result<Self> {
        if extent.contains(&0)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || gains
                .iter()
                .any(|v| !v.is_finite() || *v <= 0. || !(*v as f32).is_finite())
            || model
                .iter()
                .any(|v| !v.is_finite() || !(*v as f32).is_finite())
        {
            return Err("invalid chromatic ratio controls".into());
        }
        let coefficients: Vec<[f32; 2]> = model
            .into_iter()
            .chain(gains)
            .map(|v| {
                let high = v as f32;
                [high, (v - f64::from(high)) as f32]
            })
            .collect();
        let mut intensity: Vec<_> = (0..INTENSITY_ENTRIES)
            .map(|i| {
                let x = (INTENSITY_ENTRIES - i) as f32 / INTENSITY_ENTRIES as f32;
                ((x.powf(4.) + 1.) * 104.) * 0.5
            })
            .collect();
        intensity[INTENSITY_ENTRIES - 1] = INTENSITY_STRENGTH;
        Ok(Self {
            params: Params {
                extent,
                padding: [0; 2],
                gains: [gains[0] as f32, gains[1] as f32, gains[2] as f32, 0.],
            },
            coefficients: coefficients.into(),
            intensity: intensity.into(),
        })
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        self.params.extent
    }
    pub(super) fn account(&self, bytes: &mut RetainedBytes) {
        self.intensity.account(bytes);
        self.coefficients.account(bytes);
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .with_shared(&self.coefficients)
            .with_shared(&self.intensity)
    }
}

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::chromatic_ratio);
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
    shader::ChromaticRatio {
        source,
        p: params,
        coefficients: ctx
            .upload_table("Chromatic ratio coefficients", &prepared.coefficients)?
            .binding(),
        intensity: ctx
            .upload_table("Chromatic ratio intensity strengths", &prepared.intensity)?
            .binding(),
        destination,
    }
    .dispatch(ctx);
    Ok(())
}
#[cfg(test)]
#[path = "chromatic_ratio_test.rs"]
mod tests;
