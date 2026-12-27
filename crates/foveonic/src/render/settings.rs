//! Defines the authored recipe and the parameters of one render.

pub use super::recipes::merrill::repair::Threshold as RepairThreshold;
use super::{MerrillBandingControls, Scale};
pub use crate::color_space::TiffColorSpace;
pub use crate::nodes::finish::color_editor::Controls as ColorEditorControls;
pub use crate::nodes::finish::dehaze::Controls as DehazeControls;
pub use crate::nodes::finish::perceptual_grade::Controls as PerceptualControls;
pub use crate::nodes::finish::photographic::{
    Controls as PhotographicControls, Method as PhotographicMethod,
    Sharpening as UniversalSharpening,
};
pub use crate::nodes::finish::tone::Controls as ToneControls;
pub use crate::nodes::finish::tone_equalizer::Controls as TonalRanges;
pub use crate::nodes::finish::white_balance::Controls as WhiteBalanceBias;
pub use crate::nodes::monochrome::Controls as MonochromeControls;
pub use crate::nodes::sensor::color_field::{
    Approach as ColorFieldApproach, Controls as ColorFieldControls, HighlightMode,
};
pub use crate::source::AutoExposureCompensation;
use crate::source::Result;

/// The camera-choice option that follows the photograph. Only render resolves it,
/// so the rest of the application never needs the preset it stands for.
pub const AS_SHOT: &str = "";

#[cfg(test)]
#[path = "settings_test.rs"]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rendering {
    #[default]
    Color,
    Monochrome,
}

/// Merrill color noise cleanup and shield correction strategy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MerrillNoiseMethod {
    #[default]
    Reference,
    MultiscaleRows,
    MultiscaleRowsAndColumns,
}

/// Frozen output switches. These preferences do not become per-image edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ProcessingSections {
    pub tone: bool,
    pub saturation: bool,
    pub color_editor: bool,
    pub noise: bool,
    pub detail: bool,
    pub sharpening: bool,
    pub corrections: bool,
}
impl Default for ProcessingSections {
    fn default() -> Self {
        Self {
            tone: true,
            saturation: true,
            color_editor: true,
            noise: true,
            detail: true,
            sharpening: true,
            corrections: true,
        }
    }
}

/// The photographic choices that travel with a photo.
#[derive(
    Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, foveonic_derive::ControlInputs,
)]
#[serde(default)]
pub struct Recipe {
    pub crop: crate::crop::Crop,
    pub rotation: crate::rotation::Rotation,
    pub dehaze: DehazeControls,
    pub rendering: Rendering,
    pub monochrome: MonochromeControls,
    /// Monochrome Smooth/Crisp selection. None follows the file or recipe default.
    #[serde(rename = "monochrome_smoothness")]
    pub monochrome_smooth_crisp: Option<f32>,
    /// A white-balance option from the camera's `Family`, or [`AS_SHOT`].
    pub white_balance: String,
    pub white_balance_bias: WhiteBalanceBias,
    /// A color-mode option from the camera's `Family`, or [`AS_SHOT`].
    pub color_mode: String,
    /// Stops applied to linear RGB before the selected rendering mode's tone curve.
    pub exposure: f32,
    /// Resolve inverse capture compensation per source instead of using the manual value.
    pub exposure_auto: bool,
    /// Selected capture components, retained when automatic exposure is off.
    pub exposure_auto_compensation: AutoExposureCompensation,
    /// Bypass tone edits without changing their saved values or camera look.
    pub tone_enabled: bool,
    /// Bypass saturation independently of tone and subject-color adjustments.
    pub saturation_enabled: bool,
    /// Bypass optional Corrections while retaining their authored values.
    pub corrections_enabled: bool,
    /// Shared gamut protection for Reference, Universal and Color Range saturation.
    pub prevent_color_clipping: bool,
    /// Bypass Color Editor without changing its saved range adjustments.
    pub color_editor_enabled: bool,
    /// Bypass final sharpening while retaining its amount and Auto choice.
    #[control]
    pub sharpening_enabled: bool,
    pub tone: ToneControls,
    /// Spatial photographic HDR ranges, applied before camera tone and baked into DNG.
    pub tonal_ranges: TonalRanges,
    /// Reference camera saturation. Zero is grayscale and one leaves it unchanged.
    pub saturation: f32,
    pub photographic: PhotographicControls,
    /// ColorDQ gain after camera color conversion. Zero skips this correction.
    /// None chooses the camera's automatic gain when noise cleanup is on.
    /// Some keeps an explicit override, including zero for Off.
    pub color_dq_gain: Option<f32>,
    /// Ordered camera-record repair, using the current cutoff or an explicit minimum badness.
    pub repair: Option<RepairThreshold>,
    /// Detect and correct remaining channel extrema with reference-style despeckling.
    pub despeckle: bool,
    pub merrill_speckles: super::MerrillSpeckleControls,
    pub neutralize_shadows: crate::nodes::finish::shadow_neutralize::Controls,
    /// Restore clipped-layer color from original camera saturation maps, independently of tone highlights.
    pub highlight_restoration: bool,
    /// Normalized bright-color correction amount. None follows the file or recipe default.
    pub highlight_amount: Option<f32>,
    /// Camera threshold offset in stops. None selects Auto. Positive values delay neutralization.
    pub highlight_threshold_ev: Option<f32>,
    pub highlight_mode: HighlightMode,
    pub color_field: ColorFieldControls,
    /// Estimate and subtract native additive per-row layer bias before reconstruction.
    pub row_correction: bool,
    /// Merrill color noise method, retained while Noise is disabled.
    pub merrill_noise_method: MerrillNoiseMethod,
    /// Optional directional cleanup, retaining settings while inactive.
    pub merrill_banding: MerrillBandingControls,
    /// Optional color noise and detail settings. None means off for Classic,
    /// the camera default for Merrill (legacy recipes) and the recorded controls for Quattro.
    /// Mandatory sensor reconstruction still runs when these adjustments are off.
    pub reconstruction: Option<crate::noise::Controls>,
    /// None selects the recipe base. Some is a manual amount. Zero skips final
    /// sharpening in Classic/Merrill and retains baseline proportional detail in Quattro.
    #[control]
    pub sharpen_amount: Option<f32>,
}

