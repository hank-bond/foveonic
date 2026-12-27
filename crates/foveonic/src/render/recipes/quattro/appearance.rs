//! Prepares supported color-mode responses from exposure and tone controls.

use super::controls::validate_exposure;
use crate::{
    nodes::finish::{code_response, tone},
    recipe::{Key, Shared},
    render::{recipes::linear_edits, Engine, Keep},
    source::{Metadata, Result},
};
use std::sync::Arc;

// These profiles are the reference implementation's ordinary color responses.
// Its lattice is sampled at quarter-code resolution, with a control every fifty
// samples. Preserve the discrete join and Float32 interpolation boundaries.
pub(super) const LINEAR_CODE_WHITE: u32 = 16384;
const SATURATION_CODE: usize = LINEAR_CODE_WHITE as usize;
const CONTROL_SPACING: usize = 50;
/// Curve positions evaluated together so the compiler can use vector lanes.
const CURVE_LANES: usize = 8;
/// Quarter-grid positions between exact curve evaluations. The smoothing curve
/// has one control point per 200 codes. Short color curves need closer
/// samples to stay within `SAMPLED_TOLERANCE` near the shoulder.
const CURVE_STRIDE: usize = 8;
const SHORT_CURVE_STRIDE: usize = 4;
const SHORT_CURVE_ABOVE_EV: f64 = 2.;
/// The steeper neutral response shared by every monochrome table.
const MONOCHROME_PROFILE: Profile = Profile {
    start: -1.17,
    end: 1.55,
    first_slope: 3.25,
    second_slope: 2.46,
    join: 0.1,
};
const PROFILE_GAMMA: f64 = 2.222_222_222_222_222_3;
pub(super) const MODES: [&str; 10] = [
    "Standard",
    "Vivid",
    "Neutral",
    "Portrait",
    "Landscape",
    "FCBlue",
    "FCYellow",
    "Cinema",
    "ForestGreen",
    "SunsetRed",
];

#[derive(Clone, Copy)]
struct Profile {
    start: f64,
    end: f64,
    first_slope: f64,
    second_slope: f64,
    join: f64,
}

fn profile(mode: &str) -> Result<Profile> {
    let (start, end, first_slope, second_slope, join) = match mode {
        "Standard" => (-1.19, 2.85, 3., 1.55, 0.078),
        "Vivid" => (-1.2, 2.85, 3.55, 1.6, 0.07),
        "Neutral" => (-1.19, 2.85, 2.8, 1.56, 0.08),
        "Portrait" => (-1.05, 2.65, 3.1, 1.97, 0.03),
        "Cinema" => (-1.2, 2.85, 3.5, 1.9, 0.07),
        "Landscape" | "FCBlue" | "FCYellow" | "ForestGreen" | "SunsetRed" => {
            (-1.17, 2.85, 3., 1.4, 0.1)
        }
        _ => return Err(format!("unsupported Quattro color mode {mode}").into()),
    };
    Ok(Profile {
        start,
        end,
        first_slope,
        second_slope,
        join,
    })
}

fn validate_response(exposure: f64, controls: tone::Controls) -> Result<()> {
    validate_exposure(exposure)?;
    if [controls.contrast, controls.shadows, controls.highlights]
        .iter()
        .any(|value| !value.is_finite())
    {
        return Err("Quattro response requires finite controls".into());
    }
    Ok(())
}

pub(super) fn prepare(
    metadata: &Metadata,
    mode: &str,
    exposure: f64,
    mut controls: tone::Controls,
) -> Result<code_response::Prepared> {
    validate_response(exposure, controls)?;
    if let Some(key) = metadata
        .lists
        .get("ColorModeContrastCompensations")
        .and_then(|list| list.get(mode))
    {
        controls.contrast += metadata.scalar(key)?;
    }
    // The curve already removes sRGB encoding. Generic finishing supplies
    // destination primaries and transfer once.
    let response: Vec<f32> = tone_table(profile(mode)?, exposure, controls)
        .into_iter()
        .map(|value| f32::from(value) / 65536.)
        .collect();
    code_response::Prepared::new(response.repeat(3).into())
}

