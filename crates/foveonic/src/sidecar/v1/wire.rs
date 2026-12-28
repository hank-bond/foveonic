//! Freezes version 1 field names, types and nested defaults before any choices move.

use crate::source::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Deserialize)]
struct Sidecar {
    format: String,
    version: u32,
    settings: Settings,
}

// Keep Serde's duplicate-field errors, including inside arrays and retired
// groups. A map of JSON values would silently take the last occurrence.
macro_rules! group {
    ($name:ident { $($key:ident : $ty:ty = $default:expr),+ $(,)? }) => {
        #[derive(Deserialize, Serialize)]
        #[serde(default)]
        struct $name { $($key: $ty),+ }
        impl Default for $name {
            fn default() -> Self {
                Self { $($key: $default),+ }
            }
        }
    };
}

group!(Settings {
    crop: Crop = Default::default(),
    rotation: Rotation = Default::default(),
    dehaze: Dehaze = Default::default(),
    rendering: String = "color".into(),
    monochrome: Monochrome = Default::default(),
    monochrome_smoothness: Option<f64> = None,
    white_balance: String = String::new(),
    white_balance_bias: Bias = Default::default(),
    color_mode: String = String::new(),
    exposure: f64 = 0.,
    exposure_auto: bool = false,
    exposure_auto_compensation: String = "both".into(),
    tone_enabled: bool = true,
    saturation_enabled: bool = true,
    corrections_enabled: bool = true,
    prevent_color_clipping: bool = true,
    color_editor_enabled: bool = true,
    sharpening_enabled: bool = true,
    tone: Tone = Default::default(),
    tonal_ranges: Ranges = Default::default(),
    saturation: f64 = 1.,
    photographic: Photographic = Default::default(),
    color_dq_gain: Option<f32> = None,
    repair: Option<Repair> = Some(Repair::Camera),
    despeckle: bool = true,
    merrill_speckles: Speckles = Default::default(),
    neutralize_shadows: Shadows = Default::default(),
    highlight_restoration: bool = true,
    highlight_amount: Option<f64> = None,
    highlight_threshold_ev: Option<f64> = None,
    highlight_mode: String = "classic".into(),
    color_field: ColorField = Default::default(),
    row_correction: bool = true,
    merrill_noise_method: String = "reference".into(),
    merrill_banding: Banding = Default::default(),
    reconstruction: Option<Reconstruction> = None,
    sharpen_amount: Option<f32> = None,
});

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Repair {
    Camera,
    Manual(u32),
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Aspect {
    Unconstrained,
    Original,
    Ratio([f64; 2]),
}
group!(Crop {
    bounds: [f64; 4] = [0., 0., 1., 1.],
    aspect: Aspect = Aspect::Original,
    flipped: bool = false,
});
group!(Rotation {
    turns: u8 = 0,
    degrees: f64 = 0.
});
group!(Dehaze { amount: f64 = 0., shadow: Option<[f64; 3]> = Some([0.5; 3]) });
group!(Bias { neutral: Option<[f64; 3]> = None, warmth: f64 = 0., tint: f64 = 0. });
group!(Tone {
    contrast: f64 = 0.,
    shadows: f64 = 0.,
    highlights: f64 = 0.
});
group!(Ranges {
    blacks: f64 = 0.,
    shadows: f64 = 0.,
    highlights: f64 = 0.,
    whites: f64 = 0.
});
group!(ColorField {
    selectivity: f64 = 0.,
    approach: String = "faithful".into()
});
group!(Photographic {
    tone_method: String = "reference".into(),
    base_response: String = "camera".into(),
    saturation_method: String = "reference".into(),
    perceptual: Perceptual = Default::default(),
    brightness: f64 = 0.,
    color_editor: ColorEditor = Default::default(),
    local_contrast: f64 = 0.,
    sharpening: Sharpening = Default::default(),
});
group!(Perceptual {
    saturation: f64 = 0.,
    contrast: f64 = 0.,
    bands: [PerceptualBand; 3] = Default::default(),
});
group!(PerceptualBand {
    saturation: f64 = 0.
});
group!(ColorEditor {
    bands: [Adjustment; 8] = Default::default(),
    master: Adjustment = Default::default(),
    advanced: Vec<ColorRange> = Vec::new(),
});
group!(Adjustment {
    hue: f64 = 0.,
    saturation: f64 = 0.,
    lightness: f64 = 0.
});
group!(ColorRange {
    name: String = String::new(),
    enabled: bool = true,
    hue: f64 = 240.,
    width: f64 = 40.,
    saturation: [f64; 2] = [0., 1.],
    smoothness: f64 = 0.2,
    adjustment: Adjustment = Default::default(),
});
group!(Sharpening {
    method: String = "reference".into(),
    amount: f64 = 0.,
    radius: f64 = 0.8,
    threshold: f64 = 0.01,
    halo_suppression: f64 = 0.5,
});
group!(Speckles {
    method: String = "reference".into(),
    threshold: f64 = 1.,
    size: u32 = 3
});
group!(Shadows {
    strength: f64 = 0.,
    shadow_ev: f64 = -4.,
    color_tolerance: f64 = 0.25,
    hue_width: f64 = 35.,
});
group!(Banding {
    enabled: bool = true,
    method: String = "reference".into(),
    rows: Axis = Default::default(),
    columns: Axis = Default::default(),
});
#[derive(Deserialize, Serialize)]
struct Band {
    size: u32,
    strength: f64,
}
group!(Axis {
    bands: [Band; 2] = [
        Band {
            size: 27,
            strength: 1.
        },
        Band {
            size: 119,
            strength: 0.
        }
    ],
});
group!(Reconstruction {
    noise_enabled: bool = true,
    detail_enabled: bool = true,
    chroma: u32 = 2,
    luminance: u32 = 2,
    banding: u32 = 2,
    detail: f64 = 1.,
    texture: Texture = Default::default(),
});
group!(Monochrome {
    mix: [f64; 3] = [1. / 3.; 3],
    noise: u32 = 2,
    banding: u32 = 2,
    detail_enabled: bool = true,
    texture: Texture = Default::default(),
});
group!(Texture {
    fine: f32 = 1.,
    coarse: f32 = 1.,
    fine_size: f32 = 1.,
    coarse_size: f32 = 1.
});

impl Texture {
    fn validate(&self) -> Result<()> {
        if [self.fine, self.coarse]
            .iter()
            .any(|v| !(0. ..=3.).contains(v))
            || [self.fine_size, self.coarse_size]
                .iter()
                .any(|v| !(0.5..=2.).contains(v))
        {
            return Err("invalid version 1 texture amount or size".into());
        }
        Ok(())
    }
}

pub(super) fn default_reconstruction() -> Value {
    serde_json::json!(Reconstruction::default())
}

pub(super) fn read(bytes: &[u8]) -> Result<Value> {
    let Sidecar {
        format,
        version,
        settings,
    } = serde_json::from_slice(bytes)?;
    if format != "foveonic-editing" || version != 1 {
        return Err("expected a version 1 editing sidecar".into());
    }
    // The next format validates retained values. Check the ones that can
    // disappear or change before we discard the inactive restoration.
    if matches!(settings.repair, Some(Repair::Manual(value)) if value > 15) {
        return Err("repair badness must be in 0..15".into());
    }
    if settings
        .color_dq_gain
        .is_some_and(|gain| !gain.is_finite() || gain < 0.)
    {
        return Err("ColorDQ gain must be finite and nonnegative".into());
    }
    if settings
        .sharpen_amount
        .is_some_and(|amount| !amount.is_finite())
    {
        return Err("sharpening must be finite".into());
    }
    settings.monochrome.texture.validate()?;
    if let Some(group) = &settings.reconstruction {
        group.texture.validate()?;
    }
    Ok(serde_json::to_value(settings)?)
}