/// How one render is done, chosen by its caller: the viewport, an export or
/// a Finder preview. It is not part of what the photographer authored, so a
/// saved recipe never holds it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RenderParameters {
    /// Sensor sampling for this render.
    pub working_scale: Scale,
    /// Processing policy, independent of image resolution and authored edits.
    #[serde(default)]
    pub processing_quality: super::ProcessingQuality,
    /// Oriented native-pixel rectangle for regional preview processing.
    pub preview_region: Option<[u32; 4]>,
    /// The rectangle a patch's own storage covers, on the image the family
    /// cuts patches from: the Merrill image frame, or the Quattro image
    /// already cropped and turned to the camera's orientation. The recipe
    /// plans it from the patch graph's support rules; None plans it.
    /// Every branch of one patch shares it, so their images align.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch_storage: Option<[u32; 4]>,
    /// Selected-range color preview.
    pub color_range_preview: Option<usize>,
    /// Shared estimator tuning from the application's settings.
    pub adaptive_tone_tuning: super::AdaptiveToneTuning,
    /// Also return the automatic shadow tone as control metadata, even at zero Amount.
    pub dehaze_estimate: bool,
    /// Batch-only section choices.
    pub processing_sections: ProcessingSections,
    /// Final dimensions after orientation. None keeps the active crop's native size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_size: Option<[u32; 2]>,
    /// TIFF-only destination. None preserves the camera's working space.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tiff_color_space: Option<TiffColorSpace>,
}
impl RenderParameters {
    /// The whole photograph at native size and Quality, with nothing that
    /// only a preview asks for. Output size, destination color space, tone
    /// tuning and batch section choices are the export's own and stay.
    pub fn for_export(&self) -> Self {
        Self {
            working_scale: Scale::NATIVE,
            processing_quality: super::ProcessingQuality::Quality,
            preview_region: None,
            patch_storage: None,
            color_range_preview: None,
            dehaze_estimate: false,
            ..self.clone()
        }
    }
}

