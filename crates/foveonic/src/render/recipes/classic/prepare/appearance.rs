//! Prepares Classic root detail, photographic response, and editable DNG appearance.

use super::super::reference::{PROFILE_POWER, RANGE_RECONSTRUCTION_ISO};
use super::{
    capture_iso, named, prepare_color, prepare_unselected_color, prepare_with_white_balance,
    scalar, validate_request, Color, Metadata, Result, Settings,
};
use crate::{
    color_space::TransferFunction,
    nodes::finish::{root_detail, signed_response},
    recipe::{Key, Shared},
    render::{recipes::linear_edits, Engine, Keep},
};
use std::sync::Arc;

pub(crate) fn prepare_root(
    metadata: &Metadata,
    crop: [u32; 4],
    rotation: u32,
) -> Result<root_detail::Prepared> {
    prepare_root_on_grid(
        metadata,
        crop,
        rotation,
        [metadata.width as u32, metadata.height as u32],
        1.,
    )
}

pub(crate) fn prepare_root_on_grid(
    metadata: &Metadata,
    crop: [u32; 4],
    rotation: u32,
    extent: [u32; 2],
    scale: f64,
) -> Result<root_detail::Prepared> {
    let mut green = scalar(metadata, "GreenWeight", 0.)?;
    let mut high = scalar(metadata, "GreenHighLimit", 0.)? as i32;
    let low = scalar(metadata, "GreenLowLimit", 0.)? as i32;
    if green == 0. && high == 0 && low == 0 {
        green = 0.001;
        high = 200;
    }
    let root = root_detail::Prepared::new(extent, crop, green, high, scale)?;
    let root = if matches!(rotation % 360, 90 | 270) {
        root.with_horizontal_first()
    } else {
        root
    };
    Ok(root)
}

pub(super) fn prepare_photographic(
    metadata: &Metadata,
    settings: &Settings,
) -> Result<signed_response::Prepared> {
    let (controls, adjustments) = photographic_inputs(metadata, settings)?;
    photographic(controls, adjustments, settings.prevent_color_clipping)
}

/// The photographic response from the engine's preparation cache.
pub(crate) fn cached_photographic(
    engine: &Engine,
    metadata: &Arc<Metadata>,
    settings: &Settings,
) -> Result<Arc<signed_response::Prepared>> {
    let (controls, adjustments) = photographic_inputs(metadata, settings)?;
    let clipping = settings.prevent_color_clipping;
    let key = photographic_key(controls, adjustments, clipping);
    engine.prepared(metadata, key, Keep::Recent, || {
        photographic(controls, adjustments, clipping)
    })
}

/// The Adaptive basis: the response without exposure, tone or saturation
/// edits, sampled for each linear code. It is kept for the photograph.
pub(crate) fn cached_adaptive_basis(
    engine: &Engine,
    metadata: &Arc<Metadata>,
    settings: &Settings,
) -> Result<Shared<f32>> {
    let mut baseline = settings.clone();
    baseline.exposure = 0.;
    baseline.tone = Default::default();
    baseline.saturation = 1.;
    let (mut controls, adjustments) = photographic_inputs(metadata, &baseline)?;
    // Sampling the linear response never reads detail, so sharpening edits
    // must not store another basis.
    controls.detail = 0.;
    let clipping = baseline.prevent_color_clipping;
    let key = photographic_key(controls, adjustments, clipping);
    let curve: Arc<Shared<f32>> = engine.prepared(metadata, key, Keep::ForPhoto, || {
        let response = photographic(controls, adjustments, clipping)?;
        Ok(linear_edits::response_curve(|code| {
            response.evaluate_linear([code / signed_response::SIGNAL_CODE_UNIT; 3])[1]
        })
        .into())
    })?;
    Ok((*curve).clone())
}

fn photographic_inputs(
    metadata: &Metadata,
    settings: &Settings,
) -> Result<(signed_response::Controls, signed_response::ToneAdjustments)> {
    let iso = capture_iso(metadata)?;
    let mut adjustments =
        super::super::policy::CameraPolicy::from_metadata(metadata).tone_adjustments(iso);
    // The reference adds the selected mode's contrast compensation to the
    // user contrast before constructing its shared photographic tone curve.
    if let Ok(name) = named(
        metadata,
        "ColorModeContrastCompensations",
        &settings.color_mode,
    ) {
        adjustments.contrast += f64::from(metadata.scalar(name)? as f32);
    }
    let controls = signed_response::Controls {
        exposure: settings.exposure as f64,
        shadows: settings.tone.shadows,
        contrast: settings.tone.contrast,
        highlights: settings.tone.highlights,
        saturation: if settings.is_monochrome() {
            0.
        } else {
            (settings.reference_saturation() as f64 - 1.) * 2.
        },
        detail: f64::from(settings.effective_sharpen_amount(metadata)?) - 1.,
    };
    Ok((controls, adjustments))
}

