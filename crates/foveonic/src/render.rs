//! Shares GPU engine entry points for photographic rendering, inspection, display, and export.

#[cfg(feature = "test-support")]
pub use crate::gpu::live_devices;
use crate::gpu::Gpu;
#[cfg(test)]
use crate::graph::Operation;
use crate::graph::{contract::ReadBinding, Graph};
use crate::image::{Description, ImageTexture, Layout, RenderedImage, Shown, Space};
use crate::inspection::Artifact;
pub use crate::interactive::NativePhoto;
use crate::interactive::{Execution, Superseded};
use crate::profile::Profile;
use crate::source::{Metadata, Result, Source};
use std::path::Path;
use std::sync::Arc;
use web_time::Instant;

pub(crate) mod allocation;
mod artifacts;
mod banding_controls;
pub mod controls;
#[path = "dng/gpu.rs"]
mod dng_gpu;
mod driver;
pub use driver::{RenderExecution, RenderExecutionStart, Tick};
mod edits;
pub(crate) mod execute;
mod family;
mod image_cache;
mod memory;
mod preparation;
pub(crate) use preparation::{Keep, Preparation};
mod quality;
mod queue;
mod recipes;
#[cfg(test)]
pub(crate) use recipes::merrill::{
    layer_color::{gains as merrill_gains, test_color_field},
    repair::prepare as prepare_merrill_repair,
};

pub(crate) use recipes::quattro::mark_monochrome_capture as mark_quattro_monochrome_capture;
mod adjustments;
mod reduced;
mod scale;
mod scheduler;
pub use adjustments::{Detail, MonochromeControls, Noise, Restoration, Sharpening};
mod settings;
mod source_preparation;
mod working_set;
pub use image_cache::{CachedImage, ImageCache};
pub use memory::{
    MemoryReservation, MemoryResources, MemoryTarget, MemoryTrim, Side, SideBytes,
    DEFAULT_COMBINED_TARGET_BYTES, DEFAULT_CPU_TARGET_BYTES,
};
pub use quality::ProcessingQuality;
pub use reduced::{
    NeedsOriginal, ParameterResources, PhotoResources, ReducedPhoto, ReducedPreparation,
};
pub use scale::Scale;
pub(crate) use scale::WorkingGrid;
pub use scheduler::{Host, Interruption, Job, Outcome, Outputs, Render, Scheduler, Start};
pub use working_set::{PhotoInUse, PhotoKey, Purpose, Resolution, WorkingSet};

/// Finished photograph samples on the CPU, ready for an encoder or a display.
pub struct EncodedImage {
    /// Little-endian RGB16 with one padding component per pixel, rows top to bottom.
    pub samples: Vec<u8>,
    pub color_space: TiffColorSpace,
    /// Width and height in pixels.
    pub extent: [u32; 2],
}
impl EncodedImage {
    pub const BYTES_PER_PIXEL: usize = 8;

    /// Pack linear-light pixels on the CPU, as for embedded camera previews.
    pub fn from_linear(image: &image::Rgb32FImage, color_space: TiffColorSpace) -> Self {
        let samples: Vec<u8> = image
            .pixels()
            .flat_map(|pixel| {
                let [r, g, b] = pixel
                    .0
                    .map(|v| crate::preview::encode_sample(color_space, v));
                [r, g, b, 0]
            })
            .flat_map(u16::to_le_bytes)
            .collect();
        debug_assert_eq!(
            samples.len(),
            image.width() as usize * image.height() as usize * Self::BYTES_PER_PIXEL
        );
        Self {
            samples,
            color_space,
            extent: [image.width(), image.height()],
        }
    }
}

/// A camera family's part of a photograph's record.
pub(crate) fn describe(
    family: crate::source::ProcessingFamily,
    properties: &std::collections::BTreeMap<String, String>,
    calibration: &crate::source::Calibration,
    stored: [u32; 2],
) -> crate::source::FamilyRecord {
    recipes::family_recipe(family).describe(properties, calibration, stored)
}

/// Read a photograph's summary without loading its sensor samples, so capture
/// details appear while those are still loading.
pub fn read_summary(
    path: impl AsRef<std::path::Path>,
) -> crate::source::Result<crate::source::MetadataSummary> {
    read_metadata(path).map(|metadata| metadata.record)
}

