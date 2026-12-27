//! Keeps GPU images with their photo settings and defines crop and orientation views.

pub use crate::color_space::ColorSpace;
use crate::nodes::sensor::calibration::EncodeParams;
use crate::render::RenderRequest;
use crate::source::Metadata;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Three interleaved f32 components, 12 bytes per pixel.
    Rgb32Float,
    /// One floating component per pixel, for masks and diagnostic fields.
    Scalar32Float,
    /// RGBA32Float texture. Alpha is one and RGB can retain negative values.
    Rgba32FloatTexture,
    /// Half-float RGBA for photographic display, half the memory of Float32.
    Rgba16FloatTexture,
    /// RGB16 in two u32 words per pixel. The final 16 bits are padding.
    PackedRgb16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    /// Original camera RGB codes, including blue averaged over a sensor cell.
    SensorRgb,
    /// Original full-resolution blue sensor codes.
    SensorBlue,
    /// Low-resolution camera RGB after offset and code-scale correction.
    CorrectedSensorRgb,
    /// High-resolution blue after offset, code-scale correction and upper cap.
    CorrectedSensorBlue,
    SensorLayers,
    /// Binary diagnostic mask on the complete physical sensor grid.
    SensorMask,
    ScalarField,
    /// Single-channel monochrome brightness in linear camera-code units.
    Monochrome,
    /// Luminance ratio. One leaves brightness unchanged and the display range is 0..2.
    LuminanceRatio,
    /// Signed reconstruction detail in camera code units. The display range is −1000..1000.
    SignedDetail,
    CalibratedLayers,
    /// Signed linear codes awaiting the reconstruction finalizer's required gain.
    NormalizedCodeRgb,
    /// Linear-light RGB stored as integral codes, with a recipe-defined nominal white.
    LinearCodeRgb,
    /// Signed root-domain RGB in the calibrated color basis, stored as integral code values.
    SignedCodeRgb,
    /// Unsigned16 RGB codes, represented as integral Float32 values.
    UnsignedCodeRgb,
    /// Camera-color RGB in linear codes. Description declares their nominal white.
    LinearRgb(ColorSpace),
    /// Tone-mapped components in linear working primaries.
    ToneMappedRgb(ColorSpace),
    EncodedRgb16(crate::render::TiffColorSpace),
}

impl Space {
    /// Canonical graph-buffer storage. Materialized textures declare their own layout.
    pub fn buffer_layout(self) -> Layout {
        match self {
            Self::SensorBlue
            | Self::CorrectedSensorBlue
            | Self::ScalarField
            | Self::SensorMask
            | Self::Monochrome
            | Self::LuminanceRatio
            | Self::SignedDetail => Layout::Scalar32Float,
            Self::EncodedRgb16(_) => Layout::PackedRgb16,
            Self::SensorRgb
            | Self::CorrectedSensorRgb
            | Self::SensorLayers
            | Self::CalibratedLayers
            | Self::NormalizedCodeRgb
            | Self::LinearCodeRgb
            | Self::SignedCodeRgb
            | Self::UnsignedCodeRgb
            | Self::LinearRgb(_)
            | Self::ToneMappedRgb(_) => Layout::Rgb32Float,
        }
    }