/// The response for these controls from the engine's preparation cache. No color
/// mode selects the monochrome response.
pub(super) fn response(
    engine: &Engine,
    metadata: &Arc<Metadata>,
    mode: Option<&str>,
    exposure: f64,
    controls: tone::Controls,
) -> Result<Arc<code_response::Prepared>> {
    let key = response_key(mode, exposure, controls);
    engine.prepared(metadata, key, Keep::Recent, || match mode {
        Some(mode) => prepare(metadata, mode, exposure, controls),
        None => prepare_monochrome(exposure, controls),
    })
}

/// The Adaptive basis: the response's middle channel without exposure or tone
/// edits, sampled for each linear code. It is kept for the photograph.
pub(super) fn adaptive_basis(
    engine: &Engine,
    metadata: &Arc<Metadata>,
    mode: Option<&str>,
) -> Result<Shared<f32>> {
    let controls = tone::Controls::default();
    let key = response_key(mode, 0., controls);
    let curve: Arc<Shared<f32>> = engine.prepared(metadata, key, Keep::ForPhoto, || {
        let response = match mode {
            Some(mode) => prepare(metadata, mode, 0., controls)?,
            None => prepare_monochrome(0., controls)?,
        };
        Ok(linear_edits::response_curve(|code| response.evaluate_codes([code; 3])[1]).into())
    })?;
    Ok((*curve).clone())
}

/// Everything `prepare` and `prepare_monochrome` read besides the metadata.
fn response_key(mode: Option<&str>, exposure: f64, controls: tone::Controls) -> Key {
    Key::pod(&[controls.contrast, controls.shadows, controls.highlights])
        .with(&exposure)
        .with(&u32::from(mode.is_some()))
        .slice(mode.unwrap_or_default().as_bytes())
}

fn tone_table(profile: Profile, exposure: f64, controls: tone::Controls) -> Vec<u16> {
    curve_table(profile, exposure, controls, false)
}

/// Monochrome uses the same sampled lattice with a steeper neutral response.
pub(super) fn prepare_monochrome(
    exposure: f64,
    controls: tone::Controls,
) -> Result<code_response::Prepared> {
    validate_response(exposure, controls)?;
    let profile = MONOCHROME_PROFILE;
    let response: Vec<f32> = curve_table(profile, exposure, controls, true)
        .into_iter()
        .map(|value| f32::from(value) / 65536.)
        .collect();
    code_response::Prepared::new(response.repeat(3).into())
}

fn curve_table(
    profile: Profile,
    exposure: f64,
    controls: tone::Controls,
    monochrome: bool,
) -> Vec<u16> {
    let stride = if !monochrome && exposure > SHORT_CURVE_ABOVE_EV {
        SHORT_CURVE_STRIDE
    } else {
        CURVE_STRIDE
    };
    curve_table_sampled(profile, exposure, controls, monochrome, stride)
}