/// Read a photograph's metadata, calibration included, without loading its
/// sensor samples. A full decode checks their format and geometry.
pub fn read_metadata(
    path: impl AsRef<std::path::Path>,
) -> crate::source::Result<crate::source::Metadata> {
    let path = path.as_ref();
    let _scope = crate::diagnostics::scope_with(
        crate::diagnostics::Category::Io,
        "source.summary",
        |fields| {
            fields.str("source", &path.to_string_lossy());
        },
    );
    crate::input_error::read(path, || {
        let file = crate::platform::files::open(path)?;
        let mut file = crate::diagnostics::io::ObservedReader::new(file, "original-metadata", path);
        let mut metadata = crate::x3f::capture::read_metadata(&mut file)?;
        file.complete();
        crate::source::mark_monochrome_capture(path, &mut metadata);
        Ok(metadata)
    })
}

pub use crate::nodes::finish::base_response::{
    BaseResponse, Limits as AdaptiveToneLimits, Tuning as AdaptiveToneTuning,
};
pub use crate::nodes::finish::shadow_neutralize::Controls as ShadowNeutralizeControls;
mod speckle_controls;
pub use speckle_controls::{MerrillSpeckleControls, MerrillSpeckleMethod};

pub use banding_controls::{
    BandingAxisControls, BandingBand, MerrillBandingControls, MerrillBandingMethod,
};
pub use edits::{
    camera_settings, camera_settings_with, editing_defaults, numeric_settings, RecipeDefaults,
};
pub use family::{family, family_of, option_label, standard_replaces_recorded_color_mode, Family};

pub use crate::nodes::finish::advanced_color::{
    Controls as AdvancedColorControls, Range as AdvancedColorRange,
    MAX_NAME_CHARS as MAX_COLOR_RANGE_NAME_CHARS, MAX_RANGES as MAX_COLOR_RANGES,
};
pub use crate::nodes::finish::color_editor::Sample as ColorRangeSample;
use execute::Input;
pub(crate) use execute::Value;
use recipes::RequestedOutputs;
pub use settings::{
    AutoExposureCompensation, ColorEditorControls, ColorFieldApproach, ColorFieldControls,
    DehazeControls, HighlightMode, MerrillNoiseMethod, PerceptualControls, PhotographicControls,
    PhotographicMethod, ProcessingSections, Recipe, RenderParameters, RenderRequest, Rendering,
    TiffColorSpace, TonalRanges, ToneControls, UniversalSharpening, WhiteBalanceBias, AS_SHOT,
};

/// A completed working-photo render or a request to recover missing reduced-photo inputs.
pub enum PhotoRender {
    Rendered(Vec<Artifact>),
    NeedsOriginal(NeedsOriginal),
    Superseded,
}

/// Completed recipe preparation and execution boundaries for an interactive render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderProgress {
    Prepared,
    Stage { completed: usize, total: usize },
}

/// Small image-derived statistics used while preparing calibration.
#[derive(Clone, Copy, Default)]
pub(crate) struct WhiteBalanceStats {
    pub neutral: Option<[f64; 3]>,
    pub mean: Option<[f64; 3]>,
}

pub struct Engine {
    gpu: Gpu,
    pub(crate) noise_calibration: Option<Arc<crate::noise_calibration::Calibration>>,
    owner: Arc<()>,
    // A bounded lookup shares small records; source-free sessions pin their actual inputs.
    calibration_statistics:
        crate::platform::sync::Mutex<Vec<Arc<source_preparation::CalibrationEstimate>>>,
    preparation: crate::platform::sync::Mutex<preparation::Cache>,
    calibration_resources: Option<Arc<recipes::quattro::resources::ResourceDirectory>>,
}

#[derive(Clone, Copy)]
enum ViewPrecision {
    Full,
    Half,
}

#[cfg(test)]
impl Engine {
    pub(crate) fn test_gpu(&self) -> crate::gpu::Context<'_> {
        self.gpu.test_context()
    }

    // Selected artifact tests share device/kernel resources, with fresh
    // preparation and ownership. Initialization, diagnostics and lifetime tests stay fresh.
    pub(crate) fn test_executor() -> Self {
        static SEED: crate::platform::sync::OnceLock<Engine> =
            crate::platform::sync::OnceLock::new();
        SEED.get_or_init(|| {
            Self::from_gpu(Gpu::test_executor())
                .expect("artifact test engine initialization failed")
        })
        .executor(crate::priority::Priority::Viewport)
    }
}