/// Names every input `photographic` reads.
fn photographic_key(
    c: signed_response::Controls,
    a: signed_response::ToneAdjustments,
    clipping: bool,
) -> Key {
    Key::pod(&[
        c.exposure,
        c.shadows,
        c.contrast,
        c.highlights,
        c.saturation,
        c.detail,
        a.exposure,
        a.shadows,
        a.contrast,
        a.highlights,
    ])
    .with(&u32::from(clipping))
}

fn photographic(
    controls: signed_response::Controls,
    adjustments: signed_response::ToneAdjustments,
    clipping: bool,
) -> Result<signed_response::Prepared> {
    let finish = signed_response::prepare(
        controls,
        [1.; 3],
        adjustments,
        // The reference profile uses a pure power response, without the
        // standard ROMM shadow toe. Primaries remain ROMM after decoding.
        TransferFunction::Power(PROFILE_POWER),
    )?;
    Ok(finish.with_clipping_protection(clipping))
}

/// Build an editable camera basis and approximate selected-mode mapping.
pub(crate) fn prepare_dng_appearance(
    metadata: &Metadata,
    settings: &Settings,
    statistics: crate::render::WhiteBalanceStats,
) -> Result<crate::dng::appearance::SignedAppearance> {
    use crate::dng::appearance::{Matrix, SignedAppearance};
    validate_request(metadata, settings)?;
    if settings.is_monochrome() {
        let identity = Matrix::diagonal([1.; 3]);
        // The selected monochrome mixture is singular and already baked into
        // the technical base. Replicate its green signal for exactly neutral
        // stored RGB and defer only its response.
        return Ok(SignedAppearance {
            mapping: [0., 1. / 4096., 0., 0., 1. / 4096., 0., 0., 1. / 4096., 0.],
            neutral: [1.; 3],
            camera_to_linear: identity.0,
            selected_from_base: identity.0,
            response: prepare_photographic(metadata, settings)?,
        });
    }
    let prepared = prepare_with_white_balance(metadata, &settings.white_balance, statistics)?;
    let matrix = |color: &Color| {
        let p = &color.transform.params;
        Matrix(std::array::from_fn(|i| {
            f64::from(p.matrix[i / 3][i % 3]) / f64::from(1u32 << p.source[3])
        }))
    };
    let (base, selected) = if capture_iso(metadata)? >= RANGE_RECONSTRUCTION_ISO {
        (
            Matrix(super::super::range::color_matrix(
                metadata,
                &prepared.color,
                None,
            )?),
            Matrix(super::super::range::color_matrix(
                metadata,
                &prepared.color,
                Some(&settings.color_mode),
            )?),
        )
    } else {
        let base = prepare_unselected_color(metadata, &prepared.color)?;
        let selected = prepare_color(metadata, &prepared.color, &settings.color_mode)?;
        (matrix(&base), matrix(&selected))
    };
    // Undo the calibrated layer gains in the stored coordinates. The inverse
    // effective matrix preserves their camera-like WB controls after color.
    // Nonlinear layer corrections remain baked, as in the technical recipe.
    let unbalance = base
        .inverse()?
        .then(Matrix::diagonal(prepared.final_gain.map(|g| 1. / g)));
    let white = unbalance.apply([1.; 3]);
    let maximum = white.into_iter().fold(0., f64::max);
    if white.iter().any(|v| !v.is_finite() || *v <= 0.) || maximum <= 0. {
        return Err("invalid Classic DNG camera white".into());
    }
    Ok(SignedAppearance {
        mapping: unbalance.gain(1. / (4096. * maximum)).0,
        neutral: white.map(|v| v / maximum),
        camera_to_linear: unbalance.inverse()?.gain(maximum).0,
        // This fits the matrix effect of mode selection. Changes to the
        // nonlinear corrections and reconstruction cannot be deferred exactly.
        selected_from_base: base.inverse()?.then(selected).0,
        response: prepare_photographic(metadata, settings)?,
    })
}
