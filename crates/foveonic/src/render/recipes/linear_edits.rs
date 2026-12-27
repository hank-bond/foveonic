//! Composes shared pre-curve edits and DNG baking using camera-supplied signal context.

use super::{requested, BuiltRecipe};
use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{BrightnessGuide, DehazeAnalysis, OutputId},
        DataType, Graph, Operation,
    },
    interactive::Execution,
    nodes::finish::{
        adaptive_tone, advanced_color, color_editor, dehaze, linear_basis, linear_gain,
        perceptual_grade,
        photographic::{local_contrast, sharpen, tone},
        tone_equalizer,
    },
    profile::Profile,
    render::{Engine, RenderRequest, Rendering, Scale},
    source::Result,
};

/// Camera response and the shared profile-dependent analysis scale.
#[derive(Clone)]
pub(super) struct Adaptive {
    pub params: adaptive_tone::Params,
    pub curve: crate::recipe::Shared<f32>,
    pub analysis_scale: Scale,
}
impl Adaptive {
    pub(super) fn new(
        settings: &RenderRequest,
        recipe: &BuiltRecipe,
        space: ColorSpace,
        white: f32,
        curve: impl Into<crate::recipe::Shared<f32>>,
        thumb_scale: Scale,
    ) -> Result<Self> {
        let curve = curve.into();
        Ok(Self {
            params: adaptive_tone::Params::new(
                recipe.rgb_extent,
                recipe.rgb_bounds,
                white,
                space,
                settings.recipe.photographic.base_response,
                settings.parameters.adaptive_tone_tuning,
                &curve,
            )?
            .with_exposure(settings.recipe.exposure)?,
            curve,
            analysis_scale: adaptive_analysis_scale(settings, thumb_scale)?,
        })
    }
}

/// Profiles select a target grid. The fit's image is pooled from the guide's
/// image, so it is never finer than that grid or the main working grid.
fn adaptive_analysis_scale(settings: &RenderRequest, thumb_scale: Scale) -> Result<Scale> {
    let guide = settings
        .parameters
        .processing_quality
        .guide_scale(settings.parameters.working_scale);
    if settings.parameters.processing_quality == crate::render::ProcessingQuality::Quality {
        return Ok(guide);
    }
    let divisor =
        if settings.recipe.photographic.base_response == crate::render::BaseResponse::Strong {
            (thumb_scale.divisor() / 2).max(1)
        } else {
            thumb_scale.divisor()
        };
    Ok(guide.coarsest(Scale::new(divisor)?))
}

/// Camera recipes supply code units and geometry. Numerical nodes do not identify cameras.
#[derive(Clone)]
pub(super) struct Context {
    pub dehaze_basis: Option<dehaze::Basis>,
    pub adaptive: Option<Adaptive>,
    pub space: ColorSpace,
    /// Nominal white of the main linear image.
    pub white: f32,
    /// Classifier normalization; Merrill retains its established 4096-code unit.
    pub guide_white: f32,
    /// Working pixels per native pixel, independent of viewport crop size.
    pub scale: f32,
}

/// Camera responses use a 16-bit code lattice. Evaluate metadata curves only.
pub(super) fn pivot_from_response(white: f32, response: impl Fn(f64) -> f64) -> Result<f32> {
    let curve = response_curve(response);
    tone_equalizer::pivot_with_white(&curve, 0., white)
}

pub(super) fn response_curve(response: impl Fn(f64) -> f64) -> Vec<f32> {
    const CODE_TABLE_LENGTH: usize = 1 << 16;
    (0..CODE_TABLE_LENGTH)
        .map(|code| response(code as f64) as f32)
        .collect()
}

pub(super) fn active(settings: &RenderRequest) -> bool {
    settings.recipe.white_balance_bias_active()
        || settings.advanced_color_active()
        || baked_active(settings)
}
fn baked_active(settings: &RenderRequest) -> bool {
    settings.dehaze_active()
        || settings.adaptive_tone_active()
        || settings.recipe.color_editor_active()
        || settings.recipe.universal_saturation_active()
        || (settings.recipe.tone_enabled
            && (!settings.recipe.tonal_ranges.is_neutral()
                || settings.recipe.photographic.brightness != 0.
                || settings.recipe.photographic.local_contrast != 0.))
        || (settings.recipe.sharpening_enabled
            && settings.recipe.photographic.sharpening.is_active())
}

pub(super) fn needs_dehaze(settings: &RenderRequest, names: &[&str]) -> bool {
    settings.dehaze_active() || names.iter().any(|name| name.starts_with("dehaze."))
}

pub(super) fn requested_output(name: &str) -> bool {
    matches!(
        name,
        "dehaze.input"
            | "dehaze.rgb"
            | crate::render::controls::DEHAZE_ANALYSIS
            | "base-response.mask"
            | "base-response.rgb"
            | "base-response.analysis"
            | "base-response.analysis-mask"
            | "linear.base"
            | "linear.edits-input"
            | "linear.edits"
            | "color-editor.input"
            | "color-editor.guide"
            | "color-editor.rgb"
            | "advanced-color.input"
            | "advanced-color.rgb"
            | "perceptual.input"
            | "perceptual.rgb"
            | "perceptual.shadows"
            | "perceptual.midtones"
            | "perceptual.highlights"
            | "tonal-ranges.input"
            | "tonal-ranges.mask"
            | "tonal-ranges.rgb"
            | "brightness.input"
            | "linear.brightness"
            | "local-contrast.input"
            | "linear.local-contrast"
            | "linear.sharpen-input"
            | "linear.sharpen"
    )
}