impl Default for Recipe {
    fn default() -> Self {
        Self {
            dehaze: DehazeControls::default(),
            rendering: Rendering::Color,
            monochrome: MonochromeControls::default(),
            monochrome_smooth_crisp: None,
            // Camera choices are resolved from the selected X3F, not a global preset.
            white_balance: String::new(),
            white_balance_bias: Default::default(),
            color_mode: String::new(),
            exposure: 0.,
            exposure_auto: false,
            exposure_auto_compensation: Default::default(),
            tone_enabled: true,
            saturation_enabled: true,
            corrections_enabled: true,
            prevent_color_clipping: true,
            color_editor_enabled: true,
            sharpening_enabled: true,
            tone: ToneControls::default(),
            tonal_ranges: TonalRanges::default(),
            saturation: 1.,
            photographic: PhotographicControls::default(),
            color_dq_gain: None,
            repair: Some(RepairThreshold::Camera),
            despeckle: true,
            merrill_speckles: Default::default(),
            neutralize_shadows: Default::default(),
            highlight_restoration: true,
            highlight_amount: None,
            highlight_threshold_ev: None,
            highlight_mode: HighlightMode::Classic,
            color_field: ColorFieldControls::default(),
            row_correction: true,
            merrill_noise_method: MerrillNoiseMethod::Reference,
            merrill_banding: MerrillBandingControls::default(),
            reconstruction: None,
            sharpen_amount: None,
            crop: Default::default(),
            rotation: Default::default(),
        }
    }
}

impl Recipe {
    pub fn dehaze_auto(&self) -> bool {
        self.corrections_enabled && self.dehaze.shadow.is_none()
    }
    /// A whole-photo estimate survives viewport motion, the amount it drives
    /// and non-photographic range names. Either preview quality can supply it.
    pub fn same_shadow_inputs(&self, other: &Self) -> bool {
        fn basis(settings: &Recipe) -> Recipe {
            let mut basis = settings.clone();
            basis.dehaze = Default::default();
            basis.photographic.color_editor.advanced.clear_names();
            basis
        }
        basis(self) == basis(other)
    }

    /// Start a native render with the caller free to choose preview or export parameters.
    pub fn into_request(self) -> RenderRequest {
        RenderRequest {
            recipe: self,
            parameters: RenderParameters::default(),
        }
    }

    /// Validate the authored recipe using only this camera's active controls.
    /// As Shot white balance is valid when the photograph recorded a usable
    /// one, and a named choice when the camera offers it.
    pub fn validate_for_camera(&self, metadata: &crate::source::Metadata) -> Result<()> {
        let family = super::family_of(metadata)?;
        self.validate_values()?;
        let record = &metadata.record;
        if let Some((label, option)) = super::family::unoffered_choice(record, self) {
            let camera = record
                .capture
                .model
                .as_ref()
                .map_or_else(|| "this camera".into(), |model| format!("the {model}"));
            return Err(format!("{label} {option} is not available on {camera}").into());
        }
        let unavailable = |error| format!("As Shot is unavailable: {error}. Choose a preset.");
        if family.white_balance_active(self) && self.white_balance == AS_SHOT {
            family
                .default_white_balance(metadata)
                .map_err(unavailable)?;
        }

        super::controls::validate(self, record)
    }

    pub fn adaptive_tone_selected(&self) -> bool {
        self.tone_enabled
            && self.photographic.tone_method == PhotographicMethod::Universal
            && self.photographic.base_response.is_adaptive()
    }

    fn merrill_noise_enabled(&self) -> bool {
        self.is_monochrome()
            || self
                .reconstruction
                .is_some_and(|c| c.merrill_effects().noise)
    }

    fn directional_banding_enabled(&self) -> bool {
        self.merrill_banding.enabled
            && self.merrill_banding.method == super::MerrillBandingMethod::Directional
            && self.merrill_noise_enabled()
    }

    /// The automatic slider mark exists only when the capture recorded compensation.
    pub fn recommended_exposure(&self, record: &crate::source::MetadataSummary) -> Option<f32> {
        self.exposure_auto_compensation
            .inverse(record.choices.exposure_compensation)
    }

    /// Exposure for this capture, including the neutral fallback for absent compensation.
    pub fn effective_exposure(&self, record: &crate::source::MetadataSummary) -> f32 {
        if self.exposure_auto {
            self.exposure_auto_compensation
                .exposure_ev(record.choices.exposure_compensation)
        } else {
            self.exposure
        }
    }

    pub fn new(white_balance: impl Into<String>, color_mode: impl Into<String>) -> Self {
        Self {
            white_balance: white_balance.into(),
            color_mode: color_mode.into(),
            ..Self::default()
        }
    }

    pub fn is_monochrome(&self) -> bool {
        self.rendering == Rendering::Monochrome
    }