/// `stride` 1 evaluates the smoothing curve at every quarter-grid position.
fn curve_table_sampled(
    profile: Profile,
    exposure: f64,
    controls: tone::Controls,
    monochrome: bool,
    stride: usize,
) -> Vec<u16> {
    // Exposure changes the input extent of the response. Its upper bound also
    // bounds the size of the reference's smoothing lattice.
    let saturation = (-exposure).exp2() * SATURATION_CODE as f64;
    // Monochrome retains the original code domain when positive exposure moves
    // saturation below it, so the shoulder continues above nominal saturation.
    let domain = if monochrome {
        saturation.max(SATURATION_CODE as f64)
    } else {
        saturation
    };
    let scale = domain as usize;
    let contrast = (controls.contrast.clamp(-2., 2.) * 0.5).exp2();
    let start = if monochrome {
        profile.start
    } else {
        profile.start * ((-controls.shadows).clamp(-2., 2.) / 8.).exp2()
    };
    let end = if monochrome {
        profile.end
    } else {
        profile.end * (controls.highlights.clamp(-2., 2.) / 8.).exp2()
    };
    let gamma = if monochrome { 2.4 } else { PROFILE_GAMMA };
    let increment = 1. / saturation;
    let logistic = |coordinate: f64, slope: f64| {
        let position = (end - start).mul_add(coordinate.powf(1. / gamma), start);
        1. / (1. + (-slope * position).exp())
    };
    let mut coordinate = 0.;
    let mut basic = Vec::with_capacity(scale + 1);
    loop {
        basic.push(logistic(coordinate, profile.first_slope * contrast) as f32);
        coordinate += increment;
        if coordinate >= profile.join {
            break;
        }
    }
    let offset = logistic(coordinate, profile.first_slope * contrast)
        - logistic(coordinate, profile.second_slope * contrast);
    while basic.len() <= scale {
        basic.push((offset + logistic(coordinate, profile.second_slope * contrast)) as f32);
        coordinate += increment;
    }
    if monochrome {
        let shadows = (-controls.shadows).clamp(-2., 2.);
        let highlights = controls.highlights.clamp(-2., 2.);
        if shadows != 0. {
            let threshold = basic[scale] * 0.25;
            let end = basic.iter().position(|v| *v >= threshold).unwrap_or(scale);
            let base = basic[0];
            let span = basic[end] - base;
            let power = (2. * shadows).exp2() as f32;
            for value in &mut basic[..end] {
                *value = ((*value - base) / span).powf(power).mul_add(span, base);
            }
        }
        if highlights != 0. {
            let peak = basic[scale];
            let threshold = peak * 0.75;
            let begin = basic.iter().rposition(|v| *v <= threshold).unwrap_or(0);
            let base = basic[begin];
            let span = peak - base;
            let control = if highlights < 0. {
                highlights * 0.25
            } else {
                highlights
            };
            let power = (-2. * control).exp2() as f32;
            for value in &mut basic[begin..] {
                *value = ((*value - base) / span).powf(power).mul_add(span, base);
            }
        }
    }
    let quarter: Vec<f32> = basic.into_iter().step_by(4).collect();
    let mut controls: Vec<f32> = quarter.iter().step_by(CONTROL_SPACING).copied().collect();
    controls.push(*quarter.last().unwrap());
    let count = scale / 4 + 1;
    let t_scale = 1. / (domain * 0.25) as f32;
    let mut knots: Vec<usize> = (0..count).step_by(stride).collect();
    if knots.last() != Some(&(count - 1)) {
        knots.push(count - 1);
    }
    let values = evaluate_knots(&knots, count, t_scale, &controls);
    // Hermite segments keep every knot exact; secant tangents need no solve.
    let slope = |a: usize, b: usize| (values[b] - values[a]) / (knots[b] - knots[a]) as f32;
    let mut smoothed = Vec::with_capacity(count);
    for k in 0..knots.len() - 1 {
        let span = knots[k + 1] - knots[k];
        let width = span as f32;
        let start = slope(k.saturating_sub(1), k + 1) * width;
        let end = slope(k, (k + 2).min(knots.len() - 1)) * width;
        for offset in 0..span {
            let x = offset as f32 / width;
            let (x2, x3) = (x * x, x * x * x);
            smoothed.push(
                (2. * x3 - 3. * x2 + 1.) * values[k]
                    + (x3 - 2. * x2 + x) * start
                    + (3. * x2 - 2. * x3) * values[k + 1]
                    + (x3 - x2) * end,
            );
        }
    }
    smoothed.push(*values.last().unwrap());
    let mut expanded = Vec::with_capacity(scale + 1);
    expanded.push(smoothed[0]);
    for pair in smoothed.windows(2) {
        let [left, right] = [pair[0], pair[1]];
        let step = (right - left) * 0.25;
        expanded.extend([left + step, left + step * 2., left + step * 3., right]);
    }
    // The reference repeats the final quarter-grid sample across the remainder.
    expanded.resize(scale + 1, *expanded.last().unwrap());
    let low = f64::from(expanded[0]);
    let range = f64::from(expanded[scale]) - low;
    let response_scale = if monochrome {
        saturation / ((f64::from(expanded[saturation as usize]) - low) / range)
    } else {
        saturation
    };
    let curve: Vec<f32> = expanded
        .into_iter()
        .map(|value| {
            let encoded = (f64::from(value) - low) / range;
            let linear = if encoded < 0.04045 {
                encoded / 12.92
            } else {
                ((encoded + 0.055) / 1.055).powf(2.4)
            };
            (response_scale * linear) as f32
        })
        .collect();
    let mut tone: Vec<u16> = curve[..scale]
        .iter()
        .map(|&v| (65535. / f64::from(curve[scale]) * f64::from(v) + 0.5).clamp(0., 65535.) as u16)
        .collect();
    tone.resize(65536, *tone.last().unwrap());
    tone
}

