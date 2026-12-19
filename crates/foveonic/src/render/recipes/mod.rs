//! Selects authored photographic and DNG-base graphs before shared execution.

use super::{artifacts::ArtifactPlan, Engine, Settings};
use crate::{
    graph::Graph,
    interactive::Execution,
    nodes::sensor::calibration,
    profile::Profile,
    source::{Result, Source},
};

pub(super) mod classic;
mod finishing;
mod handover;
mod linear_edits;
pub(super) mod merrill;
#[cfg(test)]
mod patch_test;
#[cfg(test)]
#[path = "preview_test.rs"]
mod preview_tests;
pub(super) mod quattro;
#[cfg(test)]
#[path = "reach_test.rs"]
mod reach_tests;

/// A recipe keeps the original camera metadata even when native samples have been released.
#[derive(Clone, Copy)]
pub(super) enum RecipeInput<'a> {
    Original(&'a Source),
    Preparing {
        source: &'a Source,
        preparation: &'a super::source_preparation::SourcePreparation,
    },
    Metadata {
        metadata: &'a std::sync::Arc<crate::source::Metadata>,
        origin: &'a crate::source::SourceOrigin,
        preparation: &'a super::source_preparation::SourcePreparation,
    },
}
impl<'a> RecipeInput<'a> {
    pub fn metadata(self) -> &'a std::sync::Arc<crate::source::Metadata> {
        match self {
            Self::Original(source) | Self::Preparing { source, .. } => &source.metadata,
            Self::Metadata { metadata, .. } => metadata,
        }
    }
    pub fn origin(self) -> &'a crate::source::SourceOrigin {
        match self {
            Self::Original(source) | Self::Preparing { source, .. } => source.origin(),
            Self::Metadata { origin, .. } => origin,
        }
    }
    pub fn preparation(self) -> Option<&'a super::source_preparation::SourcePreparation> {
        match self {
            Self::Original(_) => None,
            Self::Preparing { preparation, .. } | Self::Metadata { preparation, .. } => {
                Some(preparation)
            }
        }
    }
    pub fn original(self) -> Result<&'a Source> {
        match self {
            Self::Original(source) | Self::Preparing { source, .. } => Ok(source),
            Self::Metadata { .. } => Err(Box::new(super::execute::SourceRequired)),
        }
    }
    pub fn context(self) -> super::execute::Input<'a> {
        match self {
            Self::Original(source) | Self::Preparing { source, .. } => {
                super::execute::Input::Source(source)
            }
            Self::Metadata { metadata, .. } => super::execute::Input::Metadata(metadata),
        }
    }
}

pub(super) enum Recipe<'a> {
    Photographic(&'a [&'a str]),
    DngBase,
}

/// How a camera family builds its graphs, and the answers that need the
/// recipe to give: its output size, its sharpening default and whether it can
/// process a region alone. Shared recipe code selects a family once and never
/// names one.
pub(super) trait FamilyRecipe: super::Family {
    /// The family's part of a photograph's record: where the photograph lies
    /// on the stored samples and what the camera was set to. It is read from
    /// what the file's reader found, before the record exists.
    fn describe(
        &self,
        properties: &std::collections::BTreeMap<String, String>,
        calibration: &crate::source::Calibration,
        stored: [u32; 2],
    ) -> crate::source::FamilyRecord;

    /// The photographic graph up to the shared RGB boundary.
    fn build(
        &self,
        engine: &Engine,
        source: RecipeInput<'_>,
        settings: &Settings,
        names: &[&str],
        profile: &mut Profile,
        execution: &mut Execution<'_>,
    ) -> Result<BuiltRecipe>;

    /// The technical graph whose result an editable DNG stores.
    fn build_dng(
        &self,
        engine: &Engine,
        source: &Source,
        technical: &Settings,
        profile: &mut Profile,
        execution: &mut Execution<'_>,
    ) -> Result<BuiltRecipe>;

    /// The camera interpretation an editable DNG's profile carries.
    fn dng_appearance(
        &self,
        metadata: &crate::source::Metadata,
        settings: &Settings,
        statistics: super::WhiteBalanceStats,
    ) -> Result<crate::dng::appearance::Prepared>;

    /// The color space an editable DNG's profile applies the white balance bias in.
    fn white_balance_bias_space(
        &self,
        metadata: &crate::source::Metadata,
    ) -> Result<crate::color_space::ColorSpace>;