impl Engine {
    pub fn new() -> Result<Self> {
        Self::from_gpu(Gpu::new()?)
    }

    fn from_gpu(gpu: Gpu) -> Result<Self> {
        Ok(Self {
            gpu,
            noise_calibration: None,
            owner: Arc::new(()),
            calibration_statistics: Default::default(),
            preparation: Default::default(),
            calibration_resources: Some(Arc::new(
                recipes::quattro::resources::ResourceDirectory::configured()?,
            )),
        })
    }

    /// The queue must belong to this device. GUI callers select a surface-compatible adapter
    /// themselves and request limits sufficient for full-sensor Merrill storage bindings
    /// (roughly 184 MiB). Timestamp profiling requires TIMESTAMP_QUERY.
    pub fn from_device(
        device: wgpu::Device,
        queue: wgpu::Queue,
        adapter_name: String,
    ) -> Result<Self> {
        Self::from_device_profiled(
            device,
            queue,
            adapter_name,
            &mut crate::profile::Profile::default(),
        )
    }

    /// Record startup host work without adding GPU synchronization.
    pub fn from_device_profiled(
        device: wgpu::Device,
        queue: wgpu::Queue,
        adapter_name: String,
        profile: &mut crate::profile::Profile,
    ) -> Result<Self> {
        Self::from_device_with_progress(device, queue, adapter_name, profile, |_, _| {})
    }