    pub(crate) fn sensor_noise_controls(&self) -> crate::noise::Controls {
        if self.is_monochrome() {
            crate::noise::Controls {
                chroma: self.monochrome.noise,
                banding: if self.directional_banding_enabled() {
                    crate::noise::Controls::default().banding
                } else {
                    self.monochrome.banding
                },
                ..Default::default()
            }
        } else {
            let mut controls = self.reconstruction.unwrap_or_default().base_controls();
            if self.directional_banding_enabled() {
                controls.banding = crate::noise::Controls::default().banding;
            }
            controls
        }
    }

    pub(super) fn native_sharpening_enabled(&self) -> bool {
        self.sharpening_enabled
            && self.photographic.sharpening.method != PhotographicMethod::Universal
    }

    pub fn sharpen_selected(&self) -> bool {
        self.processing_sharpen_amount()
            .is_none_or(|amount| amount > 0.)
    }

    /// Resolve Auto to the authored recipe's sharpening default. Output size
    /// and texture amounts do not change it, including when reconstruction is off.
    pub fn effective_sharpen_amount(&self, metadata: &crate::source::Metadata) -> Result<f32> {
        match self.processing_sharpen_amount() {
            Some(amount) => Ok(amount),
            None => {
                super::recipes::family_recipe_of(metadata)?.default_sharpen_amount(self, metadata)
            }
        }
    }

    /// Resolve the camera's automatic ColorDQ gain for the current sensor-noise controls.
    pub fn effective_color_dq_gain(&self, metadata: &crate::source::Metadata) -> Result<f32> {
        if let Some(gain) = self.color_dq_gain {
            return Ok(gain);
        }
        Ok(crate::noise::processing_gain(metadata)?
            .1
            .min(self.noise_couplings(metadata)?.color_dq_limit))
    }

    /// The camera's noise couplings for the white balance As Shot or the choice names.
    pub(crate) fn noise_couplings(
        &self,
        metadata: &crate::source::Metadata,
    ) -> Result<crate::noise::Couplings> {
        crate::noise::couplings(
            metadata,
            &self.with_camera_choices(metadata).white_balance,
            self.sensor_noise_controls(),
        )
    }
    fn processing_sharpen_amount(&self) -> Option<f32> {
        if self.native_sharpening_enabled() {
            self.sharpen_amount
        } else {
            Some(0.)
        }
    }

    pub(crate) fn white_balance_bias_active(&self) -> bool {
        !self.is_monochrome() && !self.white_balance_bias.is_neutral()
    }

    /// Effective Color Editor state, after output-section policy is resolved.
    pub(crate) fn color_editor_active(&self) -> bool {
        self.color_editor_enabled
            && self
                .photographic
                .color_editor
                .is_active(self.is_monochrome())
    }

    pub(crate) fn color_editor_chromatic_active(&self) -> bool {
        self.color_editor_enabled
            && !self.is_monochrome()
            && self.photographic.color_editor.chromatic_active()
    }

    pub(crate) fn reference_saturation(&self) -> f32 {
        if self.saturation_enabled
            && !self.is_monochrome()
            && self.photographic.saturation_method == PhotographicMethod::Reference
        {
            self.saturation
        } else {
            1.
        }
    }
    pub fn universal_saturation(&self) -> bool {
        self.saturation_enabled
            && self.photographic.saturation_method == PhotographicMethod::Universal
    }
    pub(crate) fn universal_saturation_active(&self) -> bool {
        self.universal_saturation() && self.photographic.perceptual.is_active(self.is_monochrome())
    }
    pub fn color_dq_selected(&self) -> bool {
        !self.is_monochrome()
            && self.color_dq_gain.map_or(
                self.reconstruction
                    .is_some_and(|c| c.merrill_effects().noise),
                |v| v > 0.,
            )
    }