    /// The sharpening amount that Auto resolves to.
    fn default_sharpen_amount(
        &self,
        settings: &Settings,
        metadata: &crate::source::Metadata,
    ) -> Result<f32>;

    /// Whether two recipes resolve that amount from the same inputs.
    fn automatic_sharpening_matches(&self, settings: &Settings, other: &Settings) -> bool;

    /// Whether the recipe can process a visible region alone, with neighboring context.
    fn regional_available(
        &self,
        _settings: &Settings,
        _metadata: &crate::source::Metadata,
    ) -> bool {
        false
    }

    /// Scene statistics the recipe's white balance needs. Most recipes need none.
    fn estimated_white_balance(
        &self,
        _engine: &Engine,
        _source: &Source,
        _settings: &Settings,
        _profile: &mut Profile,
    ) -> Result<super::WhiteBalanceStats> {
        Ok(super::WhiteBalanceStats::default())
    }
}

/// The one place a saved family identity selects its implementation.
pub(super) fn family_recipe(id: crate::source::ProcessingFamily) -> &'static dyn FamilyRecipe {
    use crate::source::ProcessingFamily;
    match id {
        ProcessingFamily::Merrill => &merrill::Merrill,
        ProcessingFamily::Classic => &classic::Classic,
        ProcessingFamily::Quattro => &quattro::Quattro,
    }
}

/// The implementation for the camera that recorded this metadata.
pub(super) fn family_recipe_of(
    metadata: &crate::source::Metadata,
) -> Result<&'static dyn FamilyRecipe> {
    Ok(family_recipe(metadata.record.family))
}

fn extract_region(
    graph: &mut Graph,
    input: usize,
    source: [u32; 2],
    rect: [u32; 4],
    output: &'static str,
) -> Result<usize> {
    use crate::nodes::finish::image_region::Region;
    let region = Region::new(graph.outputs[input].data, source, rect, output)?;
    let node = graph.connect(region, "", |ports| Ok([ports.input.from(input)]))?;
    Ok(node.id(&node.ports.output)?.index())
}

pub(super) struct BuiltRecipe {
    pub(super) graph: Graph,
    pub(super) final_id: usize,
    pub(super) params: calibration::EncodeParams,
    /// Shared RGB sample indices to native sensor sample indices, before authored rotation.
    pub(super) rgb_to_native: [[f64; 3]; 2],
    /// Working RGB grid at the shared photographic boundary, before output encoding.
    pub(super) rgb_extent: [u32; 2],
    /// Valid image bounds on that RGB grid, independent of sensor/output framing.
    pub(super) rgb_bounds: [u32; 4],
    /// For a patch, the whole photograph's sampling and the patch's place in it.
    pub(super) sampling: Option<crate::image::Sampling>,
}

impl BuiltRecipe {
    /// How the recipe's image shows its photograph.
    pub(super) fn view(&self) -> crate::image::View {
        crate::image::View {
            sampling: self.sampling,
            ..camera_view(self.params)
        }
    }

    /// Keep one rectangle of the image. Later steps see it as the whole
    /// image, with the photograph's position inside it restated. The image's
    /// samples must lie on the sensor's axes, as every camera grid's do.
    pub(super) fn cut(&mut self, rectangle: [u32; 4]) -> Result<()> {
        let [left, top, right, bottom] = rectangle;
        self.final_id = extract_region(
            &mut self.graph,
            self.final_id,
            self.rgb_extent,
            rectangle,
            "frame.rgb",
        )?;
        let inside = |bounds: [u32; 4]| {
            [
                bounds[0].max(left) - left,
                bounds[1].max(top) - top,
                bounds[2].min(right) - left,
                bounds[3].min(bottom) - top,
            ]
        };
        self.rgb_extent = [right - left, bottom - top];
        self.rgb_bounds = inside(self.rgb_bounds);
        self.params.source[..2].copy_from_slice(&self.rgb_extent);
        self.params.crop = inside(self.params.crop);
        self.rgb_to_native[0][2] += self.rgb_to_native[0][0] * f64::from(left);
        self.rgb_to_native[1][2] += self.rgb_to_native[1][1] * f64::from(top);
        self.graph.set_view(self.final_id, self.view());
        Ok(())
    }