/// Evaluates the smoothing curve at each knot. Without the FMA instruction
/// every `mul_add` is a call to the C library, which also stops the lanes
/// from sharing vector instructions; baseline x86-64 builds lack it.
fn evaluate_knots(knots: &[usize], count: usize, t_scale: f32, controls: &[f32]) -> Vec<f32> {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: the processor supports FMA.
        return unsafe { evaluate_knots_with_fma(knots, count, t_scale, controls) };
    }
    evaluate_knots_body(knots, count, t_scale, controls)
}

/// A fused multiply-add rounds once with or without the instruction, so both
/// paths give the same bits.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "fma")]
fn evaluate_knots_with_fma(
    knots: &[usize],
    count: usize,
    t_scale: f32,
    controls: &[f32],
) -> Vec<f32> {
    evaluate_knots_body(knots, count, t_scale, controls)
}

/// Always inlined, so the FMA copy compiles this body with the instruction.
#[inline(always)]
fn evaluate_knots_body(knots: &[usize], count: usize, t_scale: f32, controls: &[f32]) -> Vec<f32> {
    let mut values = Vec::with_capacity(knots.len().next_multiple_of(CURVE_LANES));
    let mut scratch = vec![[0_f32; CURVE_LANES]; controls.len()];
    // Each lane evaluates one knot with the same operations in the same order,
    // so a knot matches a one-at-a-time evaluation exactly.
    for batch in knots.chunks(CURVE_LANES) {
        let t: [f32; CURVE_LANES] = std::array::from_fn(|lane| {
            t_scale * batch.get(lane).copied().unwrap_or(count - 1) as f32
        });
        let remaining = t.map(|t| 1. - t);
        for (lanes, &control) in scratch.iter_mut().zip(controls) {
            *lanes = [control; CURVE_LANES];
        }
        for length in (1..scratch.len()).rev() {
            for j in 0..length {
                let next = scratch[j + 1];
                for lane in 0..CURVE_LANES {
                    // ARM64 rounds the right product before fusing the left.
                    scratch[j][lane] =
                        remaining[lane].mul_add(scratch[j][lane], t[lane] * next[lane]);
                }
            }
        }
        values.extend_from_slice(&scratch[0][..batch.len()]);
    }
    values
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    #[ignore = "gpu originals"]
    fn warm_edits_reuse_photo_preparation_and_one_adaptive_basis() {
        use crate::render::{BaseResponse, PhotographicMethod, RenderRequest, Scale};
        let source =
            crate::source::Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
        let metadata = &source.metadata;
        let engine = Engine::test_executor();
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.parameters.working_scale = Scale::new(4).unwrap();
        settings.recipe.photographic.tone_method = PhotographicMethod::Universal;
        settings.recipe.photographic.base_response = BaseResponse::Natural;
        assert!(settings.adaptive_tone_active());
        let render = |settings: &RenderRequest| {
            engine
                .render(&source, settings, &mut crate::profile::Profile::default())
                .unwrap();
        };
        render(&settings);
        let bytes = engine.cached_preparation_bytes();
        render(&settings);
        assert_eq!(engine.cached_preparation_bytes(), bytes);
        settings.recipe.exposure = 0.5;
        render(&settings);
        fn stored<T>(what: &str) -> Result<T> {
            panic!("{what} was not kept")
        }
        let key = response_key(Some("Standard"), 0., Default::default());
        let basis: Arc<Shared<f32>> = engine
            .prepared(metadata, key.clone(), Keep::ForPhoto, || {
                stored("the basis")
            })
            .unwrap();
        assert_eq!(basis.len(), 65536);
        // The unedited response is an ordinary recent entry beside it.
        engine
            .prepared::<code_response::Prepared>(metadata, key, Keep::Recent, || {
                stored("the unedited response")
            })
            .unwrap();
        engine
            .prepared::<Option<crate::nodes::sensor::column_gain::Prepared>>(
                metadata,
                Key::default(),
                Keep::ForPhoto,
                || stored("the column gain"),
            )
            .unwrap();
    }

    #[test]
    fn response_keys_separate_every_input_the_tables_read() {
        let base = response_key(Some("Standard"), 0., Default::default());
        assert_eq!(base, response_key(Some("Standard"), 0., Default::default()));
        // The recipe passes exposure through `f64::from(f32)`. Zero must meet
        // the Adaptive basis, which asks with a literal zero.
        assert_eq!(
            base,
            response_key(Some("Standard"), f64::from(0_f32), Default::default())
        );
        let contrast = tone::Controls {
            contrast: 0.2,
            ..Default::default()
        };
        let shadows = tone::Controls {
            shadows: 0.2,
            ..Default::default()
        };
        let highlights = tone::Controls {
            highlights: 0.2,
            ..Default::default()
        };
        let others = [
            response_key(Some("Standard"), 0.5, Default::default()),
            response_key(Some("Vivid"), 0., Default::default()),
            response_key(Some(""), 0., Default::default()),
            response_key(None, 0., Default::default()),
            response_key(Some("Standard"), 0., contrast),
            response_key(Some("Standard"), 0., shadows),
            response_key(Some("Standard"), 0., highlights),
        ];
        for (index, key) in others.iter().enumerate() {
            assert_ne!(*key, base, "key {index}");
            for later in &others[index + 1..] {
                assert_ne!(key, later, "key {index}");
            }
        }
    }

    /// Sampling the smoothing curve may move a table entry by this many codes
    /// of 65,535. The largest measured differences sit on the shoulder near
    /// white, where every entry is normalized by the final curve sample.
    const SAMPLED_TOLERANCE: u16 = 6;
    fn exact_table(profile: Profile, exposure: f64, controls: tone::Controls) -> Vec<u16> {
        curve_table_sampled(profile, exposure, controls, false, 1)
    }
    /// The largest difference between sampled and exact tables over the cases.
    fn sampled_error(exposures: &[f64], tones: &[f64]) -> u16 {
        let profiles = MODES
            .iter()
            .filter_map(|mode| profile(mode).ok().map(|p| (p, false)))
            .chain([(MONOCHROME_PROFILE, true)]);
        let mut worst = 0;
        for (profile, monochrome) in profiles {
            for &exposure in exposures {
                for &contrast in tones {
                    for &shadows in tones {
                        let controls = tone::Controls {
                            contrast,
                            shadows,
                            highlights: -shadows,
                        };
                        let exact = curve_table_sampled(profile, exposure, controls, monochrome, 1);
                        let sampled = curve_table(profile, exposure, controls, monochrome);
                        // Hermite segments can overshoot. Where the exact response does
                        // not fall, rounding a nearly flat shoulder may still dip one code.
                        for (e, s) in exact.windows(2).zip(sampled.windows(2)) {
                            assert!(
                                e[1] < e[0] || s[0].saturating_sub(s[1]) <= 1,
                                "sampled curve folds back"
                            );
                        }
                        let difference = exact.iter().zip(&sampled).map(|(a, b)| a.abs_diff(*b));
                        worst = worst.max(difference.max().unwrap_or(0));
                    }
                }
            }
        }
        worst
    }

    #[test]
    fn sampled_curve_stays_within_tolerance_at_moderate_exposure() {
        let worst = sampled_error(&[0., 1.], &[-1.5, 0.5]);
        assert!(
            worst <= SAMPLED_TOLERANCE,
            "largest difference {worst} codes"
        );
    }

    #[test]
    #[ignore = "slow"]
    fn sampled_curve_stays_within_tolerance_across_controls() {
        let worst = sampled_error(
            &[-2., -1.75, -1.3, 0., 0.7, 2., 3., 3.5, 4.],
            &[-2., -0.5, 0., 0.5, 2.],
        );
        assert!(
            worst <= SAMPLED_TOLERANCE,
            "largest difference {worst} codes"
        );
    }

    #[test]
    #[ignore = "slow"]
    fn both_responses_cover_the_exposure_limits() {
        let metadata = Metadata::synthetic(
            crate::source::ProcessingFamily::Quattro,
            [1, 1],
            Default::default(),
        );
        for ev in [-4., 4.] {
            let controls = tone::Controls::default();
            let color = prepare(&metadata, "Standard", ev, controls).unwrap();
            let mono = prepare_monochrome(ev, controls).unwrap();
            for (response, profile, monochrome) in [
                (color, profile("Standard").unwrap(), false),
                (mono, MONOCHROME_PROFILE, true),
            ] {
                let exact = curve_table_sampled(profile, ev, controls, monochrome, 1);
                for (code, expected) in exact.into_iter().enumerate() {
                    let actual = response.evaluate([code as u16; 3])[0] * 65536.;
                    assert!(
                        (actual as u16).abs_diff(expected) <= SAMPLED_TOLERANCE,
                        "EV {ev}, monochrome {monochrome}, code {code}"
                    );
                }
            }
        }
    }

    #[test]
    fn color_profiles_match_native_samples() {
        let positions = [0, 100, 1000, 4095, 8192, 16383, 32767, 65535];
        for (mode, expected) in [
            ("Vivid", [0, 205, 9292, 42642, 58615, 65535, 65535, 65535]),
            ("Neutral", [0, 278, 9654, 42256, 58272, 65535, 65535, 65535]),
            (
                "Portrait",
                [0, 351, 9984, 44549, 60164, 65535, 65535, 65535],
            ),
            (
                "Landscape",
                [0, 253, 9313, 41829, 57240, 65534, 65534, 65534],
            ),
            ("FCBlue", [0, 253, 9313, 41829, 57240, 65534, 65534, 65534]),
            (
                "FCYellow",
                [0, 253, 9313, 41829, 57240, 65534, 65534, 65534],
            ),
            (
                "ForestGreen",
                [0, 253, 9313, 41829, 57240, 65534, 65534, 65534],
            ),
            (
                "SunsetRed",
                [0, 253, 9313, 41829, 57240, 65534, 65534, 65534],
            ),
            ("Cinema", [0, 209, 9410, 46421, 60992, 65535, 65535, 65535]),
        ] {
            let table = exact_table(profile(mode).unwrap(), 0., tone::Controls::default());
            assert_eq!(positions.map(|index| table[index]), expected);
        }
        assert!(profile("Monochrome").is_err());
    }

    #[test]
    fn exposure_and_tone_controls_match_native_samples() {
        // Independent native Standard tables at the eight source-code positions.
        let positions = [0, 100, 1000, 4095, 8192, 16383, 32767, 65535];
        for (exposure, controls, expected) in [
            (
                0.,
                tone::Controls::default(),
                [0, 257, 9628, 42278, 58228, 65535, 65535, 65535],
            ),
            (
                0.3,
                tone::Controls::default(),
                [0, 322, 13060, 47734, 61394, 65535, 65535, 65535],
            ),
            (
                -0.3,
                tone::Controls::default(),
                [0, 212, 6895, 36868, 54318, 64214, 65535, 65535],
            ),
            (
                0.,
                tone::Controls {
                    shadows: 1.,
                    ..Default::default()
                },
                [0, 316, 11369, 43794, 58659, 65535, 65535, 65535],
            ),
            (
                0.,
                tone::Controls {
                    contrast: 1.,
                    ..Default::default()
                },
                [0, 151, 9081, 50578, 62753, 65535, 65535, 65535],
            ),
            (
                0.7,
                tone::Controls {
                    shadows: -0.6,
                    contrast: 0.8,
                    highlights: -0.3,
                },
                [0, 259, 17166, 58209, 64997, 65535, 65535, 65535],
            ),
        ] {
            let table = exact_table(profile("Standard").unwrap(), exposure, controls);
            assert_eq!(positions.map(|index| table[index]), expected);
        }
    }
}