    /// These intermediate planes expose their complete physical grid for inspection.
    pub(crate) fn uses_full_sensor_view(self) -> bool {
        matches!(
            self,
            Self::SensorRgb
                | Self::SensorBlue
                | Self::CorrectedSensorRgb
                | Self::CorrectedSensorBlue
                | Self::SensorMask
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Description {
    /// Nominal white for LinearRgb code buffers. Other spaces ignore this field.
    pub linear_white: u32,
    /// Physical storage dimensions.
    pub extent: [u32; 2],
    pub layout: Layout,
    pub space: Space,
    /// The prepared camera view has been materialized into storage.
    /// Authored composition remains a view on a rendered buffer.
    pub view_baked: bool,
}

impl Description {
    pub(crate) fn new(extent: [u32; 2], space: Space) -> Self {
        Self {
            extent,
            linear_white: 4095,
            layout: space.buffer_layout(),
            space,
            view_baked: false,
        }
    }

    pub fn byte_len(self) -> u64 {
        self.checked_byte_len().expect("image byte length overflow")
    }

    pub(crate) fn checked_byte_len(self) -> Option<u64> {
        let pixels = u64::from(self.extent[0]) * u64::from(self.extent[1]);
        pixels.checked_mul(match self.layout {
            Layout::Rgb32Float => 12,
            Layout::Scalar32Float => 4,
            Layout::Rgba32FloatTexture => 16,
            Layout::Rgba16FloatTexture | Layout::PackedRgb16 => 8,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct View {
    /// Half-open active rectangle in physical storage coordinates.
    pub crop: [u32; 4],
    pub rotation: u32,
    /// Final oriented dimensions, including requested output resizing.
    pub extent: [u32; 2],
    /// For a patch, the whole photograph's sampling and the patch's place in
    /// it. None for an image that is its own whole.
    pub sampling: Option<Sampling>,
}

pub(crate) type SamplingUniform = [u32; 12];

/// The whole photograph's sampling, kept by a patch. Each of its samples is
/// read exactly where the whole image reads it, so the patch equals the same
/// part of the whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sampling {
    /// The whole view's crop on the whole image's storage.
    pub crop: [u32; 4],
    /// The whole view's oriented dimensions.
    pub extent: [u32; 2],
    /// This image's first sample within the whole view.
    pub offset: [u32; 2],
    /// This image's storage origin on the whole image's storage.
    pub origin: [u32; 2],
}

/// How far past the samples a view shows floating rounding can move its
/// bilinear reads.
const ROUNDING_REACH: u32 = 1;

impl View {
    /// The storage a render must compute for this view: its crop, which
    /// holds the samples its bilinear reads need, a margin against floating
    /// rounding, and the neighbourhoods white balance and Color Range picks
    /// average. A haze pick needs a camera-basis guide, which is never a
    /// patch.
    pub(crate) fn reads(self) -> [u32; 4] {
        use crate::nodes::finish::{color_editor, white_balance};
        let reach = ROUNDING_REACH
            .max(white_balance::PICK_REACH)
            .max(color_editor::PICK_REACH);
        let [l, t, r, b] = self.crop;
        [
            l.saturating_sub(reach),
            t.saturating_sub(reach),
            r + reach,
            b + reach,
        ]
    }

    /// The rectangle of `storage` a picker's neighbourhood may read: the
    /// whole view's crop, where this image stores it, so a patch's pick reads
    /// the samples the whole view's pick reads.
    pub(crate) fn pick_bounds(self, storage: [u32; 2]) -> [u32; 4] {
        let whole = self.whole();
        std::array::from_fn(|i| {
            whole.crop[i]
                .saturating_sub(whole.origin[i % 2])
                .min(storage[i % 2])
        })
    }

    /// The whole view this view is part of, and its place in it. A whole
    /// image is its own whole.
    pub(crate) fn whole(self) -> Sampling {
        self.sampling.unwrap_or(Sampling {
            crop: self.crop,
            extent: self.extent,
            offset: [0; 2],
            origin: [0; 2],
        })
    }

    /// The view kernel's uniform: the whole view's crop, extent, this image's
    /// offset in it and its storage origin.
    pub(crate) fn sampling_uniform(self) -> SamplingUniform {
        let Sampling {
            crop,
            extent,
            offset,
            origin,
        } = self.whole();
        let [l, t, r, b] = crop;
        [
            l, t, r, b, extent[0], extent[1], offset[0], offset[1], origin[0], origin[1], 0, 0,
        ]
    }
}

impl View {
    /// The storage rectangle the view shows for `output`, a rectangle of its
    /// extent. An axis shown at its stored size shows exactly the matching
    /// samples. A resampled axis covers both bilinear neighbours of every
    /// sample position, widened by one sample against floating rounding.
    pub(crate) fn source_rectangle(self, output: [u32; 4]) -> crate::source::Result<[u32; 4]> {
        let [left, top, right, bottom] = self.crop;
        let [x0, y0, x1, y1] = output;
        if left >= right
            || top >= bottom
            || x0 >= x1
            || y0 >= y1
            || x1 > self.extent[0]
            || y1 > self.extent[1]
        {
            return Err("invalid view rectangle".into());
        }
        let size = [right - left, bottom - top];
        let oriented = if self.rotation.is_multiple_of(180) {
            size
        } else {
            [size[1], size[0]]
        };
        // The oriented rectangle each output axis reads, as in sample.wgsl.
        let [a0, b0, a1, b1] = {
            let axis = |first: u32, end: u32, axis: usize| {
                let (size, shown) = (oriented[axis], self.extent[axis]);
                if size == shown {
                    return (first, end);
                }
                let position = |x: f64| {
                    ((x + 0.5) * f64::from(size) / f64::from(shown) - 0.5)
                        .clamp(0., f64::from(size - 1))
                        .floor() as u32
                };
                (
                    position(f64::from(first)).saturating_sub(1),
                    (position(f64::from(end) - 1.) + 3).min(size),
                )
            };
            let (a0, a1) = axis(x0, x1, 0);
            let (b0, b1) = axis(y0, y1, 1);
            [a0, b0, a1, b1]
        };
        Ok(match self.rotation {
            0 => [left + a0, top + b0, left + a1, top + b1],
            90 => [left + b0, bottom - a1, left + b1, bottom - a0],
            180 => [right - a1, bottom - b1, right - a0, bottom - b0],
            270 => [right - b1, top + a0, right - b0, top + a1],
            _ => return Err("invalid view rotation".into()),
        })
    }

    /// Refuse a picker position outside the view.
    fn check_pick(uv: [f32; 2]) -> crate::source::Result<()> {
        if uv.iter().any(|v| !v.is_finite() || !(0. ..=1.).contains(v)) {
            return Err("Pick inside the photograph.".into());
        }
        Ok(())
    }

    /// Where a picker position lies in the whole view, normalised to it.
    fn whole_uv(self, uv: [f32; 2]) -> [f32; 2] {
        let Some(sampling) = self.sampling else {
            return uv;
        };
        std::array::from_fn(|axis| {
            ((sampling.offset[axis] as f32 + uv[axis] * self.extent[axis] as f32)
                / sampling.extent[axis] as f32)
                .min(1.)
        })
    }

    /// Map a picker position in the oriented crop back into physical storage.
    /// A patch picks the sample the whole view shows there.
    pub(crate) fn pixel_at_uv(self, uv: [f32; 2]) -> crate::source::Result<[u32; 2]> {
        Self::check_pick(uv)?;
        if let Some(sampling) = self.sampling {
            let whole = View {
                crop: sampling.crop,
                rotation: self.rotation,
                extent: sampling.extent,
                sampling: None,
            };
            let [x, y] = whole.pixel_at_uv(self.whole_uv(uv))?;
            let [l, t, r, b] = self.crop;
            return Ok([
                (x - sampling.origin[0]).clamp(l, r - 1),
                (y - sampling.origin[1]).clamp(t, b - 1),
            ]);
        }
        let [l, t, r, b] = self.crop;
        if l >= r || t >= b {
            return Err("Cannot sample an empty image.".into());
        }
        let [w, h] = if matches!(self.rotation, 90 | 270) {
            [b - t, r - l]
        } else {
            [r - l, b - t]
        };
        let x = ((uv[0] * w as f32) as u32).min(w - 1);
        let y = ((uv[1] * h as f32) as u32).min(h - 1);
        match self.rotation {
            0 => Ok([l + x, t + y]),
            90 => Ok([l + y, b - 1 - x]),
            180 => Ok([r - 1 - x, b - 1 - y]),
            270 => Ok([r - 1 - y, t + x]),
            _ => Err("Unsupported picker orientation.".into()),
        }
    }
}

#[test]
fn picker_coordinates_follow_crop_rotation_and_inclusive_uv_edges() {
    for (rotation, first, last) in [
        (0, [10, 20], [29, 49]),
        (90, [10, 49], [29, 20]),
        (180, [29, 49], [10, 20]),
        (270, [29, 20], [10, 49]),
    ] {
        let view = View {
            sampling: None,
            crop: [10, 20, 30, 50],
            rotation,
            extent: [20, 30],
        };
        assert_eq!(view.pixel_at_uv([0., 0.]).unwrap(), first);
        assert_eq!(view.pixel_at_uv([1., 1.]).unwrap(), last);
        assert!(view.pixel_at_uv([f32::NAN, 0.]).is_err());
        assert!(view.pixel_at_uv([-0.1, 0.]).is_err());
    }
}

/// Lets only this crate reach the image a shown value holds.
pub struct Token(());

/// An image that can be shown: a whole render or a patch. Views, scopes and
/// picks take either. Exports take a whole render, which a patch never is.
pub trait Shown {
    #[doc(hidden)]
    fn rendered(&self, token: Token) -> &RenderedImage;
    fn view(&self) -> View {
        self.rendered(Token(())).view()
    }
    fn description(&self) -> Description {
        self.rendered(Token(())).description
    }
    fn settings(&self) -> &RenderRequest {
        &self.rendered(Token(())).settings
    }
    fn source_metadata(&self) -> &Metadata {
        &self.rendered(Token(())).metadata
    }
}
impl Shown for RenderedImage {
    fn rendered(&self, _: Token) -> &RenderedImage {
        self
    }
}
impl<T: Shown + ?Sized> Shown for Box<T> {
    fn rendered(&self, token: Token) -> &RenderedImage {
        (**self).rendered(token)
    }
}
impl<T: Shown + ?Sized> Shown for &T {
    fn rendered(&self, token: Token) -> &RenderedImage {
        (**self).rendered(token)
    }
}

/// The image a shown value holds, for the views, scopes and picks of this crate.
pub(crate) fn rendered(shown: &(impl Shown + ?Sized)) -> &RenderedImage {
    shown.rendered(Token(()))
}

/// Part of a whole render, for drawing: it can be shown, measured and
/// picked like the whole render it is part of, and never exported.
#[derive(Clone)]
pub struct Patch(pub(crate) RenderedImage);
impl Shown for Patch {
    fn rendered(&self, _: Token) -> &RenderedImage {
        &self.0
    }
}

/// An immutable GPU snapshot with source metadata and rendering settings.
/// Its read claim keeps the samples unchanged even when later renders reuse storage.
#[derive(Clone)]
pub struct RenderedImage {
    pub(crate) buffer: crate::gpu::ReadGuard,
    pub(crate) description: Description,
    pub(crate) view: View,
    pub(crate) metadata: Arc<Metadata>,
    pub(crate) settings: RenderRequest,
    pub(crate) owner: Arc<()>,
    pub(crate) dehaze_basis: Option<crate::nodes::finish::dehaze::Basis>,
    pub(crate) regional: Option<crate::rotation::Regional>,
}

impl RenderedImage {
    pub(crate) fn buffer(&self) -> &crate::gpu::ReadGuard {
        &self.buffer
    }
    /// The storage sample a picker position shows, read where the view
    /// kernel reads it.
    pub(crate) fn pixel_at_uv(&self, uv: [f32; 2]) -> crate::source::Result<[u32; 2]> {
        let view = self.view();
        let Some(mapping) = self.affine_mapping() else {
            return view.pixel_at_uv(uv);
        };
        View::check_pick(uv)?;
        let whole = view.whole();
        let q = view.whole_uv(uv).map(f64::from);
        Ok(std::array::from_fn(|i| {
            let [l, r] = [whole.crop[i], whole.crop[i + 2] - 1].map(f64::from);
            let at = (f64::from(mapping[i][0]) * q[0]
                + f64::from(mapping[i][1]) * q[1]
                + f64::from(mapping[i][2]))
            .round()
            .clamp(l, r) as u32;
            (at - whole.origin[i]).clamp(view.crop[i], view.crop[i + 2] - 1)
        }))
    }

    /// The affine map from positions in the whole view, normalised to it, to
    /// whole storage, when the view shows a finely rotated composition, and
    /// None when it reads its crop. This is the one choice between the two:
    /// the view kernel, scopes and picks follow it. A patch keeps the whole
    /// photograph's sampling and reads through the whole view's map.
    pub(crate) fn affine_mapping(&self) -> Option<[[f32; 4]; 2]> {
        let rotation = self.settings.recipe.rotation;
        if rotation.degrees == 0. {
            return None;
        }
        if self.regional.is_some() {
            let whole = self.view.whole();
            let whole = View {
                crop: whole.crop,
                rotation: self.view.rotation,
                extent: whole.extent,
                sampling: None,
            };
            return Some(rotation.mapping(whole, self.settings.recipe.crop));
        }
        if self.description.space.uses_full_sensor_view()
            || self.settings.parameters.preview_region.is_some()
        {
            return None;
        }
        Some(rotation.mapping(self.view, self.settings.recipe.crop))
    }
    pub fn description(&self) -> Description {
        self.description
    }
    pub fn view(&self) -> View {
        if let Some(region) = self.regional {
            let quarter_turns_only = self.settings.recipe.rotation.degrees == 0.;
            let turns = if quarter_turns_only {
                u32::from(self.settings.recipe.rotation.turns)
            } else {
                0
            };
            // Quarter turns show the camera's whole view turned, before the
            // authored crop, with the patch at its requested place in it. Fine
            // rotation shows the whole view as the whole render does, through
            // its crop, whose window the patch's place is relative to.
            let sampling = self.view.sampling.map(|mut sampling| {
                let rotation = self.settings.recipe.rotation;
                let window = if quarter_turns_only {
                    let [width, height] = rotation.oriented_extent(sampling.extent);
                    [0, 0, width, height]
                } else {
                    self.settings
                        .recipe
                        .crop
                        .pixels(rotation.extent(sampling.extent))
                };
                sampling.extent = [window[2] - window[0], window[3] - window[1]];
                if let Some([x, y, ..]) = self.settings.parameters.preview_region {
                    sampling.offset = [x - window[0], y - window[1]];
                }
                sampling
            });
            View {
                extent: region.extent,
                rotation: (self.view.rotation + turns * 90) % 360,
                sampling,
                ..self.view
            }
        } else if self.description.space.uses_full_sensor_view()
            || self.settings.parameters.preview_region.is_some()
        {
            self.view
        } else {
            self.settings.recipe.rotation.view(
                self.view,
                self.settings.recipe.crop,
                self.settings.parameters.output_size,
            )
        }
    }
    /// The prepared camera view before the authored crop.
    pub fn uncropped_view(&self) -> View {
        self.view
    }
    /// Replace saved composition while sharing unchanged photographic samples.
    /// Regional and output-sized results require a new authoritative render.
    pub fn with_composition(
        &self,
        crop: crate::crop::Crop,
        rotation: crate::rotation::Rotation,
    ) -> crate::source::Result<Self> {
        crop.validate()?;
        rotation.validate()?;
        if self.settings.parameters.preview_region.is_some()
            || self.settings.parameters.output_size.is_some()
        {
            return Err("composition requires an unresized whole-frame image".into());
        }
        let mut image = self.clone();
        image.settings.recipe.crop = crop;
        image.settings.recipe.rotation = rotation;
        Ok(image)
    }
    /// Present the camera-oriented source for draft rotation, retaining immutable samples.
    pub fn without_composition(&self) -> Self {
        let mut image = self.without_crop();
        image.settings.recipe.rotation = Default::default();
        image.settings.parameters.output_size = None;
        image
    }
    /// Expand crop editing to the complete rotated photograph.
    pub fn without_crop(&self) -> Self {
        let mut image = self.clone();
        image.settings.recipe.crop = Default::default();
        image
    }
    pub fn source_metadata(&self) -> &Metadata {
        &self.metadata
    }
    pub fn settings(&self) -> &RenderRequest {
        &self.settings
    }

    pub(crate) fn params(&self) -> EncodeParams {
        let view = self.view();
        let transfer = match self.description.space {
            Space::LinearRgb(space) | Space::ToneMappedRgb(space) => space as u32,
            Space::EncodedRgb16(space) => space as u32,
            Space::CorrectedSensorRgb
            | Space::CorrectedSensorBlue
            | Space::SensorRgb
            | Space::SensorBlue
            | Space::SensorLayers
            | Space::NormalizedCodeRgb
            | Space::LinearCodeRgb
            | Space::SignedCodeRgb
            | Space::UnsignedCodeRgb
            | Space::CalibratedLayers
            | Space::ScalarField
            | Space::SensorMask
            | Space::Monochrome
            | Space::LuminanceRatio
            | Space::SignedDetail => 0,
        };
        EncodeParams {
            mapping: self.affine_mapping().unwrap_or_default(),
            source: [
                self.description.extent[0],
                self.description.extent[1],
                view.rotation,
                u32::from(self.description.layout == Layout::Scalar32Float),
            ],
            crop: view.crop,
            output: [view.extent[0], view.extent[1], transfer, 0],
        }
    }
}

/// Keep this preview in the working color space so display conversion happens
/// in the presentation shader, not in the stored photo.
pub struct ImageTexture {
    pub(crate) texture: crate::gpu::DisplayTexture,
    pub(crate) description: Description,
}

impl ImageTexture {
    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture.texture
    }
    pub fn description(&self) -> Description {
        self.description
    }
}

#[cfg(test)]
mod composition_tests {
    use super::*;
    #[test]
    #[ignore = "gpu"]
    fn composition_shares_samples_and_rejects_regional_or_resized_results() {
        let engine = crate::render::Engine::test_executor();
        let mut image = RenderedImage {
            buffer: engine
                .test_gpu()
                .upload("Composition samples", &[0_f32; 12])
                .unwrap(),
            description: Description::new([2, 2], Space::ToneMappedRgb(ColorSpace::Srgb)),
            view: View {
                sampling: None,
                crop: [0, 0, 2, 2],
                rotation: 0,
                extent: [2, 2],
            },
            metadata: Arc::new(Metadata::synthetic(
                crate::source::ProcessingFamily::Merrill,
                [2, 2],
                Default::default(),
            )),
            settings: RenderRequest::new("Sunlight", "Standard"),
            owner: Arc::new(()),
            regional: None,
            dehaze_basis: None,
        };
        let before = engine.gpu_activity();
        let crop = crate::crop::Crop {
            bounds: [0.1, 0.1, 0.9, 0.9],
            ..Default::default()
        };
        let rotated = image
            .with_composition(
                crop,
                crate::rotation::Rotation {
                    turns: 1,
                    degrees: 5.,
                },
            )
            .unwrap();
        assert!(image.buffer.shares_storage(&rotated.buffer));
        assert_eq!(image.description, rotated.description);
        assert_eq!(image.settings.recipe.crop, crate::crop::Crop::default());
        let activity = engine.gpu_activity().since(before);
        assert_eq!(activity.dispatches, 0);
        assert_eq!(activity.allocations, 0);
        image.settings.parameters.output_size = Some([1, 1]);
        assert!(image.with_composition(crop, Default::default()).is_err());
        image.settings.parameters.output_size = None;
        image.settings.parameters.preview_region = Some([0, 0, 1, 1]);
        assert!(image.with_composition(crop, Default::default()).is_err());
    }
}