    /// Resize the photograph this image shows to `output` samples, for a
    /// request that names its own size. `window` is that photograph on the
    /// stored samples. An image already that size is left alone.
    pub(super) fn resize(
        &mut self,
        output: [u32; 2],
        window: [u32; 4],
        space: crate::color_space::ColorSpace,
    ) -> Result<()> {
        let [left, top, right, bottom] = self.params.crop;
        if output == [right - left, bottom - top] {
            return Ok(());
        }
        let extent = self.rgb_extent;
        self.final_id = self.graph.add(
            crate::graph::Operation::ResampleRgb {
                params: calibration::EncodeParams {
                    mapping: [
                        [(right - left) as f32, 0., left as f32 - 0.5, 1.],
                        [0., (bottom - top) as f32, top as f32 - 0.5, 1.],
                    ],
                    source: [extent[0], extent[1], 0, 0],
                    crop: [0, 0, extent[0], extent[1]],
                    output: [output[0], output[1], 0, 0],
                },
                space,
            },
            &[self.final_id],
        )?;
        self.params.source[..2].copy_from_slice(&output);
        self.params.crop = [0, 0, output[0], output[1]];
        let [l, t, r, b] = window.map(f64::from);
        let step = [
            (r - l) / f64::from(output[0]),
            (b - t) / f64::from(output[1]),
        ];
        self.rgb_to_native = [
            [step[0], 0., l + 0.5 * step[0] - 0.5],
            [0., step[1], t + 0.5 * step[1] - 0.5],
        ];
        self.rgb_extent = output;
        self.rgb_bounds = self.params.crop;
        self.graph.set_view(self.final_id, self.view());
        Ok(())
    }
}

fn camera_view(params: calibration::EncodeParams) -> crate::image::View {
    crate::image::View {
        sampling: None,
        crop: params.crop,
        rotation: params.source[2],
        extent: [params.output[0], params.output[1]],
    }
}

fn requested(graph: &Graph, names: &[&str]) -> bool {
    !names.contains(&"final")
        && names
            .iter()
            .all(|name| graph.outputs.iter().any(|o| o.name == *name))
}

fn execution_settings<'a>(
    metadata: &crate::source::Metadata,
    settings: &'a Settings,
    names: &[&str],
) -> std::borrow::Cow<'a, Settings> {
    let mut request = std::borrow::Cow::Borrowed(settings);
    if settings.parameters.preview_region.is_some()
        && (settings.parameters.working_scale.is_reduced()
            || !matches!(names, ["final"] | ["linear.base"])
            || !settings.regional_preview_available(metadata))
    {
        request.to_mut().parameters.preview_region = None;
    }
    request
}

/// What a recipe builds from. `authored` names the presets As Shot stands for.
/// `effective` also fixes Auto exposure and the family's processing choices.
struct RecipeSettings {
    authored: Settings,
    effective: Settings,
}

fn recipe_settings(
    planned: &Settings,
    metadata: &crate::source::Metadata,
    dng: bool,
) -> Result<RecipeSettings> {
    let authored = planned.with_camera_choices(metadata).into_owned();
    let resolved = authored.resolved_exposure(metadata);
    let input = if dng {
        std::borrow::Cow::Owned(resolved.dng_settings())
    } else {
        resolved
    };
    let effective = input
        .processing_settings(metadata.record.family)
        .into_owned();
    Ok(RecipeSettings {
        authored,
        effective,
    })
}

pub(super) struct PreparedRecipe {
    pub(super) built: BuiltRecipe,
    pub(super) settings: Settings,
    requested: Settings,
    regional: Option<crate::rotation::Regional>,
}
impl PreparedRecipe {
    pub(super) fn account(&self, retained: &mut crate::recipe::RetainedBytes) -> Option<()> {
        self.settings.account(retained);
        self.requested.account(retained);
        self.built.graph.account(retained)
    }

    pub(super) fn compose(&self, artifacts: &mut [crate::inspection::Artifact]) {
        if let Some(region) = self.regional {
            for artifact in artifacts {
                artifact.settings = self.requested.clone();
                if let crate::inspection::Content::Patch(patch) = &mut artifact.content {
                    patch.0.settings = self.requested.clone();
                    patch.0.regional = Some(region);
                }
            }
        }
    }
}