pub(super) fn alias(
    recipe: &mut BuiltRecipe,
    space: ColorSpace,
    output: &'static str,
) -> Result<()> {
    recipe.final_id = super::connect_view(
        &mut recipe.graph,
        recipe.final_id,
        crate::graph::boundary::ImageAlias {
            dehaze_basis: None,
            data: DataType::LinearRgb(space),
            output,
        },
    )?;
    let mut view = recipe.view();
    view.crop = recipe.rgb_bounds;
    recipe.graph.set_view(recipe.final_id, view);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build(
    engine: &Engine,
    source: super::RecipeInput<'_>,
    settings: &RenderRequest,
    recipe: &mut BuiltRecipe,
    names: &[&str],
    context: Context,
    pivot: impl FnOnce(&mut Profile) -> Result<f32>,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<()> {
    let Context {
        dehaze_basis,
        adaptive,
        space,
        white,
        guide_white,
        scale,
    } = context;
    let haze_scale = settings
        .parameters
        .processing_quality
        .guide_scale(settings.parameters.working_scale);
    let extent = recipe.rgb_extent;
    white_balance(recipe, settings, space)?;
    alias(recipe, space, "linear.edits-input")?;
    if requested(&recipe.graph, names) {
        return Ok(());
    }
    if needs_dehaze(settings, names) {
        let basis = dehaze_basis.ok_or("missing Dehaze camera basis")?;
        recipe.final_id = super::connect_view(
            &mut recipe.graph,
            recipe.final_id,
            crate::graph::boundary::ImageAlias {
                data: DataType::LinearRgb(space),
                output: "dehaze.input",
                dehaze_basis: Some(basis),
            },
        )?;
        if requested(&recipe.graph, names) {
            return Ok(());
        }
        let input = recipe.final_id;
        recipe.graph.retain_for_session(input);
        let analysis = haze_analysis(
            engine, source, settings, recipe, space, white, basis, haze_scale, profile, execution,
        )?;
        recipe.graph.retain_for_session(analysis.index());
        recipe.graph.prioritize_for_session(analysis.index());
        if requested(&recipe.graph, names) {
            return Ok(());
        }
        if settings.dehaze_active() {
            let node = recipe.graph.connect(
                dehaze::Correction {
                    params: dehaze::Params::new(
                        extent,
                        basis,
                        white,
                        settings.recipe.is_monochrome(),
                        settings.recipe.dehaze,
                    ),
                    space,
                },
                "",
                |p| Ok([p.rgb.from(input), p.analysis.bind(analysis)]),
            )?;
            recipe.final_id = node.id(&node.ports.output)?.index();
        } else {
            alias(recipe, space, "dehaze.rgb")?;
        }
        execution.check()?;
        if requested(&recipe.graph, names) {
            return Ok(());
        }
    }
    if let Some(Adaptive {
        params,
        curve,
        analysis_scale,
    }) = adaptive
    {
        let params = params.with_geometry(extent, recipe.rgb_bounds, scale)?;
        let input = recipe.final_id;
        recipe.graph.retain_for_session(input);
        let working = settings.parameters.working_scale;
        let application_scale = settings.parameters.processing_quality.guide_scale(working);
        let main = WholePhoto::main(recipe, scale);
        // When one image serves both grids it keeps the analysis scope, so
        // its cache identity matches renders that share one image.
        let application_scope = if application_scale == analysis_scale {
            "base-response-analysis"
        } else {
            "base-response-application"
        };
        let application = if settings.parameters.preview_region.is_some() {
            // A patch cannot see the whole photo, so the camera builds it.
            whole_photo_branch(
                engine,
                source,
                settings,
                recipe,
                space,
                white,
                dehaze_basis,
                application_scale,
                application_scope,
                profile,
                execution,
            )?
        } else {
            main.pooled(
                &mut recipe.graph,
                application_scale.divisor() / working.divisor(),
                application_scale,
                space,
                application_scope,
            )?
        };
        let analysis = application.pooled(
            &mut recipe.graph,
            analysis_scale.divisor() / application_scale.divisor(),
            analysis_scale,
            space,
            "base-response-analysis",
        )?;
        let mut guide = |whole: WholePhoto, scope| -> Result<_> {
            let guide = whole.guide(space, white)?;
            // The guide reads its RGB directly. An inspection alias in
            // between would keep a nested whole-photo build from sharing it.
            let scope = if whole.rgb == input { "" } else { scope };
            let node = recipe.graph.connect(
                tone_equalizer::AdaptiveGuide { guide, space },
                scope,
                |p| Ok([p.input.from(whole.rgb)]),
            )?;
            Ok((node.id(&node.ports.output)?, guide))
        };
        let (application_mask, application_guide) = guide(application, application_scope)?;
        let (analysis_guide_mask, analysis_guide) = if analysis.rgb == application.rgb {
            (application_mask, application_guide)
        } else {
            guide(analysis, "base-response-analysis")?
        };
        mask_inspection(
            &mut recipe.graph,
            application_mask,
            application_guide,
            "base-response.mask",
            names,
        )?;
        let analysis_rgb = super::connect_view(
            &mut recipe.graph,
            analysis.rgb,
            crate::graph::boundary::ImageAlias {
                dehaze_basis: None,
                data: DataType::LinearRgb(space),
                output: "base-response.analysis",
            },
        )?;
        let analysis_mask = super::connect_view(
            &mut recipe.graph,
            analysis_guide_mask.index(),
            crate::graph::boundary::ImageAlias {
                dehaze_basis: None,
                data: DataType::BrightnessGuide,
                output: "base-response.analysis-guide",
            },
        )?;
        let analysis_mask = recipe.graph.output_id(analysis_mask, BrightnessGuide)?;
        mask_inspection(
            &mut recipe.graph,
            analysis_mask,
            analysis_guide,
            "base-response.analysis-mask",
            names,
        )?;
        // Later entries outrank earlier ones. Every pan needs the application guide.
        if analysis.rgb != input {
            recipe.graph.prioritize_for_session(analysis_rgb);
        }
        for (whole, mask) in [
            (analysis, analysis_guide_mask),
            (application, application_mask),
        ] {
            if whole.rgb == input {
                recipe.graph.retain_for_session(mask.index());
            } else {
                recipe.graph.prioritize_for_session(mask.index());
            }
        }
        let geometry =
            |whole: WholePhoto| params.with_geometry(whole.extent, whole.bounds, whole.sampling);
        let params = if application.rgb == input {
            params
        } else {
            params.with_application_guide(
                geometry(application)?,
                guide_mapping(recipe.rgb_to_native, application.to_native)?,
                application_scale == working,
            )?
        };
        let analysis_geometry = geometry(analysis)?;
        // The fit reads only whole-photo samples, so a moved patch reuses it.
        let fit = recipe.graph.connect(
            adaptive_tone::Fit {
                analysis: analysis_geometry,
                curve: curve.clone(),
                space,
            },
            "",
            |p| Ok([p.rgb.from(analysis_rgb), p.guide.bind(analysis_mask)]),
        )?;
        let fit = fit.id(&fit.ports.output)?;
        recipe.graph.retain_for_session(fit.index());
        let node = recipe.graph.connect(
            adaptive_tone::Apply {
                window: Default::default(),
                params,
                curve,
                space,
            },
            "",
            |p| {
                Ok([
                    p.rgb.from(input),
                    p.guide.bind(application_mask),
                    p.fit.bind(fit),
                ])
            },
        )?;
        recipe.final_id = node.id(&node.ports.output)?.index();
        recipe.graph.retain_for_session(recipe.final_id);
        execution.check()?;
        if requested(&recipe.graph, names) {
            return Ok(());
        }
    }
    let grade_requested = names.iter().any(|name| name.starts_with("perceptual."));
    let hdr_requested = names
        .iter()
        .any(|name| matches!(*name, "tonal-ranges.mask" | "tonal-ranges.rgb"));
    let tonal_pivot = if settings.recipe.universal_saturation_active()
        || grade_requested
        || !settings.recipe.tonal_ranges.is_neutral()
        || hdr_requested
    {
        pivot(profile)?
    } else {
        0.
    };
    if settings.recipe.universal_saturation()
        && (settings.recipe.universal_saturation_active() || grade_requested)
    {
        alias(recipe, space, "perceptual.input")?;
        let input = recipe.final_id;
        recipe.graph.retain_for_session(input);
        let grade = perceptual_grade::Prepared::new(
            space,
            white,
            tonal_pivot,
            settings.recipe.photographic.perceptual,
            settings.recipe.is_monochrome(),
        )
        .with_clipping_protection(settings.recipe.prevent_color_clipping);
        for mask in grade.masks() {
            if names.contains(&mask.name()) {
                recipe
                    .graph
                    .connect(mask, "", |p| Ok([p.input.from(input)]))?;
            }
        }
        if requested(&recipe.graph, names) {
            return Ok(());
        }
        if settings.recipe.universal_saturation_active() {
            let node = recipe
                .graph
                .connect(grade, "", |p| Ok([p.input.from(input)]))?;
            recipe.final_id = node.id(&node.ports.output)?.index();
        } else {
            alias(recipe, space, "perceptual.rgb")?;
        }
        if requested(&recipe.graph, names) {
            return Ok(());
        }
    }
    let mut advanced_guide = None;
    if settings.recipe.color_editor_active()
        || settings.advanced_color_active()
        || names.contains(&"color-editor.guide")
    {
        let mut guide = aligned_color_guide(engine, source, settings, recipe, profile, execution)?;
        let DataType::LinearRgb(guide_space) = guide.graph.outputs[guide.final_id].data else {
            return Err("color guide must be linear RGB".into());
        };
        if guide_space != space {
            return Err("Color Editor guide color space mismatch".into());
        }
        white_balance(&mut guide, settings, space)?;
        let guide_final = guide.final_id;
        let mapping = recipe.graph.append(guide.graph, "color-editor-guide");
        let guide_id = super::connect_view(
            &mut recipe.graph,
            mapping[guide_final],
            crate::graph::boundary::ImageAlias {
                dehaze_basis: None,
                data: DataType::LinearRgb(space),
                output: "color-editor.guide",
            },
        )?;
        advanced_guide = Some(guide_id);
        if requested(&recipe.graph, names) {
            return Ok(());
        }
        alias(recipe, space, "color-editor.input")?;
        let editor = color_editor::Prepared::new(
            settings.recipe.photographic.color_editor,
            space,
            white,
            guide_white,
            scale,
            settings.recipe.is_monochrome(),
        )
        .with_clipping_protection(settings.recipe.prevent_color_clipping);
        let node = recipe.graph.connect(editor, "", |p| {
            Ok([
                p.image.input().from(recipe.final_id),
                p.guide.from(guide_id),
            ])
        })?;
        recipe.final_id = node.id(node.ports.image.output())?.index();
        execution.check()?;
        if requested(&recipe.graph, names) {
            return Ok(());
        }
    }
    if !settings.recipe.tonal_ranges.is_neutral()
        || names.iter().any(|n| {
            matches!(
                *n,
                "tonal-ranges.input" | "tonal-ranges.mask" | "tonal-ranges.rgb"
            )
        })
    {
        alias(recipe, space, "tonal-ranges.input")?;
        let input = recipe.final_id;
        recipe.graph.retain_for_session(input);
        if requested(&recipe.graph, names) {
            return Ok(());
        }
        let scope = "tonal-ranges-application";
        let working = settings.parameters.working_scale;
        let guide_scale = settings.parameters.processing_quality.guide_scale(working);
        let whole = if settings.parameters.preview_region.is_some() {
            // A patch cannot see the whole photo, so the camera builds it
            // with every edit before Tonal Ranges.
            let mut overview = settings.clone();
            overview.parameters.dehaze_estimate = false;
            let (_, branch) = whole_photo_rgb(
                engine,
                source,
                overview,
                guide_scale,
                &["tonal-ranges.input"],
                profile,
                execution,
            )?;
            WholePhoto::appended(recipe, branch, guide_scale, scope)
        } else {
            WholePhoto::main(recipe, scale).pooled(
                &mut recipe.graph,
                guide_scale.divisor() / working.divisor(),
                guide_scale,
                space,
                scope,
            )?
        };
        let guide = whole.guide(space, white)?;
        let scope = if whole.rgb == input { "" } else { scope };
        let node = recipe
            .graph
            .connect(tone_equalizer::ToneMask { guide, space }, scope, |p| {
                Ok([p.input.from(whole.rgb)])
            })?;
        let mask = node.id(&node.ports.output)?;
        let sampling = if whole.rgb == input {
            recipe.graph.retain_for_session(mask.index());
            None
        } else {
            recipe.graph.prioritize_for_session(mask.index());
            // Same-grid Whole gains also read padding anchors beside the
            // active crop, so a same-grid guide keeps every cell of its image.
            let bounds = if guide_scale == working {
                [0, 0, whole.extent[0], whole.extent[1]]
            } else {
                whole.bounds
            };
            let sampling = tone_equalizer::GuideSampling::new(
                whole.extent,
                bounds,
                guide_mapping(recipe.rgb_to_native, whole.to_native)?,
                guide.cell_step(),
                guide.cell_step(),
            )?;
            Some(sampling)
        };
        mask_inspection(&mut recipe.graph, mask, guide, "tonal-ranges.mask", names)?;
        if requested(&recipe.graph, names) {
            return Ok(());
        }
        let node = recipe.graph.connect(
            tone_equalizer::Ranges {
                sampling,
                window: Default::default(),
                controls: settings.recipe.tonal_ranges,
                pivot: tonal_pivot,
                white,
                space,
            },
            "",
            |p| Ok([p.image.input().from(input), p.guide.bind(mask)]),
        )?;
        recipe.final_id = node.id(node.ports.image.output())?.index();
        execution.check()?;
        if requested(&recipe.graph, names) {
            return Ok(());
        }
    }
    if settings.recipe.photographic.brightness != 0. {
        alias(recipe, space, "brightness.input")?;
        recipe.graph.retain_for_session(recipe.final_id);
        let brightness = tone::Brightness::new(
            space,
            settings.recipe.photographic.brightness,
            settings.recipe.exposure,
            white,
        );
        let node = recipe
            .graph
            .connect(brightness, "", |p| Ok([p.input.from(recipe.final_id)]))?;
        recipe.final_id = node.id(&node.ports.output)?.index();
        execution.check()?;
        if requested(&recipe.graph, names) {
            return Ok(());
        }
    }
    if settings.recipe.photographic.local_contrast != 0. {
        let filter = local_contrast::Prepared::new(
            space,
            settings.recipe.photographic.local_contrast,
            scale,
            white,
        );
        alias(recipe, space, "local-contrast.input")?;
        recipe.graph.retain_for_session(recipe.final_id);
        let node = recipe
            .graph
            .connect(filter, "", |p| Ok([p.input.from(recipe.final_id)]))?;
        recipe.final_id = node.id(&node.ports.output)?.index();
        execution.check()?;
        if requested(&recipe.graph, names) {
            return Ok(());
        }
    }
    if settings.recipe.sharpening_enabled && settings.recipe.photographic.sharpening.is_active() {
        let filter =
            sharpen::Prepared::new(space, settings.recipe.photographic.sharpening, scale, white);
        alias(recipe, space, "linear.sharpen-input")?;
        recipe.graph.retain_for_session(recipe.final_id);
        let node = recipe
            .graph
            .connect(filter, "", |p| Ok([p.input.from(recipe.final_id)]))?;
        recipe.final_id = node.id(&node.ports.output)?.index();
        execution.check()?;
        if requested(&recipe.graph, names) {
            return Ok(());
        }
    }
    if settings.advanced_color_active() {
        alias(recipe, space, "advanced-color.input")?;
        recipe.graph.retain_for_session(recipe.final_id);
        if requested(&recipe.graph, names) {
            return Ok(());
        }
        let advanced = advanced_color::Prepared::new(
            settings.recipe.photographic.color_editor.advanced,
            space,
            white,
            guide_white,
            settings.recipe.exposure,
            settings.recipe.is_monochrome(),
            settings.parameters.color_range_preview,
        )
        .with_clipping_protection(settings.recipe.prevent_color_clipping);
        let guide = advanced_guide.ok_or("missing Advanced color guide")?;
        let node = recipe
            .graph
            .connect(std::sync::Arc::new(advanced), "", |p| {
                Ok([p.image.from(recipe.final_id), p.guide.from(guide)])
            })?;
        recipe.final_id = node.id(&node.ports.output)?.index();
        execution.check()?;
        if requested(&recipe.graph, names) {
            return Ok(());
        }
    }
    alias(recipe, space, "linear.edits")
}

/// Shared camera RGB preparation for whole-photo analysis consumers. The caller
/// owns its processing choices. This boundary owns only scale and presentation.
fn whole_photo_rgb(
    engine: &Engine,
    source: super::RecipeInput<'_>,
    mut settings: RenderRequest,
    scale: Scale,
    names: &[&str],
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<(RenderRequest, BuiltRecipe)> {
    settings.parameters.working_scale = scale;
    settings.parameters.preview_region = None;
    let recipe = super::build_camera(engine, source, &settings, names, profile, execution)?;
    Ok((settings, recipe))
}

/// Compose the input's native sample map with the inverse guide sample map.
fn guide_mapping(input: [[f64; 3]; 2], guide: [[f64; 3]; 2]) -> Result<[[f32; 4]; 2]> {
    let [[a, b, tx], [c, d, ty]] = guide;
    let determinant = a * d - b * c;
    if !determinant.is_finite() || determinant == 0. {
        return Err("adaptive guide sampling is not invertible".into());
    }
    let inverse = [
        [d / determinant, -b / determinant],
        [-c / determinant, a / determinant],
    ];
    Ok(std::array::from_fn(|axis| {
        let [x, y] = inverse[axis];
        [
            (x * input[0][0] + y * input[1][0]) as f32,
            (x * input[0][1] + y * input[1][1]) as f32,
            (x * (input[0][2] - tx) + y * (input[1][2] - ty)) as f32,
            0.,
        ]
    }))
}

/// Both guides use the same pre-curve signal. Fitting and application select
/// independent grids without changing authored processing or applying tone twice.
#[allow(clippy::too_many_arguments)]
fn adaptive_rgb(
    engine: &Engine,
    source: super::RecipeInput<'_>,
    settings: &RenderRequest,
    space: ColorSpace,
    white: f32,
    dehaze_basis: Option<dehaze::Basis>,
    scale: Scale,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<BuiltRecipe> {
    let mut overview = settings.clone();
    overview.recipe.photographic.base_response = Default::default();
    overview.parameters.dehaze_estimate = false;
    let output = if settings.dehaze_active() {
        "dehaze.rgb"
    } else {
        "linear.edits-input"
    };
    let (overview, mut branch) = whole_photo_rgb(
        engine,
        source,
        overview,
        scale,
        &["linear.base"],
        profile,
        execution,
    )?;
    build(
        engine,
        source,
        &overview,
        &mut branch,
        &[output],
        Context {
            dehaze_basis,
            adaptive: None,
            space,
            white,
            guide_white: white,
            scale: scale.factor(),
        },
        |_| Err("tone pivot is not required for guide preparation".into()),
        profile,
        execution,
    )?;

    Ok(branch)
}

/// The whole photo on one grid, before a consumer prepares its guide.
#[derive(Clone, Copy)]
struct WholePhoto {
    rgb: usize,
    extent: [u32; 2],
    bounds: [u32; 4],
    /// Grid pixels per native pixel along each axis.
    sampling: f32,
    to_native: [[f64; 3]; 2],
}

impl WholePhoto {
    /// The main image, when it covers the whole photo.
    fn main(recipe: &BuiltRecipe, sampling: f32) -> Self {
        Self {
            rgb: recipe.final_id,
            extent: recipe.rgb_extent,
            bounds: recipe.rgb_bounds,
            sampling,
            to_native: recipe.rgb_to_native,
        }
    }

    /// A whole-photo camera build at `scale`, added to the render's graph.
    fn appended(recipe: &mut BuiltRecipe, branch: BuiltRecipe, scale: Scale, scope: &str) -> Self {
        let mapping = recipe.graph.append(branch.graph, scope);
        Self {
            rgb: mapping[branch.final_id],
            extent: branch.rgb_extent,
            bounds: branch.rgb_bounds,
            sampling: scale.factor(),
            to_native: branch.rgb_to_native,
        }
    }

    /// The brightness guide filter sized for this image.
    fn guide(self, space: ColorSpace, white: f32) -> Result<tone_equalizer::Guide> {
        Ok(tone_equalizer::Guide::new(
            self.extent,
            tone_equalizer::radius_for_scale(self.sampling),
            space,
        )?
        .with_white(white))
    }

    /// Area-average this image by `divisor`. A divisor of one is the image itself.
    fn pooled(
        self,
        graph: &mut Graph,
        divisor: u32,
        scale: Scale,
        space: ColorSpace,
        scope: &str,
    ) -> Result<Self> {
        if divisor == 1 {
            return Ok(self);
        }
        // Pool the whole frame, margin included: a guide's wide filter reads it.
        let pool = crate::nodes::sensor::pool::Prepared::new(
            self.extent,
            divisor,
            scale,
            crate::nodes::sensor::pool::Signal::Rgb,
        )?;
        let pooled = graph.connect(pool.layers(DataType::LinearRgb(space))?, scope, |p| {
            Ok([p.image.input().from(self.rgb)])
        })?;
        let rgb = pooled.id(pooled.ports.image.output())?.index();
        let (bounds, to_native) = pooled_frame(self.bounds, self.to_native, divisor);
        Ok(Self {
            rgb,
            extent: pool.output_extent(),
            bounds,
            sampling: self.sampling / divisor as f32,
            to_native,
        })
    }
}

/// Valid bounds and native mapping of a grid pooled by `divisor` from its origin.
fn pooled_frame(
    [left, top, right, bottom]: [u32; 4],
    to_native: [[f64; 3]; 2],
    divisor: u32,
) -> ([u32; 4], [[f64; 3]; 2]) {
    // Keep only cells that lie wholly inside the photo, so the fit and the
    // guide's edge clamp never read a cell mixed with the sensor border.
    // The pooled image's display view rounds outward instead; nothing here uses it.
    let bounds = [
        left.div_ceil(divisor),
        top.div_ceil(divisor),
        right / divisor,
        bottom / divisor,
    ];
    // Sample-index coordinates: a pooled cell's center lies between its pixels.
    let step = f64::from(divisor);
    // Offset from a pooled cell's first pixel to its centre, along each axis.
    let center = (step - 1.) / 2.;
    (
        bounds,
        to_native.map(|[x, y, offset]| [x * step, y * step, (x + y) * center + offset]),
    )
}

/// Build the whole photo from the camera at `scale`, for renders whose main
/// image covers only a patch.
#[allow(clippy::too_many_arguments)]
fn whole_photo_branch(
    engine: &Engine,
    source: super::RecipeInput<'_>,
    settings: &RenderRequest,
    recipe: &mut BuiltRecipe,
    space: ColorSpace,
    white: f32,
    dehaze_basis: Option<dehaze::Basis>,
    scale: Scale,
    scope: &str,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<WholePhoto> {
    let branch = adaptive_rgb(
        engine,
        source,
        settings,
        space,
        white,
        dehaze_basis,
        scale,
        profile,
        execution,
    )?;
    Ok(WholePhoto::appended(recipe, branch, scale, scope))
}

#[allow(clippy::too_many_arguments)]
fn haze_analysis(
    engine: &Engine,
    source: super::RecipeInput<'_>,
    settings: &RenderRequest,
    recipe: &mut BuiltRecipe,
    space: ColorSpace,
    white: f32,
    basis: dehaze::Basis,
    analysis_scale: Scale,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<OutputId<DehazeAnalysis>> {
    let scope = "dehaze-analysis";
    let estimate = |graph: &mut Graph, rgb, extent, bounds, scope: &str| -> Result<_> {
        let node = graph.connect(
            dehaze::Analysis {
                params: dehaze::Estimate::new(
                    extent,
                    basis,
                    white,
                    settings.recipe.is_monochrome(),
                    bounds,
                    settings.parameters.processing_quality,
                )
                .with_color_estimation(settings.recipe.dehaze.shadow.is_none()),
                space,
            },
            scope,
            |p| Ok([p.input.from(rgb)]),
        )?;
        node.id(&node.ports.output)
    };
    if settings.parameters.preview_region.is_none() {
        if analysis_scale == settings.parameters.working_scale {
            return estimate(
                &mut recipe.graph,
                recipe.final_id,
                recipe.rgb_extent,
                recipe.rgb_bounds,
                "",
            );
        }
        // The main image holds the whole photo before Dehaze, so pool it.
        let whole = WholePhoto::main(recipe, settings.parameters.working_scale.factor()).pooled(
            &mut recipe.graph,
            analysis_scale.divisor() / settings.parameters.working_scale.divisor(),
            analysis_scale,
            space,
            scope,
        )?;
        return estimate(
            &mut recipe.graph,
            whole.rgb,
            whole.extent,
            whole.bounds,
            scope,
        );
    }
    // A patch cannot see the whole photo, so the camera builds it. Stop before
    // shared edits so estimating the color never feeds back into itself.
    let mut overview = settings.clone();
    overview.recipe.dehaze = Default::default();
    overview.recipe.photographic.base_response = Default::default();
    let (_, mut branch) = whole_photo_rgb(
        engine,
        source,
        overview,
        analysis_scale,
        &["linear.base"],
        profile,
        execution,
    )?;
    white_balance(&mut branch, settings, space)?;
    let analysis = estimate(
        &mut branch.graph,
        branch.final_id,
        branch.rgb_extent,
        branch.rgb_bounds,
        "",
    )?;
    let id = recipe.graph.append(branch.graph, scope)[analysis.index()];
    recipe.graph.output_id(id, DehazeAnalysis)
}

fn white_balance(
    recipe: &mut BuiltRecipe,
    settings: &RenderRequest,
    space: ColorSpace,
) -> Result<()> {
    // Inspection resolves names before pruning. A neutral bias offers no image.
    if settings.recipe.white_balance_bias_active() {
        let balance = linear_basis::WhiteBalance {
            rows: settings.recipe.white_balance_bias.rows(space),
            space,
        };
        let node = recipe
            .graph
            .connect(balance, "", |p| Ok([p.input.from(recipe.final_id)]))?;
        recipe.final_id = node.id(&node.ports.output)?.index();
    }
    Ok(())
}

/// The cleaned color guide on the main image's grid. A guide patch reserves the
/// main render's filter context, and may keep more, which is cropped away.
fn aligned_color_guide(
    engine: &Engine,
    source: super::RecipeInput<'_>,
    settings: &RenderRequest,
    recipe: &BuiltRecipe,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<BuiltRecipe> {
    let mut guide = color_guide(engine, source, settings, profile, execution)?;
    let window = grid_window(
        guide.rgb_to_native,
        guide.rgb_extent,
        recipe.rgb_to_native,
        recipe.rgb_extent,
    )
    .ok_or("Color Editor guide framing mismatch")?;
    if window != [0, 0, guide.rgb_extent[0], guide.rgb_extent[1]] {
        guide.final_id = super::extract_region(
            &mut guide.graph,
            guide.final_id,
            guide.rgb_extent,
            window,
            "color-editor.guide-window",
        )?;
    }
    // The guide now lies on the main image's grid.
    guide.rgb_extent = recipe.rgb_extent;
    guide.rgb_bounds = recipe.rgb_bounds;
    guide.rgb_to_native = recipe.rgb_to_native;
    Ok(guide)
}

/// Where the main image's grid lies inside the guide's, when the guide covers it
/// on the same sample lattice: the guide sample at the same native position
/// as the main image's first one, from the lattice's shared linear part. A
/// lattice may be turned by quarter turns, as a camera orientation that a
/// recipe bakes turns it.
fn grid_window(
    guide: [[f64; 3]; 2],
    guide_extent: [u32; 2],
    main: [[f64; 3]; 2],
    main_extent: [u32; 2],
) -> Option<[u32; 4]> {
    let [[a, b, gx], [c, d, gy]] = guide;
    if [[a, b], [c, d]] != [[main[0][0], main[0][1]], [main[1][0], main[1][1]]] {
        return None;
    }
    let determinant = a * d - b * c;
    if determinant == 0. {
        return None;
    }
    let [dx, dy] = [main[0][2] - gx, main[1][2] - gy];
    let [left, top] = [
        (d * dx - b * dy) / determinant,
        (a * dy - c * dx) / determinant,
    ];
    let [right, bottom] = [
        left + f64::from(main_extent[0]),
        top + f64::from(main_extent[1]),
    ];
    let inside = left >= 0.
        && top >= 0.
        && right <= f64::from(guide_extent[0])
        && bottom <= f64::from(guide_extent[1]);
    (inside && left.fract() == 0. && top.fract() == 0.).then_some([
        left as u32,
        top as u32,
        right as u32,
        bottom as u32,
    ])
}

fn color_guide(
    engine: &Engine,
    source: super::RecipeInput<'_>,
    settings: &RenderRequest,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<BuiltRecipe> {
    let mut color = settings.clone();
    color.recipe.rendering = Rendering::Color;
    let family = crate::render::family_of(source.metadata())?;
    // The neutral color look is independent of the authored rendering and mono mix:
    // Standard where the camera offers it, otherwise the recorded mode.
    let standard = crate::render::family::STANDARD_COLOR_MODE;
    color.recipe.color_mode = if crate::render::controls::camera_offers(
        "/color_mode",
        &source.metadata().record,
        standard,
    ) {
        standard.into()
    } else {
        crate::render::AS_SHOT.into()
    };
    color.recipe = color
        .recipe
        .with_camera_choices(source.metadata())
        .into_owned();
    color.parameters.processing_sections.noise = true;
    color.parameters.processing_sections.detail = true;
    color.recipe.sharpen_amount = Some(0.);
    // A patch keeps the main recipe's storage rectangle, while requesting the
    // technical boundary before shared edits. Universal also omits native
    // creative sharpening.
    if !settings.recipe.photographic.sharpening.is_active() {
        color.recipe.photographic.sharpening.amount = 0.;
    }
    color.recipe.photographic.sharpening.method = crate::render::PhotographicMethod::Universal;
    let mut noise = family.default_noise_controls();
    noise.detail_enabled = false;
    color.recipe.reconstruction = Some(noise);
    color.recipe.color_dq_gain = None;
    family.normalize(&mut color.recipe);
    super::build_camera(engine, source, &color, &["linear.base"], profile, execution)
}

/// Prioritize costly linear checkpoints after the complete graph has been composed.
pub(super) fn prioritize_cache(graph: &mut Graph) {
    // Native Quattro frames cannot retain every RGB checkpoint in the session
    // budget. Prefer the HDR/Local Contrast boundary and the independent color
    // classifier over cheaper later sharpening and tone intermediates.
    let boundaries: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            matches!(
                node.operation,
                Operation::TonalRanges(_)
                    | Operation::LinearLocalContrast(_)
                    | Operation::PerceptualGrade(_)
                    | Operation::PerceptualMask(_)
            )
        })
        .flat_map(|node| node.inputs.iter().copied())
        .collect();
    let editor_inputs: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            matches!(
                node.operation,
                Operation::LinearColorEditor(_) | Operation::AdvancedColor(_)
            )
        })
        .flat_map(|node| node.inputs.iter().copied())
        .collect();
    for input in boundaries.into_iter().chain(editor_inputs) {
        graph.prioritize_for_session(input);
    }
}

pub(super) fn bake(
    engine: &Engine,
    source: super::RecipeInput<'_>,
    authored: &RenderRequest,
    recipe: &mut BuiltRecipe,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<()> {
    let mut settings = authored.resolved_exposure(source.metadata()).into_owned();
    settings.parameters.working_scale = Scale::NATIVE;
    settings.parameters.preview_region = None;
    settings.parameters.color_range_preview = None;
    let effective = settings.processing_settings(source.metadata().record.family);
    let active = effective.active_tone_settings();
    if !baked_active(&active) {
        return Ok(());
    }
    let camera = super::finishing::camera_settings(&active);
    let reference = super::build_camera(
        engine,
        source,
        &camera,
        &["linear.edits"],
        profile,
        execution,
    )?;
    if reference.rgb_extent != recipe.rgb_extent
        || reference.params.source[..2] != recipe.params.source[..2]
        || reference.params.output[..2] != recipe.params.output[..2]
        || reference.params.crop != recipe.params.crop
    {
        return Err("DNG linear edit framing mismatch".into());
    }
    let before = reference
        .graph
        .outputs
        .iter()
        .position(|o| o.name == "linear.edits-input")
        .ok_or("missing linear edit input")?;
    let after = reference.final_id;
    let DataType::LinearRgb(space) = reference.graph.outputs[after].data else {
        return Err("linear edit reference must be RGB".into());
    };
    let samples = linear_basis::DngSamples::new(recipe.graph.outputs[recipe.final_id].data)?;
    let mapping = recipe.graph.append(reference.graph, "dng-edit-reference");
    recipe.final_id = if active.linear_chromatic_active() || active.dehaze_active() {
        let statistics =
            super::estimated_white_balance(engine, source.original()?, &active, profile)?;
        let appearance = super::prepare_dng_appearance(source.metadata(), &active, statistics)?;
        let matrix = if active.recipe.is_monochrome() {
            appearance.technical_from_monochrome()?
        } else {
            appearance.technical_from_native()?
        };
        let basis = linear_basis::Basis {
            rows: linear_basis::rows(matrix.0),
            space,
            samples,
        };
        let node = recipe
            .graph
            .connect(basis, "", |p| Ok([p.input.from(mapping[after])]))?;
        node.id(&node.ports.output)?.index()
    } else {
        let gain = linear_gain::Prepared { samples, space };
        let node = recipe.graph.connect(gain, "", |p| {
            Ok([
                p.source.from(recipe.final_id),
                p.before.from(mapping[before]),
                p.after.from(mapping[after]),
            ])
        })?;
        node.id(&node.ports.output)?.index()
    };
    execution.check()
}

/// Expanded masks belong to inspection, while processing retains the compact guide.
fn mask_inspection(
    graph: &mut Graph,
    input: OutputId<BrightnessGuide>,
    guide: tone_equalizer::Guide,
    output: &'static str,
    names: &[&str],
) -> Result<()> {
    if names.contains(&output) {
        graph.connect(tone_equalizer::Expand { guide, output }, "", |p| {
            Ok([p.input.bind(input)])
        })?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "linear_edits_test.rs"]
mod tests;
