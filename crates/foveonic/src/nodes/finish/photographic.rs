//! Defines shared photographic controls and luminance-scaled GPU finishing parameters.

use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{Builder, Image, In, Kind, Linear, Out, Read, Run},
        SupportRule, Window,
    },
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

pub(crate) mod local_contrast;
pub(crate) mod sharpen;
pub(crate) mod tone;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    #[default]
    Reference,
    Universal,
}
impl Method {
    pub fn label(self) -> &'static str {
        match self {
            Self::Reference => "Camera",
            Self::Universal => "Universal",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Sharpening {
    pub method: Method,
    pub amount: f32,
    /// Gaussian sigma in native image pixels.
    pub radius: f32,
    /// Minimum high-pass difference in square-root brightness.
    pub threshold: f32,
    pub halo_suppression: f32,
}
impl Default for Sharpening {
    fn default() -> Self {
        Self {
            method: Method::Reference,
            amount: 0.,
            radius: 0.8,
            threshold: 0.01,
            halo_suppression: 0.5,
        }
    }
}
impl Sharpening {
    pub fn is_active(self) -> bool {
        self.method == Method::Universal && self.amount != 0.
    }
    pub(crate) fn validate(self) -> Result<()> {
        if !(0. ..=4.).contains(&self.amount)
            || !(0.3..=4.).contains(&self.radius)
            || !(0. ..=0.2).contains(&self.threshold)
            || !(0. ..=1.).contains(&self.halo_suppression)
        {
            return Err("invalid universal sharpening controls".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Controls {
    pub tone_method: Method,
    pub base_response: super::base_response::BaseResponse,
    pub saturation_method: Method,
    pub perceptual: super::perceptual_grade::Controls,
    /// Anchored midtone shaping after spatial HDR. Zero is neutral.
    pub brightness: f32,
    pub color_editor: super::color_editor::Controls,
    /// Neutral-centered multiscale local contrast, independent of reconstruction.
    pub local_contrast: f32,
    pub sharpening: Sharpening,
}
impl Controls {
    pub(crate) fn validate(self) -> Result<()> {
        self.color_editor.validate()?;
        self.perceptual.validate()?;
        if !(-1. ..=1.).contains(&self.brightness) {
            return Err("brightness must be in -1..1".into());
        }
        if !(-1. ..=1.).contains(&self.local_contrast) {
            return Err("local contrast must be in -1..1".into());
        }
        self.sharpening.validate()
    }
}

/// Luminance weights declare brightness units. Spatial filters use normalized
/// brightness while scalar gains preserve the input RGB code scale.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Params {
    /// Width, height, spatial stride/radius and axis for filter dispatches.
    pub shape: [u32; 4],
    /// Tone: contrast. Brightness: rational-curve gain. Sharpen: amount/threshold/halo/sigma.
    /// Local contrast uses the gain adjustment for the current band.
    pub values: [f32; 4],
    pub luma: [f32; 4],
}

pub(crate) struct Ports<T> {
    pub input: In<Self, T>,
    pub output: Out<Self, T>,
}

impl Ports<Linear> {
    fn spatial(b: &mut Builder<Self>, label: &'static str, space: ColorSpace, radius: u32) -> Self {
        let rgb = Linear(space);
        Self {
            input: b.input(
                rgb,
                SupportRule::Halo {
                    radius,
                    alignment: 1,
                },
                Window::Whole,
            ),
            output: b.output(label, rgb, Inherited),
        }
    }
}

impl<T: Kind> Ports<T> {
    fn images<'a>(self, ctx: &Run<'a, '_, Self>, rgb: T) -> Result<(Read<'a, T>, Image<T>)> {
        let input = ctx.read(self.input);
        if !input.matches_grid(rgb, ctx.extent) {
            return Err("photographic input geometry mismatch".into());
        }
        Ok((input, ctx.output(self.output)?))
    }
}

pub(crate) fn luminance(space: ColorSpace) -> [f32; 4] {
    // D50-adapted Y colorants from the same embedded profiles as output mapping.
    match space {
        ColorSpace::Srgb => [14578., 46985., 3973., 0.],
        ColorSpace::AdobeRgb => [20389., 41004., 4143., 0.],
        ColorSpace::ProPhotoRgb => [18878., 46653., 5., 0.],
    }
    .map(|v| v / 65536.)
}

#[cfg(test)]
#[path = "photographic_test.rs"]
mod tests;