impl Engine {
    pub(super) fn prepare_recipe(
        &self,
        source: RecipeInput<'_>,
        settings: &Settings,
        recipe: Recipe<'_>,
        profile: &mut Profile,
        execution: &mut Execution<'_>,
    ) -> Result<(PreparedRecipe, ArtifactPlan)> {
        let names = match recipe {
            Recipe::Photographic(names) => names,
            Recipe::DngBase => &["final"],
        };
        let preparation = profile.mode.enabled().then(web_time::Instant::now);
        execution.check()?;
        profile.mode.check_gpu_features(self.device().features())?;
        settings.validate_values()?;
        if names.is_empty() {
            return Err("empty recipe request".into());
        }
        // Image artifacts must describe the region actually rendered, so
        // whole-frame fallback still applies saved crop and rotation.
        let mut request = execution_settings(source.metadata(), settings, names);
        if matches!(recipe, Recipe::DngBase) {
            request.to_mut().parameters.working_scale = super::Scale::NATIVE;
            request.to_mut().parameters.preview_region = None;
        }
        let requested = request.as_ref();
        let regional = if let Some(rect) = requested
            .parameters
            .preview_region
            .filter(|_| !requested.rotation.is_neutral())
        {
            Some(requested.rotation.regional(
                source.metadata().record.extent.shown(),
                requested.crop,
                rect,
            )?)
        } else {
            None
        };
        let camera_settings = regional.map(|region| {
            let mut camera_settings = requested.clone();
            camera_settings.parameters.preview_region = Some(region.camera);
            camera_settings.crop = Default::default();
            camera_settings.rotation = Default::default();
            camera_settings
        });
        // Artifacts keep the planned settings, including As Shot.
        let planned = camera_settings.as_ref().unwrap_or(requested);
        let RecipeSettings {
            authored,
            effective,
        } = recipe_settings(
            planned,
            source.metadata(),
            matches!(recipe, Recipe::DngBase),
        )?;
        let build = |effective: &Settings,
                     authored: &Settings,
                     profile: &mut Profile,
                     execution: &mut Execution<'_>|
         -> Result<(BuiltRecipe, ArtifactPlan)> {
            let mut built = match recipe {
                Recipe::Photographic(_) => build_photographic(
                    self, source, effective, authored, names, profile, execution,
                )?,
                Recipe::DngBase => build_dng(
                    self,
                    source.original()?,
                    effective,
                    authored,
                    profile,
                    execution,
                )?,
            };
            if planned.parameters.preview_region.is_some() {
                built.graph.set_view(built.final_id, built.view());
            }
            let plan =
                ArtifactPlan::resolve(source.context().extent(), &mut built, names, planned)?;
            Ok((built, plan))
        };
        let (mut built, mut artifacts) = build(&effective, &authored, profile, execution)?;
        // A patch first builds over the whole frame. Its operations' support rules
        // then say which rectangle it reads, and it is built again on that.
        if planned.parameters.preview_region.is_some() {
            if let Some(storage) = built.graph.patch_storage(
                built.final_id,
                built.view().reads(),
                source.context().extent(),
            )? {
                let plan = |settings: &Settings| {
                    let mut settings = settings.clone();
                    settings.parameters.patch_storage = Some(storage);
                    settings
                };
                (built, artifacts) =
                    build(&plan(&effective), &plan(&authored), profile, execution)?;
            }
        }
        linear_edits::prioritize_cache(&mut built.graph);
        if let Some(start) = preparation {
            profile.record("prepare render recipe", start);
        }
        if let Some(progress) = execution.progress {
            progress(super::RenderProgress::Prepared);
        }
        Ok((
            PreparedRecipe {
                built,
                settings: planned.clone(),
                requested: requested.clone(),
                regional,
            },
            artifacts,
        ))
    }
}