    /// Merrill's optional tile processing, retaining inactive controls in the recipe.
    pub fn merrill_reconstruction(&self) -> Option<crate::noise::Controls> {
        self.reconstruction
            .filter(|c| c.merrill_effects().needs_tiles())
    }
    /// Name the presets As Shot stands for in this photograph. A white balance the file did
    /// not record stays As Shot, so outputs that do not use it still render;
    /// `validate_for_camera` reports it when the rendering uses it.
    pub(crate) fn with_camera_choices(
        &self,
        metadata: &crate::source::Metadata,
    ) -> std::borrow::Cow<'_, Self> {
        if self.white_balance != AS_SHOT && self.color_mode != AS_SHOT {
            return std::borrow::Cow::Borrowed(self);
        }
        let Ok(family) = super::family_of(metadata) else {
            return std::borrow::Cow::Borrowed(self);
        };
        let mut resolved = self.clone();
        if resolved.white_balance == AS_SHOT {
            if let Ok(name) = family.default_white_balance(metadata) {
                resolved.white_balance = name;
            }
        }
        if resolved.color_mode == AS_SHOT {
            resolved.color_mode = family.default_color_mode(metadata);
        }
        std::borrow::Cow::Owned(resolved)
    }

    pub(super) fn validate_exposure(ev: f32) -> Result<()> {
        let gain = ev.exp2();
        if !gain.is_finite() || gain <= 0. {
            return Err("invalid exposure".into());
        }
        Ok(())
    }

    /// Inspection can show sensor data before WB or mode is known. Check numbers
    /// here and let stages that use those camera choices resolve them later.
    pub fn validate_values(&self) -> Result<()> {
        self.dehaze.validate()?;
        self.merrill_speckles.validate()?;
        self.neutralize_shadows.validate()?;
        self.merrill_banding.validate()?;
        self.white_balance_bias.validate()?;
        if self
            .monochrome_smooth_crisp
            .is_some_and(|v| !v.is_finite() || !(0. ..=1.).contains(&v))
        {
            return Err("monochrome Smooth/Crisp must be between zero and one".into());
        }
        self.tonal_ranges.validate()?;
        self.photographic.validate()?;
        self.monochrome.validate()?;
        self.color_field.validate()?;
        Self::validate_exposure(self.exposure)?;
        if [self.tone.contrast, self.tone.shadows, self.tone.highlights]
            .iter()
            .any(|v| !(-2. ..=2.).contains(v))
        {
            return Err("contrast, shadows, and highlights must be in -2..2".into());
        }
        if !self.saturation.is_finite()
            || self.saturation < 0.
            || self.sharpen_amount.is_some_and(|v| !v.is_finite())
        {
            return Err("saturation must be nonnegative and sharpening must be finite".into());
        }
        if self
            .highlight_amount
            .is_some_and(|v| !(0. ..=1.).contains(&v))
        {
            return Err("highlight correction amount must be in 0..1".into());
        }
        if self.color_dq_gain.is_some_and(|v| !v.is_finite() || v < 0.) {
            return Err("ColorDQ gain must be finite and nonnegative".into());
        }
        crate::nodes::sensor::highlight::validate_threshold(self.highlight_threshold_ev)?;
        if let Some(threshold) = self.repair {
            threshold.validate()?;
        }
        if let Some(controls) = self.reconstruction {
            controls.validate()?;
        }
        self.crop.validate()?;
        self.rotation.validate()?;
        Ok(())
    }
}

/// All inputs chosen by the caller for a single render.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenderRequest {
    pub recipe: Recipe,
    pub parameters: RenderParameters,
}

impl RenderRequest {
    pub fn new(white_balance: impl Into<String>, color_mode: impl Into<String>) -> Self {
        Recipe::new(white_balance, color_mode).into_request()
    }

    /// Accounts heap storage only. All remaining controls use inline storage,
    /// including the bounded color range names and adjustment tables.
    pub(crate) fn account(&self, retained: &mut crate::recipe::RetainedBytes) {
        retained.add_bytes(self.recipe.white_balance.capacity());
        retained.add_bytes(self.recipe.color_mode.capacity());
    }

    /// Effective requests use manual EV so nested DNG/reference recipes cannot resolve Auto twice.
    pub(crate) fn resolved_exposure(
        &self,
        metadata: &crate::source::Metadata,
    ) -> std::borrow::Cow<'_, Self> {
        if !self.recipe.exposure_auto {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut effective = self.clone();
        effective.recipe.exposure = self.recipe.effective_exposure(&metadata.record);
        effective.recipe.exposure_auto = false;
        std::borrow::Cow::Owned(effective)
    }
    /// Supported camera recipes can process native visible detail with neighboring context.
    pub fn regional_preview_available(&self, metadata: &crate::source::Metadata) -> bool {
        self.parameters.output_size.is_none()
            && super::recipes::family_recipe_of(metadata)
                .is_ok_and(|recipe| recipe.regional_available(metadata))
    }

