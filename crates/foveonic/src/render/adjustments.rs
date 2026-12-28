//! Authored choices shared across camera pipelines, independent of the nodes that use them.

use super::{
    MerrillBandingControls, MerrillNoiseMethod, MerrillSpeckleControls, PhotographicMethod,
    UniversalSharpening,
};
use crate::noise::TextureControls;
use foveonic_derive::ControlInputs;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, ControlInputs)]
#[serde(default)]
#[control_prefix("/noise")]
pub struct Noise {
    #[control]
    pub enabled: bool,
    #[control]
    pub method: MerrillNoiseMethod,
    #[control]
    pub chroma: u32,
    #[control]
    pub color_luminance: u32,
    #[control]
    pub monochrome_luminance: u32,
    pub banding: MerrillBandingControls,
    pub speckles: MerrillSpeckleControls,
    pub neutralize_shadows: crate::nodes::finish::shadow_neutralize::Controls,
}

impl Default for Noise {
    fn default() -> Self {
        Self {
            enabled: true,
            method: Default::default(),
            chroma: 2,
            color_luminance: 2,
            monochrome_luminance: 2,
            banding: Default::default(),
            speckles: Default::default(),
            neutralize_shadows: Default::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, ControlInputs)]
#[serde(default)]
#[control_prefix("/detail")]
pub struct Detail {
    pub restoration: Restoration,
    pub sharpening: Sharpening,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, ControlInputs)]
#[serde(default)]
#[control_prefix("/detail/restoration")]
pub struct Restoration {
    #[control]
    pub enabled: bool,
    pub texture: TextureControls,
    #[control]
    pub color_smooth_crisp: f32,
    #[control]
    pub monochrome_smooth_crisp: Option<f32>,
}
impl Default for Restoration {
    fn default() -> Self {
        Self {
            enabled: true,
            texture: Default::default(),
            color_smooth_crisp: 1.,
            monochrome_smooth_crisp: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, ControlInputs)]
#[serde(default)]
#[control_prefix("/detail/sharpening")]
pub struct Sharpening {
    #[control]
    pub enabled: bool,
    #[control]
    pub method: PhotographicMethod,
    /// None follows the camera's recommendation for the chosen rendering.
    #[control]
    pub camera_amount: Option<f32>,
    pub universal: UniversalSharpening,
}
impl Default for Sharpening {
    fn default() -> Self {
        Self {
            enabled: true,
            method: PhotographicMethod::Reference,
            camera_amount: None,
            universal: Default::default(),
        }
    }
}
impl Sharpening {
    pub(crate) const CAMERA_RANGE: std::ops::RangeInclusive<f32> = 0. ..=4.;

    pub fn active_universal(self) -> Option<UniversalSharpening> {
        (self.enabled
            && self.method == PhotographicMethod::Universal
            && self.universal.amount != 0.)
            .then_some(self.universal)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonochromeControls {
    pub mix: [f32; 3],
}
impl Default for MonochromeControls {
    fn default() -> Self {
        Self { mix: [1. / 3.; 3] }
    }
}
impl MonochromeControls {
    pub fn normalized_mix(mix: [f32; 3]) -> crate::source::Result<[f32; 3]> {
        let sum = mix.iter().map(|v| f64::from(*v)).sum::<f64>();
        if mix.iter().any(|v| !v.is_finite() || *v < 0.) || sum <= 0. {
            return Err("mono mix needs nonnegative finite amounts and a positive total".into());
        }
        Ok(mix.map(|v| (f64::from(v) / sum) as f32))
    }
}
