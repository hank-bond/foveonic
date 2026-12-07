//! Reads a destination display ICC profile and samples its conversion from the window's composition into a 3D LUT.

use foveonic::source::Result;
use half::f16;

/// Grid points along each axis of the LUT.
pub const LUT_SIZE: usize = 33;

/// The sRGB transfer function as an ICC parametric curve (type 4): gamma,
/// a, b, c, d.
const SRGB_CURVE: [f32; 5] = [2.4, 1. / 1.055, 0.055 / 1.055, 1. / 12.92, 0.04045];

/// A display profile the window converts to, with its LUT.
pub struct Profile {
    pub description: String,
    /// Device RGBA by grid point, red fastest and blue slowest. The grid spans
    /// Rec. 2020 primaries with the sRGB transfer function, so a linear
    /// composition color is converted to that encoding, then looked up.
    pub lut: Vec<[f16; 4]>,
}

impl std::fmt::Debug for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Profile")
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

impl Profile {
    pub fn from_icc(bytes: &[u8]) -> Result<Self> {
        let destination = moxcms::ColorProfile::new_from_slice(bytes)
            .map_err(|error| format!("unreadable display profile: {error:?}"))?;
        if destination.color_space != moxcms::DataColorSpace::Rgb {
            return Err("the display profile is not an RGB profile".into());
        }
        let mut source = moxcms::ColorProfile::new_bt2020();
        let curve = moxcms::ToneReprCurve::Parametric(SRGB_CURVE.to_vec());
        source.red_trc = Some(curve.clone());
        source.green_trc = Some(curve.clone());
        source.blue_trc = Some(curve);
        source.cicp = None;
        // The profile's calibration curves (`vcgt`) are not applied. The
        // system loads them into the graphics card's gamma ramp.
        let transform = source
            .create_transform_f32(
                moxcms::Layout::Rgb,
                &destination,
                moxcms::Layout::Rgb,
                moxcms::TransformOptions {
                    rendering_intent: moxcms::RenderingIntent::RelativeColorimetric,
                    prefer_fixed_point: false,
                    ..Default::default()
                },
            )
            .map_err(|error| format!("display profile has no usable transform: {error:?}"))?;
        let step = 1. / (LUT_SIZE - 1) as f32;
        let grid: Vec<f32> = (0..LUT_SIZE.pow(3))
            .flat_map(|index| {
                let axis = |stride: usize| (index / stride % LUT_SIZE) as f32 * step;
                [axis(1), axis(LUT_SIZE), axis(LUT_SIZE * LUT_SIZE)]
            })
            .collect();
        let mut device = vec![0.; grid.len()];
        transform
            .transform(&grid, &mut device)
            .map_err(|error| format!("display profile conversion failed: {error:?}"))?;
        let lut = device
            .as_chunks::<3>()
            .0
            .iter()
            .map(|[r, g, b]| [*r, *g, *b, 1.].map(f16::from_f32))
            .collect();
        Ok(Self {
            description: destination
                .description
                .as_ref()
                .map(text)
                .unwrap_or_default(),
            lut,
        })
    }
}

fn text(text: &moxcms::ProfileText) -> String {
    match text {
        moxcms::ProfileText::PlainString(value) => value.clone(),
        moxcms::ProfileText::Localizable(values) => {
            values.first().map(|v| v.value.clone()).unwrap_or_default()
        }
        moxcms::ProfileText::Description(value) => value.ascii_string.clone(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Adobe RGB (1998), a matrix-shaper profile wider than sRGB with a pure
    /// 563/256 gamma.
    pub(crate) fn adobe_rgb() -> Vec<u8> {
        moxcms::ColorProfile::new_adobe_rgb().encode().unwrap()
    }
    pub(crate) const ADOBE_GAMMA: f32 = 563. / 256.;

    pub(crate) fn srgb_decode(value: f32) -> f32 {
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }

    fn at(profile: &Profile, [r, g, b]: [usize; 3]) -> [f32; 3] {
        let texel = profile.lut[r + g * LUT_SIZE + b * LUT_SIZE * LUT_SIZE];
        [texel[0], texel[1], texel[2]].map(f16::to_f32)
    }

    #[test]
    fn the_neutral_ramp_keeps_neutral_and_follows_the_destination_curve() {
        let profile = Profile::from_icc(&adobe_rgb()).unwrap();
        for i in 0..LUT_SIZE {
            let encoded = i as f32 / (LUT_SIZE - 1) as f32;
            let expected = srgb_decode(encoded).powf(1. / ADOBE_GAMMA);
            for channel in at(&profile, [i, i, i]) {
                assert!(
                    (channel - expected).abs() < 2e-3,
                    "grey {encoded}: {channel} against {expected}"
                );
            }
        }
    }

    /// Trilinear lookup, as the final pass's sampler does it.
    fn lookup(profile: &Profile, coordinate: [f32; 3]) -> [f32; 3] {
        let scaled = coordinate.map(|c| c.clamp(0., 1.) * (LUT_SIZE - 1) as f32);
        let low = scaled.map(|s| (s.floor() as usize).min(LUT_SIZE - 2));
        let weight: [f32; 3] = std::array::from_fn(|axis| scaled[axis] - low[axis] as f32);
        let mut result = [0.; 3];
        for corner in 0..8 {
            let offset: [usize; 3] = std::array::from_fn(|axis| corner >> axis & 1);
            let share: f32 = (0..3)
                .map(|axis| {
                    if offset[axis] == 1 {
                        weight[axis]
                    } else {
                        1. - weight[axis]
                    }
                })
                .product();
            let value = at(
                profile,
                std::array::from_fn(|axis| low[axis] + offset[axis]),
            );
            for (total, channel) in result.iter_mut().zip(value) {
                *total += share * channel;
            }
        }
        result
    }

    /// sRGB red, (1, 0, 0) in Rec. 709 light, expressed in Rec. 2020 (ITU-R BT.2087).
    const SRGB_RED_IN_REC2020: [f32; 3] = [0.627_404, 0.069_097, 0.016_391_6];
    /// sRGB red in Adobe RGB: linear (0.7152, 0, 0), encoded with its gamma.
    pub(crate) const SRGB_RED_IN_ADOBE: [f32; 3] = [0.8586, 0., 0.];
    /// Largest difference in linear device light that a 33-point LUT keeps
    /// for saturated colors.
    pub(crate) const LIGHT_TOLERANCE: f32 = 0.002;

    #[test]
    fn srgb_red_becomes_less_saturated_adobe_rgb_device_values() {
        let profile = Profile::from_icc(&adobe_rgb()).unwrap();
        let encoded = SRGB_RED_IN_REC2020.map(super::super::tests::encode);
        let device = lookup(&profile, encoded);
        // Compare light: trilinear steps near zero are small in light but
        // large once gamma-encoded.
        for (channel, expected) in device.iter().zip(SRGB_RED_IN_ADOBE) {
            let light = |value: f32| value.powf(ADOBE_GAMMA);
            assert!(
                (light(*channel) - light(expected)).abs() < LIGHT_TOLERANCE,
                "{device:?} against {SRGB_RED_IN_ADOBE:?}"
            );
        }
    }

    #[test]
    fn a_non_rgb_or_unreadable_profile_is_refused() {
        assert!(Profile::from_icc(b"not a profile").is_err());
        let gray = moxcms::ColorProfile::new_gray_with_gamma(2.2)
            .encode()
            .unwrap();
        assert!(Profile::from_icc(&gray).is_err());
    }
}