    pub fn adaptive_tone_active(&self) -> bool {
        self.parameters.processing_sections.tone && self.recipe.adaptive_tone_selected()
    }

    pub fn dehaze_auto(&self) -> bool {
        self.parameters.processing_sections.corrections && self.recipe.dehaze_auto()
    }

    pub fn dehaze_active(&self) -> bool {
        self.recipe.corrections_enabled
            && self.parameters.processing_sections.corrections
            && self.recipe.dehaze.amount != 0.
    }

    /// Ask the graph for feedback alongside the photograph, even at zero Amount.
    pub fn request_editing_feedback(&mut self) {
        self.parameters.dehaze_estimate = self.dehaze_auto();
    }

    pub(crate) fn advanced_color_active(&self) -> bool {
        self.recipe.color_editor_enabled
            && (self
                .recipe
                .photographic
                .color_editor
                .advanced
                .is_active(self.recipe.is_monochrome())
                || self.parameters.color_range_preview.is_some())
    }

    pub(crate) fn linear_chromatic_active(&self) -> bool {
        (self.dehaze_active() && !self.recipe.is_monochrome())
            || self.recipe.color_editor_chromatic_active()
            || (self.recipe.universal_saturation()
                && !self.recipe.is_monochrome()
                && self.recipe.photographic.perceptual.chromatic_active())
    }

    fn merrill_noise_active(&self) -> bool {
        self.parameters.processing_sections.noise && self.recipe.merrill_noise_enabled()
    }

    /// Native layer filtering follows the selected recipe's Noise bypass.
    pub(crate) fn multiscale_noise_selected(&self) -> bool {
        self.recipe.merrill_noise_method != MerrillNoiseMethod::Reference
            && self.merrill_noise_active()
    }

    /// Directional cleanup is independent of the selected native denoiser.
    pub(crate) fn directional_banding_selected(&self) -> bool {
        self.parameters.processing_sections.noise && self.recipe.directional_banding_enabled()
    }

    pub(crate) fn reference_banding_selected(&self) -> bool {
        self.recipe.merrill_banding.enabled
            && self.recipe.merrill_banding.method == super::MerrillBandingMethod::Reference
            && self.merrill_noise_active()
    }

    pub(crate) fn reference_rows_selected(&self) -> bool {
        self.recipe.row_correction && self.reference_banding_selected()
    }

    /// Resolve section bypasses at the recipe boundary. Artifacts and sidecars
    /// keep the requested values, including inactive edits.
    pub(crate) fn processing_settings(
        &self,
        family: crate::source::ProcessingFamily,
    ) -> std::borrow::Cow<'_, Self> {
        let noise_holds_speckles = super::family(family).noise_holds_speckles();
        let speckles_enabled = if noise_holds_speckles {
            self.parameters.processing_sections.noise
                && (self.recipe.is_monochrome()
                    || self.recipe.reconstruction.is_none_or(|c| c.noise_enabled))
        } else {
            self.recipe.corrections_enabled && self.parameters.processing_sections.corrections
        };
        if self.recipe.tone_enabled
            && self.recipe.corrections_enabled
            && self.recipe.saturation_enabled
            && self.recipe.sharpening_enabled
            && self.parameters.processing_sections == ProcessingSections::default()
            && (speckles_enabled
                || (!self.recipe.despeckle && self.recipe.neutralize_shadows.is_neutral()))
        {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut effective = self.clone();
        let mut sections = self.parameters.processing_sections;
        sections.corrections &= self.recipe.corrections_enabled;
        effective.parameters.processing_sections = sections;
        effective.recipe.despeckle &= speckles_enabled;
        if noise_holds_speckles && !speckles_enabled {
            effective.recipe.neutralize_shadows.strength = 0.;
        }
        effective.recipe.tone_enabled &= sections.tone;
        effective.recipe.saturation_enabled &= sections.saturation;
        effective.recipe.color_editor_enabled &= sections.color_editor;
        effective.recipe.sharpening_enabled &= sections.sharpening;
        if let Some(noise) = &mut effective.recipe.reconstruction {
            noise.noise_enabled &= sections.noise;
            noise.detail_enabled &= sections.detail;
        }
        effective.recipe.monochrome.detail_enabled &= sections.detail;
        if !sections.noise && effective.recipe.color_dq_gain.is_some() {
            effective.recipe.color_dq_gain = Some(0.);
        }
        if !sections.corrections {
            effective.recipe.dehaze.amount = 0.;
            effective.recipe.repair = None;
            effective.recipe.highlight_restoration = false;
        }
        if !effective.recipe.tone_enabled {
            effective.recipe.exposure = 0.;
            effective.recipe.exposure_auto = false;
            effective.recipe.tone = Default::default();
            effective.recipe.tonal_ranges = TonalRanges::default();
            effective.recipe.photographic.local_contrast = 0.;
            effective.recipe.photographic.brightness = 0.;
            effective.recipe.photographic.base_response = Default::default();
        }
        if !effective.recipe.saturation_enabled {
            effective.recipe.saturation = 1.;
            effective.recipe.photographic.perceptual = Default::default();
        }
        effective.recipe.sharpen_amount = effective.recipe.processing_sharpen_amount();
        if !effective.recipe.sharpening_enabled {
            effective.recipe.photographic.sharpening.amount = 0.;
        }
        std::borrow::Cow::Owned(effective)
    }