pub(super) fn build_camera(
    engine: &Engine,
    source: RecipeInput<'_>,
    settings: &Settings,
    names: &[&str],
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<BuiltRecipe> {
    family_recipe_of(source.metadata())?.build(engine, source, settings, names, profile, execution)
}

/// Finishing needs the camera's full result. Families check inspection
/// availability against the original request before narrowing it here.
fn camera_targets<'a>(names: &'a [&'a str]) -> &'a [&'a str] {
    if names.iter().any(|n| n.starts_with("finish.")) {
        &["final"]
    } else {
        names
    }
}

#[allow(clippy::too_many_arguments)]
fn build_photographic(
    engine: &Engine,
    source: RecipeInput<'_>,
    effective: &Settings,
    authored: &Settings,
    names: &[&str],
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<BuiltRecipe> {
    let effective = effective.active_tone_settings();
    let camera = finishing::camera_settings(&effective);
    let built = build_camera(engine, source, &camera, names, profile, execution)?;
    let mut built = finishing::build(&effective, built, names, execution)?;
    if authored.parameters.dehaze_estimate
        && effective.dehaze_auto()
        && !built
            .graph
            .outputs
            .iter()
            .any(|o| o.name == "dehaze.analysis")
    {
        let analysis = build_camera(
            engine,
            source,
            &camera,
            &["dehaze.analysis"],
            profile,
            execution,
        )?;
        built.graph.append(analysis.graph, "dehaze-swatch");
    }
    Ok(built)
}

/// Select only declared sensor inputs reachable in this exact photographic graph.
pub(super) fn sensor_data_graph(
    engine: &Engine,
    source: RecipeInput<'_>,
    settings: &Settings,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<Graph> {
    let request = execution_settings(source.metadata(), settings, &["final"]);
    let RecipeSettings {
        authored,
        effective,
    } = recipe_settings(&request, source.metadata(), false)?;
    let settings = &authored;
    let mut built = build_photographic(
        engine,
        source,
        &effective,
        settings,
        &["final"],
        profile,
        execution,
    )?;
    let plan = ArtifactPlan::resolve(
        source.context().extent(),
        &mut built,
        &["final"],
        &effective,
    )?;
    let required = built.graph.required(&plan.roots)?;
    built.graph.sensor_data_outputs.retain(|id| required[*id]);
    Ok(built.graph)
}

fn build_dng(
    engine: &Engine,
    source: &Source,
    technical: &Settings,
    authored: &Settings,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<BuiltRecipe> {
    let mut recipe = family_recipe_of(&source.metadata)?
        .build_dng(engine, source, technical, profile, execution)?;
    linear_edits::bake(
        engine,
        RecipeInput::Original(source),
        authored,
        &mut recipe,
        profile,
        execution,
    )?;
    Ok(recipe)
}

fn saturation(
    graph: &mut Graph,
    input: usize,
    space: crate::color_space::ColorSpace,
    settings: &Settings,
) -> Result<usize> {
    use crate::nodes::finish::reference_saturation;
    let factor = settings.reference_saturation();
    // Inspection resolves names before graph pruning. A neutral stage offers no image.
    if reference_saturation::is_identity(factor) {
        return Ok(input);
    }
    let prepared =
        reference_saturation::Prepared::new(space, factor, settings.prevent_color_clipping);
    let node = graph.connect(prepared, "", |ports| Ok([ports.input.from(input)]))?;
    Ok(node.id(&node.ports.output)?.index())
}

/// Resolve camera interpretation once before the numerical DNG fitter.
pub(super) fn prepare_dng_appearance(
    metadata: &crate::source::Metadata,
    settings: &Settings,
    statistics: super::WhiteBalanceStats,
) -> Result<crate::dng::appearance::Prepared> {
    let resolved = settings.resolved_exposure(metadata);
    let settings = resolved.as_ref();
    let effective_edits = settings.processing_settings(metadata.record.family);
    let baked_chromatic_edits = effective_edits.linear_chromatic_active();
    let dng = settings.dng_settings();
    let effective = dng.processing_settings(metadata.record.family);
    let settings = &effective;
    let family = family_recipe_of(metadata)?;
    let mut prepared = family.dng_appearance(metadata, settings, statistics)?;
    if settings.adaptive_tone_active() {
        prepared.defer_range_compensation();
    }
    if !settings.is_monochrome() && !settings.white_balance_bias.is_neutral() {
        let space = family.white_balance_bias_space(metadata)?;
        prepared.white_balance_bias(settings.white_balance_bias.matrix(space))?;
    }
    if baked_chromatic_edits {
        prepared.sample_notes = Some("Selected pre-tone color reconstruction and chromatic edits are baked through the inverse linear profile basis. Camera response, exposure and global presentation remain in the profile.");
    }
    Ok(prepared)
}

/// Select source-derived statistics only for recipes that require them.
pub(super) fn estimated_white_balance(
    engine: &Engine,
    source: &Source,
    settings: &Settings,
    profile: &mut Profile,
) -> Result<super::WhiteBalanceStats> {
    family_recipe_of(&source.metadata)?.estimated_white_balance(engine, source, settings, profile)
}