    /// Report completed compute-pipeline preparation without synchronizing GPU work.
    pub fn from_device_with_progress(
        device: wgpu::Device,
        queue: wgpu::Queue,
        adapter_name: String,
        profile: &mut crate::profile::Profile,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<Self> {
        let began = profile.mode.enabled().then(web_time::Instant::now);
        let gpu = Gpu::from_device_progress(device, queue, adapter_name, profile, &mut progress)?;
        let calibration_resources = profile.measure("calibration maps", || {
            recipes::quattro::resources::ResourceDirectory::configured()
        })?;
        if let Some(began) = began {
            profile.record("engine initialization", began);
        }
        Ok(Self {
            gpu,
            noise_calibration: None,
            owner: Arc::new(()),
            calibration_statistics: Default::default(),
            preparation: Default::default(),
            calibration_resources: Some(Arc::new(calibration_resources)),
        })
    }
    /// Override bundled calibration maps with an immutable snapshot of supplied maps.
    /// Resources are loaded once and never resolved through the process directory.
    pub fn with_calibration_resources(mut self, directory: impl AsRef<Path>) -> Result<Self> {
        self.calibration_resources = Some(Arc::new(
            recipes::quattro::resources::ResourceDirectory::new(directory.as_ref())?,
        ));
        // Stored preparations may have been built from the previous maps.
        self.clear_preparation();
        Ok(self)
    }

    /// Share compiled kernels and the ordered device queue with an independent executor.
    /// Per-photo calibration estimates and retained render histories stay separate.
    /// An executor for work of `tier`.
    pub fn executor(&self, tier: crate::priority::Priority) -> Self {
        Self {
            gpu: self.gpu.executor(tier),
            noise_calibration: self.noise_calibration.clone(),
            owner: Arc::new(()),
            calibration_statistics: Default::default(),
            preparation: Default::default(),
            calibration_resources: self.calibration_resources.clone(),
        }
    }

    /// Select an immutable calibration snapshot before beginning a render job.
    pub fn set_noise_calibration(
        &mut self,
        calibration: Option<Arc<crate::noise_calibration::Calibration>>,
    ) {
        self.noise_calibration = calibration;
    }

    pub fn train_noise_calibration(
        &self,
        captures: &[crate::noise_calibration::Capture],
        progress: impl FnMut(crate::noise_calibration::TrainingProgress),
        cancelled: impl Fn() -> bool,
    ) -> Result<crate::noise_calibration::Calibration> {
        crate::noise_calibration::train(&self.gpu, captures, progress, cancelled)
    }

    pub(crate) fn noise_model(
        &self,
        metadata: &Metadata,
    ) -> Result<&crate::nodes::sensor::noise_model::Model> {
        if let Some(calibration) = &self.noise_calibration {
            let iso = metadata
                .record
                .properties
                .get("ISO")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            if calibration
                .model
                .row_priors
                .iter()
                .any(|prior| prior.iso == iso)
            {
                return Ok(&calibration.model);
            }
        }
        crate::nodes::sensor::noise_model::embedded()
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.gpu.device
    }
    pub fn queue(&self) -> &wgpu::Queue {
        &self.gpu.queue
    }
    /// The priority order this engine's device follows.
    pub fn priority(&self) -> Arc<crate::priority::Gate> {
        self.gpu.priority()
    }
    /// Wait off the UI thread for previously submitted work, allowing other
    /// threads to keep submitting through the shared device.
    pub fn wait_for_submitted_work(&self) -> Result<()> {
        self.gpu.wait_for_submitted_work()
    }
    /// Resident storage the device keeps only to make later work cheaper:
    /// spare buffers and cached read-only uploads, shared by every executor.
    pub fn reuse_storage_bytes(&self) -> u64 {
        self.gpu.kept_for_reuse_bytes()
    }
    /// Free all of that storage. For when no photo is open, so nothing would reuse it.
    pub fn release_reuse_storage(&self) {
        self.gpu
            .trim_kept_for_reuse(0, crate::gpu::SpareRelease::Unused);
    }
    /// Make allocations on the device fail, as a full device would, once
    /// what every executor holds and has in flight would pass `capacity`.
    /// For dependent crates' tests of memory pressure.
    #[cfg(feature = "test-support")]
    pub fn limit_gpu_capacity(&self, capacity: Option<u64>) {
        self.gpu.limit_capacity(capacity);
    }
    /// What every executor of the device holds and has in flight.
    #[cfg(feature = "test-support")]
    pub fn counted_gpu_bytes(&self) -> u64 {
        self.gpu.counted_bytes()
    }
    /// Report the GPU memory the engine holds, by owner, from now until the
    /// window is dropped. It covers every executor on the device.
    pub fn gpu_memory_window(&self) -> crate::gpu_memory::MemoryWindow {
        self.gpu.memory_window()
    }
    /// Cumulative engine-owned submissions/transfers/allocations, excluding other queue users.
    pub fn gpu_activity(&self) -> crate::profile::GpuActivity {
        self.gpu.activity()
    }
    /// Read stored samples for diagnostics, not for CPU photo processing.
    /// This transfer counts as engine activity, so keep it outside render timings.
    pub fn readback_image(&self, image: &(impl Shown + ?Sized)) -> Result<Vec<u8>> {
        let image = crate::image::rendered(image);
        self.check_owner(image)?;
        self.gpu.readback(&image.buffer)
    }

    /// Pick subject-color ranges from a named linear color guide in oriented view coordinates.
    /// Only selection weights and wheel coordinates leave the GPU.
    pub fn pick_color_range(
        &self,
        guide: &(impl Shown + ?Sized),
        uv: [f32; 2],
    ) -> Result<ColorRangeSample> {
        let guide = crate::image::rendered(guide);
        self.check_owner(guide)?;
        if uv.iter().any(|v| !v.is_finite() || !(0. ..=1.).contains(v)) {
            return Err("color pick must be inside the photograph".into());
        }
        let Some((pixels, space)) = ReadBinding::linear_rgb(guide) else {
            return Err("color pick requires a linear color guide".into());
        };
        let view = guide.view();
        let pixel = guide.pixel_at_uv(uv)?;
        let white = guide.description().linear_white as f32;
        crate::nodes::finish::color_editor::pick(
            &self.gpu.context(crate::gpu::Owner::Picks),
            pixels,
            crate::nodes::finish::color_editor::PickParams::new(
                guide.description().extent,
                space,
                white,
                pixel,
                view.pick_bounds(guide.description().extent),
            ),
        )
    }

    /// Pick a neutral patch before shared edits. Only a small XYZ statistic leaves the GPU.
    pub fn pick_white_balance(
        &self,
        image: &(impl Shown + ?Sized),
        uv: [f32; 2],
    ) -> Result<WhiteBalanceBias> {
        let image = crate::image::rendered(image);
        self.check_owner(image)?;
        use crate::nodes::finish::white_balance::{self, PickParams};
        let Some((pixels, space)) = ReadBinding::linear_rgb(image) else {
            return Err("White balance requires a linear color image.".into());
        };
        let view = image.view();
        white_balance::pick(
            &self.gpu.context(crate::gpu::Owner::Picks),
            pixels,
            PickParams::new(
                image.description().extent,
                space,
                image.description().linear_white as f32,
                image.pixel_at_uv(uv)?,
                view.pick_bounds(image.description().extent),
            ),
        )
    }

    /// Estimate a shadow tone from an uncorrected linear image patch in oriented view coordinates.
    /// The returned color is normalized linear sRGB. Only this small result leaves the GPU.
    pub fn pick_haze_color(&self, image: &(impl Shown + ?Sized), uv: [f32; 2]) -> Result<[f32; 3]> {
        let image = crate::image::rendered(image);
        self.check_owner(image)?;
        if uv.iter().any(|v| !v.is_finite() || !(0. ..=1.).contains(v)) {
            return Err("haze pick must be inside the photograph".into());
        }
        let (input, _) =
            ReadBinding::linear_rgb(image).ok_or("haze selection requires a linear image")?;
        let view = image.view();
        let pixel = image.pixel_at_uv(uv)?;
        let params = crate::nodes::finish::dehaze::Estimate::patch(
            image.description().extent,
            image
                .dehaze_basis
                .ok_or("haze selection requires a camera-basis guide")?,
            image.description().linear_white as f32,
            image.settings.recipe.is_monochrome(),
            pixel,
            view.pick_bounds(image.description().extent),
        );
        let result = crate::nodes::finish::dehaze::pick(
            &self.gpu.context(crate::gpu::Owner::Picks),
            input,
            params,
        )?;
        let bytes = self.gpu.readback(&result)?;
        let values: &[f32] = bytemuck::cast_slice(&bytes);
        if values[3] == 0. {
            return Err("No reliable haze color here. Choose a dark, hazy area.".into());
        }
        Ok([values[0], values[1], values[2]])
    }

    /// Analyze a region in cropped, rotated output pixels, or the whole view with None.
    /// Right and bottom bounds are excluded. Only counts and weights leave the GPU.
    pub fn scopes(
        &self,
        image: &(impl Shown + ?Sized),
        region: Option<crate::scopes::Region>,
        profile: &mut Profile,
    ) -> Result<crate::scopes::Scopes> {
        let image = crate::image::rendered(image);
        profile.mode.check_gpu_features(self.device().features())?;
        self.check_owner(image)?;
        if !matches!(
            image.description.layout,
            Layout::Rgb32Float | Layout::Scalar32Float
        ) {
            return Err("scope analysis requires floating image storage".into());
        }
        crate::scopes::analyze(
            &self.gpu.context(crate::gpu::Owner::Scopes),
            image,
            region,
            profile,
        )
    }

    pub fn adapter_name(&self) -> &str {
        &self.gpu.adapter_name
    }

    /// Returns owned full-sensor, tone-mapped floating RGB with a logical output view.
    /// Returns once all submitted work has finished.
    pub fn render(
        &self,
        source: &Source,
        settings: &RenderRequest,
        profile: &mut Profile,
    ) -> Result<RenderedImage> {
        settings.validate_for_camera(&source.metadata)?;
        let artifact = self
            .render_artifacts(source, settings, &["final"], profile)?
            .pop()
            .ok_or("missing final image")?;
        let crate::inspection::Content::Image(image) = artifact.content else {
            return Err("final output is not a whole image".into());
        };
        Ok(*image)
    }

    /// The samples of a whole render or a patch, for tests that compare them.
    #[cfg(test)]
    pub(crate) fn render_samples(
        &self,
        source: &Source,
        settings: &RenderRequest,
        profile: &mut Profile,
    ) -> Result<RenderedImage> {
        settings.validate_for_camera(&source.metadata)?;
        self.render_artifacts(source, settings, &["final"], profile)?
            .pop()
            .and_then(|artifact| artifact.content.into_image())
            .ok_or_else(|| "final output is not an image".into())
    }

    /// Request outputs by name so graph positions can change without changing callers.
    /// Only their dependencies run. Other intermediate outputs are not retained.
    pub fn render_artifacts(
        &self,
        source: &Source,
        settings: &RenderRequest,
        names: &[&str],
        profile: &mut Profile,
    ) -> Result<Vec<crate::inspection::Artifact>> {
        self.run_recipe(
            recipes::RecipeInput::Original(source),
            settings,
            RequestedOutputs::Photographic(names),
            profile,
            &mut Execution::default(),
        )
    }

    /// Render one or more outputs of a retained native photograph through the shared lifecycle.
    /// Missing input returns None. Supersession is reported in PhotoRender.
    #[allow(clippy::too_many_arguments)]
    pub fn render_native(
        &self,
        working: &mut WorkingSet,
        photo: u64,
        settings: &RenderRequest,
        names: &[&str],
        purpose: Purpose,
        cancel: impl Fn() -> bool,
        profile: &mut Profile,
        progress: impl Fn(RenderProgress),
    ) -> Result<Option<PhotoRender>> {
        driver::render_working_photo(
            self,
            working,
            PhotoKey {
                photo,
                resolution: Resolution::Native,
            },
            settings,
            names,
            purpose,
            &cancel,
            profile,
            Some(&progress),
        )
    }

    /// Render edits with reusable session checkpoints. None means a newer request
    /// took over safely, not that rendering failed.
    /// Checkpoints remain bound to this session's immutable source and this engine's device.
    pub fn render_native_photo(
        &self,
        session: &mut NativePhoto,
        settings: &RenderRequest,
        names: &[&str],
        cancel: impl Fn() -> bool,
        profile: &mut Profile,
    ) -> Result<Option<Vec<crate::inspection::Artifact>>> {
        self.render_native_photo_observed(session, settings, names, cancel, profile, None)
    }

    /// Render as `render_native_photo` does, reporting graph stages to
    /// `progress`, if given, after per-operation GPU completion.
    #[allow(clippy::too_many_arguments)]
    fn render_native_photo_observed(
        &self,
        session: &mut NativePhoto,
        settings: &RenderRequest,
        names: &[&str],
        cancel: impl Fn() -> bool,
        profile: &mut Profile,
        progress: Option<&dyn Fn(RenderProgress)>,
    ) -> Result<Option<Vec<crate::inspection::Artifact>>> {
        let preparation = profile.mode.enabled().then(web_time::Instant::now);
        session.cache.bind(&self.owner);
        session.cache.bind_source(session.source.origin());
        session.last_settings = Some(settings.clone());
        let mut execution = Execution {
            cache: Some(&mut session.cache),
            cancel: Some(&cancel),
            progress,
        };
        if let Some(start) = preparation {
            profile.record("prepare session cache", start);
        }
        let result = self.run_recipe(
            recipes::RecipeInput::Original(&session.source),
            settings,
            RequestedOutputs::Photographic(names),
            profile,
            &mut execution,
        );
        profile.measure("finish session cache", || {
            let detail = settings.parameters.preview_region.is_some();
            session.cache.finish_render(&result, detail, None);
        });
        match result {
            Ok(artifacts) => Ok(Some(artifacts)),
            Err(error) if error.downcast_ref::<Superseded>().is_some() => Ok(None),
            Err(error) => Err(error),
        }
    }

    #[cfg(test)]
    pub(crate) fn render_dng_base(
        &self,
        source: &Source,
        settings: &RenderRequest,
        profile: &mut Profile,
    ) -> Result<RenderedImage> {
        let artifact = self
            .run_recipe(
                recipes::RecipeInput::Original(source),
                settings,
                RequestedOutputs::DngBase,
                profile,
                &mut Execution::default(),
            )?
            .pop()
            .ok_or("missing DNG processing base")?;
        let crate::inspection::Content::Image(image) = artifact.content else {
            return Err("DNG processing base is not an image".into());
        };
        Ok(*image)
    }

    /// Writes an uncompressed RGB16 TIFF using the shared photographic export path.
    pub fn write_tiff(
        &self,
        image: &RenderedImage,
        path: &Path,
        profile: &mut Profile,
    ) -> Result<[u32; 2]> {
        self.write_image(
            image,
            path,
            crate::output::Format::Tiff,
            Default::default(),
            profile,
        )
    }

    /// Encodes and exports an image created by this engine.
    pub fn write_image(
        &self,
        image: &RenderedImage,
        path: &Path,
        format: crate::output::Format,
        options: crate::output::EncodingOptions,
        profile: &mut Profile,
    ) -> Result<[u32; 2]> {
        if path.exists() {
            return Err("output file already exists".into());
        }
        let encoded = self.encode(image, options.native_jxl(format), profile)?;
        let mut file = std::io::BufWriter::new(crate::platform::files::create_new(path)?);
        crate::output::write(
            &mut file,
            &encoded,
            format,
            options,
            &image.metadata,
            profile,
        )?;
        crate::platform::files::finish(file.into_inner().map_err(|error| error.into_error())?)?;
        Ok(encoded.extent)
    }

    /// Returns the oriented, cropped photograph in its destination color space.
    pub fn encode_image(
        &self,
        image: &RenderedImage,
        profile: &mut Profile,
    ) -> Result<EncodedImage> {
        self.encode(image, false, profile)
    }

    /// Native JXL stores pure-gamma ProPhoto samples instead of the usual transfer.
    pub(crate) fn encode(
        &self,
        image: &RenderedImage,
        native_jxl: bool,
        profile: &mut Profile,
    ) -> Result<EncodedImage> {
        profile.mode.check_gpu_features(self.device().features())?;
        self.check_owner(image)?;
        let mut params = image.params();
        let Space::ToneMappedRgb(space) = image.description.space else {
            return Err("photographic export requires tone-mapped RGB".into());
        };
        let mut graph = Graph::default();
        let rendered = graph.connect(
            crate::graph::boundary::RenderedInput {
                data: image.description.space.into(),
            },
            "",
            |_| Ok([]),
        )?;
        let input = rendered.id(&rendered.ports.image)?.index();
        // The camera's output preference is independent of working primaries.
        let destination = image
            .settings
            .parameters
            .tiff_color_space
            .unwrap_or_else(|| {
                crate::image::ColorSpace::from_metadata(&image.metadata)
                    .unwrap_or(crate::image::ColorSpace::Srgb)
                    .into()
            });
        params.output[2] = destination.encoding_code(native_jxl);
        // Neutral mono has the same white in every destination. Avoid adding
        // rounding differences between its otherwise equal channels.
        params.output[3] = u32::from(
            destination != TiffColorSpace::from(space) && !image.settings.recipe.is_monochrome(),
        );
        let node = graph.connect(
            crate::nodes::finish::resize::Encode {
                params,
                space,
                destination,
            },
            "",
            |p| Ok([p.input.from(input)]),
        )?;
        let encoded = node.id(&node.ports.output)?.index();
        let value = self
            .run_graph(
                Input::Rendered(image),
                &graph,
                &[encoded],
                profile,
                &mut Execution::default(),
            )?
            .pop()
            .ok_or("missing encoded image")?;
        let samples = profile.measure("readback wait and copy", || {
            self.gpu.readback(&value.buffer)
        })?;
        Ok(EncodedImage {
            samples,
            color_space: destination,
            extent: [params.output[0], params.output[1]],
        })
    }

    /// Materializes the logical view as an RGBA32Float texture on GPU.
    /// An optional extent changes the preview size, not the stored image or export size.
    /// Presenters use textureLoad/manual filtering or enable float32 filtering on the device.
    /// Colors stay in the working space so the presenter can apply display conversion.
    pub fn view_texture(
        &self,
        image: &(impl Shown + ?Sized),
        extent: Option<[u32; 2]>,
        profile: &mut Profile,
    ) -> Result<ImageTexture> {
        self.make_view_texture(
            crate::image::rendered(image),
            extent,
            ViewPrecision::Full,
            profile,
        )
    }

    /// The same view in half floats, with half the memory, for a photograph
    /// shown on its own. That is enough for display, but not for inspection
    /// layouts, whose codes reach 65535, or Difference pairs, which amplify
    /// differences up to 1024 times.
    pub fn display_texture(
        &self,
        image: &(impl Shown + ?Sized),
        extent: Option<[u32; 2]>,
        profile: &mut Profile,
    ) -> Result<ImageTexture> {
        self.make_view_texture(
            crate::image::rendered(image),
            extent,
            ViewPrecision::Half,
            profile,
        )
    }

    fn make_view_texture(
        &self,
        image: &RenderedImage,
        extent: Option<[u32; 2]>,
        precision: ViewPrecision,
        profile: &mut Profile,
    ) -> Result<ImageTexture> {
        let (layout, format, kernel) = match precision {
            ViewPrecision::Full => (
                Layout::Rgba32FloatTexture,
                wgpu::TextureFormat::Rgba32Float,
                crate::gpu::shader::display::view::MAIN,
            ),
            ViewPrecision::Half => (
                Layout::Rgba16FloatTexture,
                wgpu::TextureFormat::Rgba16Float,
                crate::gpu::shader::display::view_half::MAIN,
            ),
        };
        profile.mode.check_gpu_features(self.device().features())?;
        self.check_owner(image)?;
        if !matches!(
            image.description.layout,
            Layout::Rgb32Float | Layout::Scalar32Float
        ) {
            return Err("texture preparation requires floating image storage".into());
        }
        let mut params = image.params();
        let mut view = image.view();
        if let Some(size) = extent {
            // A patch's place in the whole view is at the whole view's scale.
            if view.sampling.is_some() && size != view.extent {
                return Err("a patch is shown at its own size".into());
            }
            params.output[..2].copy_from_slice(&size);
            view.extent = size;
        }
        let size = [params.output[0], params.output[1]];
        self.check_extent(size)?;
        if size
            .iter()
            .any(|v| *v > self.device().limits().max_texture_dimension_2d)
        {
            return Err("view exceeds GPU texture dimensions".into());
        }
        let start = Instant::now();
        let texture = self.gpu.display_texture(&wgpu::TextureDescriptor {
            label: Some("Floating image view"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })?;
        let mut display = self
            .gpu
            .context(crate::gpu::Owner::Display)
            .timed(profile.mode);
        display.view(
            &image.buffer,
            &params,
            &view.sampling_uniform(),
            &texture
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default()),
            kernel,
        )?;
        profile.record("submit view texture", start);
        for timings in display.finish_timings() {
            timings.collect(&self.gpu, profile)?;
        }
        Ok(ImageTexture {
            texture,
            description: Description {
                linear_white: image.description.linear_white,
                view_baked: true,
                extent: size,
                layout,
                space: image.description.space,
            },
        })
    }

    fn check_owner(&self, image: &RenderedImage) -> Result<()> {
        if !Arc::ptr_eq(&self.owner, &image.owner) {
            return Err("image belongs to another engine".into());
        }
        Ok(())
    }
    fn check_extent(&self, size: [u32; 2]) -> Result<()> {
        if size.contains(&0)
            || size.iter().any(|v| {
                v.div_ceil(8) > self.device().limits().max_compute_workgroups_per_dimension
            })
        {
            return Err("invalid or unsupported output dimensions".into());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "render/export_test.rs"]
mod export_tests;
#[cfg(test)]
#[path = "render/interactive_test.rs"]
mod interactive_tests;
#[cfg(test)]
#[path = "render/monochrome_test.rs"]
mod monochrome_tests;
#[cfg(test)]
#[path = "render/resize_export_test.rs"]
mod resize_export_tests;
#[cfg(test)]
#[path = "render/render_test.rs"]
mod tests;

#[cfg(test)]
#[path = "render/classic_test.rs"]
mod classic_tests;

#[cfg(test)]
#[path = "render/quattro_dng_test.rs"]
mod quattro_dng_tests;

/// Resolve camera interpretation at the recipe boundary before shared DNG fitting.
pub(crate) fn dng_appearance(
    metadata: &crate::source::Metadata,
    settings: &RenderRequest,
    statistics: WhiteBalanceStats,
) -> Result<crate::dng::appearance::Prepared> {
    recipes::prepare_dng_appearance(metadata, settings, statistics)
}

/// Resolve image-derived calibration before fitting an editable appearance.
pub(crate) fn estimated_white_balance(
    engine: &Engine,
    source: &Source,
    settings: &RenderRequest,
    profile: &mut Profile,
) -> Result<WhiteBalanceStats> {
    recipes::estimated_white_balance(engine, source, settings, profile)
}

pub(crate) fn quattro_inspection_outputs(
    metadata: Option<&crate::source::Metadata>,
    settings: &RenderRequest,
) -> Vec<crate::inspection::ImageOutput> {
    recipes::quattro::outputs(metadata, &settings.recipe)
}

#[cfg(test)]
#[path = "render/quattro_test.rs"]
mod quattro_tests;

#[cfg(test)]
#[path = "render/tiger_test.rs"]
mod tiger_tests;

#[cfg(test)]
#[path = "render/monochrome_capture_test.rs"]
mod monochrome_capture_tests;
