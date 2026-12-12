//! Mixes original layers and runs dedicated monochrome filtering, detail, and gain on GPU.
//!
//! Adapted with owner permission from the reference implementation's monochrome modules.

mod apply;
mod parameters;
pub(crate) mod texture;
pub(crate) use apply::apply;
pub(crate) use parameters::{Prepared, Stage};

/// Despeckling leaves this many samples unchanged along the top, bottom and
/// left edges, and one more along the right. The two columns inside the left
/// edge read special-cased neighbours, so a sample that far inside a
/// rectangle's edge matches the whole image. Its shader reads the edge.
pub(crate) const DESPECKLE_EDGE: u32 = 2;
pub(crate) const DESPECKLE_REACH: u32 = DESPECKLE_EDGE + 2;
/// The detail signal reads a 3x3 neighbourhood and is zero on the outer edge.
pub(crate) const SIGNAL_REACH: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Controls {
    /// Actual nonnegative sensor-layer proportions, summing to one.
    pub mix: [f32; 3],
    /// Five reference mono noise presets. Zero skips histogram filtering.
    pub noise: u32,
    /// Five reference column-correction presets.
    pub banding: u32,
    pub detail_enabled: bool,
    pub texture: crate::noise::TextureControls,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            mix: [1. / 3.; 3],
            noise: 2,
            banding: 2,
            detail_enabled: true,
            texture: Default::default(),
        }
    }
}
impl Controls {
    /// Resolve the saved checkbox and neutral amounts at the recipe boundary.
    pub(crate) fn detail(self) -> Option<crate::noise::TextureControls> {
        (self.detail_enabled && !self.texture.is_neutral()).then_some(self.texture)
    }
    pub fn validate(self) -> crate::source::Result<()> {
        crate::noise::Controls {
            texture: self.texture,
            ..Default::default()
        }
        .validate()?;
        if self.mix.iter().any(|v| !v.is_finite() || *v < 0.)
            || (self.mix.iter().sum::<f32>() - 1.).abs() > 0.0001
            || self.noise > 4
            || self.banding > 4
        {
            return Err(
                "mono mix must be nonnegative and sum to one, noise/banding must be in 0..4".into(),
            );
        }
        Ok(())
    }
    pub fn normalized_mix(mix: [f32; 3]) -> crate::source::Result<[f32; 3]> {
        let sum = mix.iter().map(|v| f64::from(*v)).sum::<f64>();
        if mix.iter().any(|v| !v.is_finite() || *v < 0.) || sum <= 0. {
            return Err("mono mix needs nonnegative finite amounts and a positive total".into());
        }
        Ok(mix.map(|v| (f64::from(v) / sum) as f32))
    }
}

#[cfg(test)]
pub(crate) mod tests;