    /// Each method selects a complete set of tone controls. Resolve the active
    /// values without overwriting the recipe kept in sidecars or the clipboard.
    pub(crate) fn active_tone_settings(&self) -> std::borrow::Cow<'_, RenderRequest> {
        let settings = self;
        let mut effective = std::borrow::Cow::Borrowed(settings);
        match settings.recipe.photographic.tone_method {
            PhotographicMethod::Reference
                if !settings.recipe.tonal_ranges.is_neutral()
                    || settings.recipe.photographic.local_contrast != 0.
                    || settings.recipe.photographic.brightness != 0.
                    || settings.recipe.photographic.base_response.is_adaptive() =>
            {
                let active = effective.to_mut();
                active.recipe.tonal_ranges = Default::default();
                active.recipe.photographic.local_contrast = 0.;
                active.recipe.photographic.brightness = 0.;
                active.recipe.photographic.base_response = Default::default();
            }
            PhotographicMethod::Universal
                if settings.recipe.tone.shadows != 0. || settings.recipe.tone.highlights != 0. =>
            {
                let active = effective.to_mut();
                active.recipe.tone.shadows = 0.;
                active.recipe.tone.highlights = 0.;
            }
            _ => {}
        }
        effective
    }

    pub fn validate_for_camera(&self, metadata: &crate::source::Metadata) -> Result<()> {
        self.parameters.validate()?;
        self.recipe.validate_for_camera(metadata)?;
        super::family::validate_shared(self)
    }

    /// Source exports choose Quality independently of any preview request.
    pub fn for_export(&self) -> Self {
        Self {
            parameters: self.parameters.for_export(),
            ..self.clone()
        }
    }

    /// Select native technical DNG processing. Shared linear edits are baked separately.
    pub(crate) fn dng_settings(&self) -> Self {
        // Resolve the selected method before removing shared photographic controls,
        // so inactive Reference Shadows/Highlights cannot reappear in DNG metadata.
        let mut settings = self.active_tone_settings().into_owned();
        settings.parameters.working_scale = Scale::NATIVE;
        settings.parameters.processing_quality = super::ProcessingQuality::Quality;
        settings.parameters.preview_region = None;
        settings.parameters.color_range_preview = None;
        settings.parameters.output_size = None;
        settings.recipe.dehaze = Default::default();
        settings.parameters.dehaze_estimate = false;
        // Resetting the method below would make the saved Reference amount
        // active. Under Universal saturation it is not, and the Universal
        // result is baked into the base, so the profile keeps none of it.
        settings.recipe.saturation = self.recipe.reference_saturation();
        settings.recipe.photographic = PhotographicControls {
            // The selection is retained for appearance range policy. Its spatial
            // gain is baked through the shared linear edit reference.
            base_response: settings.recipe.photographic.base_response,
            sharpening: crate::nodes::finish::photographic::Sharpening {
                method: self.recipe.photographic.sharpening.method,
                ..Default::default()
            },
            ..Default::default()
        };
        settings
    }

    pub fn validate_values(&self) -> Result<()> {
        self.recipe.validate_values()?;
        self.parameters.validate()
    }
}

impl RenderParameters {
    fn validate(&self) -> Result<()> {
        self.adaptive_tone_tuning.validate()?;
        if self.output_size.is_some_and(|size| size.contains(&0)) {
            return Err("output dimensions must be nonzero".into());
        }
        Ok(())
    }
}
