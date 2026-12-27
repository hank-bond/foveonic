//! Resolves Merrill camera coordinates and selected photographic appearance for DNG.

use crate::{
    color_space::ColorSpace,
    dng::appearance::{srgb_to_pcs, Matrix, MatrixAppearance, Prepared},
    nodes::{color::color_mode, finish::tone, sensor::calibration},
    recipe::Shared,
    render::{Engine, Keep, RenderRequest},
    source::{Metadata, Result},
};
use std::sync::Arc;

// Technical linear RGB uses the recovered 12-bit nominal-white code.
const LINEAR_CODE_WHITE: f64 = 4095.;

/// Photographs, HDR classification and DNG fitting share one selected response.
pub(super) fn curve(
    metadata: &Metadata,
    mode: &color_mode::Settings,
    settings: &RenderRequest,
) -> Result<Vec<f32>> {
    tone::prepare_selected(
        metadata,
        mode,
        settings.recipe.tone,
        settings.recipe.is_monochrome(),
    )
}

/// The response for these controls from the engine's preparation cache. The
/// Adaptive basis is kept for the photograph, an edited response as recent.
pub(super) fn cached_curve(
    engine: &Engine,
    metadata: &Arc<Metadata>,
    mode: &color_mode::Settings,
    controls: tone::Controls,
    monochrome: bool,
    keep: Keep,
) -> Result<Shared<f32>> {
    let key = tone::key(mode, controls, monochrome);
    let curve: Arc<Shared<f32>> = engine.prepared(metadata, key, keep, || {
        Ok(tone::prepare_selected(metadata, mode, controls, monochrome)?.into())
    })?;
    Ok((*curve).clone())
}

pub(super) fn prepare(m: &Metadata, settings: &RenderRequest) -> Result<Prepared> {
    if settings.recipe.is_monochrome() {
        let mut prepared = Prepared::monochrome(
            curve(m, &super::dng_base::unselected_mode(), settings)?,
            f64::from(settings.recipe.exposure),
            LINEAR_CODE_WHITE,
        )?;
        retain_headroom(&mut prepared, settings);
        return Ok(prepared);
    }
    let key = m
        .lists
        .get("WhiteBalanceGains")
        .and_then(|x| x.get(&settings.recipe.white_balance))
        .ok_or("missing DNG WB gains")?;
    let gains = m.fixed::<3>(key)?;
    if gains.iter().any(|v| !v.is_finite() || *v <= 0.) {
        return Err("invalid DNG WB gains".into());
    }
    let n = gains.map(|v| 1. / v);
    let maximum = n.into_iter().fold(0., f64::max);
    // Readers see rounded rationals, not our full-precision WB values.
    // Use those same values here so the fitted look matches their input.
    let neutral = n.map(|v| (v / maximum * 1_000_000.).round() / 1_000_000.);
    if neutral.iter().any(|v| *v <= 0.) {
        return Err("unrepresentable DNG neutral".into());
    }
    let unselected = color_mode::Settings {
        tone_index: 0,
        contrast: 0.,
        compensation: None,
    };
    let rows = calibration::color(m, &settings.recipe.white_balance, &unselected)?.matrix;
    let base = Matrix(std::array::from_fn(|i| f64::from(rows[i / 3][i % 3])));
    let mode = color_mode::prepare(m, &settings.recipe.color_mode)?;
    let selected = Matrix(mode.camera_matrix(base.0));
    let mapping = base
        .inverse()?
        .then(Matrix::diagonal(gains.map(|v| 1. / v / LINEAR_CODE_WHITE)));
    let space = ColorSpace::from_metadata(m)?;
    let pcs = match space {
        ColorSpace::ProPhotoRgb => return Err("ROMM is not a camera metadata color space".into()),
        ColorSpace::Srgb => srgb_to_pcs()?,
        ColorSpace::AdobeRgb => Matrix([
            0.6097559, 0.2052401, 0.1492240, 0.3111242, 0.6256560, 0.0632197, 0.0194811, 0.0608902,
            0.7448387,
        ])
        .white_normalized()?,
    };
    let camera_to_linear = Matrix::diagonal(gains).then(selected);
    let (_, iso) = crate::noise::processing_gain(m)?;
    let mut prepared = Prepared::matrix(MatrixAppearance {
        mapping,
        neutral,
        camera_to_linear,
        linear_to_pcs: pcs,
        after_response: Matrix::diagonal([1.; 3]),
        tone: curve(m, &mode, settings)?,
        calibration_exposure: (f64::from(iso) / maximum).log2(),
        exposure: f64::from(settings.recipe.exposure),
    })?;
    prepared = prepared.with_reference_saturation(
        f64::from(settings.recipe.reference_saturation()),
        settings.recipe.prevent_color_clipping,
    );
    retain_headroom(&mut prepared, settings);
    Ok(prepared)
}

fn retain_headroom(prepared: &mut Prepared, settings: &RenderRequest) {
    if settings.recipe.photographic.base_response.is_adaptive() {
        prepared.defer_range_compensation();
    }
}
