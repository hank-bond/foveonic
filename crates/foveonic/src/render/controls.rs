//! Describes each editing control the command line offers: its flag, where it sits in the recipe, the values it takes and a line of help.

use super::{RepairThreshold, Settings, TiffColorSpace};
use crate::noise::TextureControls;
use crate::source::Result;
use serde_json::Value as Json;

/// One control. Flags, value checks and help are generated from these. The
/// engine's own checks run once all options are applied.
pub struct Control {
    /// The flag without its leading `--`.
    pub flag: &'static str,
    /// The field it edits, as a JSON pointer into the saved recipe, the same
    /// pointer the app's editing panels name.
    pub pointer: &'static str,
    pub value: Value,
    pub help: &'static str,
    /// Other fields it sets, as JSON values: choosing a monochrome mix selects monochrome.
    pub sets: &'static [(&'static str, &'static str)],
    /// Noise and detail values only exist when reconstruction is on, so a
    /// control that needs it first fills the family's defaults when it is off.
    pub fills_reconstruction: bool,
}

/// The values a control takes on the command line.
pub enum Value {
    /// A number in an inclusive range. An infinite end means no limit, but
    /// values must be finite.
    Number(f32, f32),
    /// A whole number in an inclusive range.
    Whole(u32, u32),
    /// A boolean field: `--flag` sets it and `--no-flag` clears it.
    Switch,
    /// A number in a range, or `auto` for the camera's own value.
    NumberOrAuto(f32, f32),
    /// One of a fixed set, as command-line spelling and saved spelling.
    Choice(&'static [(&'static str, &'static str)]),
    /// A camera preset name, checked against the photograph's camera when it opens.
    Name,
    /// A value that writes several fields or a render parameter. These are
    /// written by hand, so their checks and help are kept in line by hand.
    Combined {
        form: &'static str,
        apply: fn(&mut Settings, &str) -> Result<()>,
    },
    /// An optional part of the recipe: `--flag` turns it on, `--no-flag` off.
    Optional(fn(&mut Settings, bool, crate::noise::Controls)),
}

/// Fields the app edits that the command line does not offer, with why.
pub const NOT_OFFERED: &[(&str, &str)] = &[
    ("/crop", "framing is chosen on the photograph"),
    ("/rotation", "framing is chosen on the photograph"),
    ("/color_field/approach", "chosen by --highlight-mode"),
    ("/white_balance_bias/neutral", "picked on the photograph"),
    ("/photographic/color_editor/master", "a color-wheel editor"),
    (
        "/photographic/color_editor/bands",
        "--color-sensitivity sets each band's lightness, not its hue or saturation",
    ),
    (
        "/photographic/color_editor/advanced",
        "custom color ranges are drawn on the photograph",
    ),
    (
        "/monochrome/detail_enabled",
        "Merrill monochrome detail is not offered yet",
    ),
    (
        "/monochrome/texture",
        "Merrill monochrome detail is not offered yet",
    ),
    ("/merrill_banding/rows", "a per-axis curve editor"),
    ("/merrill_banding/columns", "a per-axis curve editor"),
    (
        "/merrill_banding/enabled",
        "turned on by --merrill-banding-method",
    ),
    ("/merrill_speckles", "a Merrill research control"),
    ("/neutralize_shadows", "a Merrill research control"),
];

const UNLIMITED: f32 = f32::INFINITY;
const METHODS: &[(&str, &str)] = &[("reference", "reference"), ("universal", "universal")];
const MONOCHROME: &[(&str, &str)] = &[("/rendering", "\"monochrome\"")];

const fn control(
    flag: &'static str,
    pointer: &'static str,
    value: Value,
    help: &'static str,
) -> Control {
    Control {
        flag,
        pointer,
        value,
        help,
        sets: &[],
        fills_reconstruction: false,
    }
}

const fn noise(
    flag: &'static str,
    pointer: &'static str,
    value: Value,
    help: &'static str,
) -> Control {
    Control {
        fills_reconstruction: true,
        ..control(flag, pointer, value, help)
    }
}

impl Control {
    /// Also set these fields, as JSON values, whenever this control is used.
    const fn also(self, sets: &'static [(&'static str, &'static str)]) -> Self {
        Self { sets, ..self }
    }
}

const DETAIL: Value = Value::Number(
    *TextureControls::AMOUNT_RANGE.start(),
    *TextureControls::AMOUNT_RANGE.end(),
);
const BOUNDARY: Value = Value::Number(
    *TextureControls::SIZE_RANGE.start(),
    *TextureControls::SIZE_RANGE.end(),
);
const AUTO_EXPOSURE_COMPENSATIONS: &[(&str, &str)] =
    &[("bracket", "bracket"), ("dial", "dial"), ("both", "both")];
const BASE_RESPONSES: &[(&str, &str)] = &[
    ("camera", "camera"),
    ("natural", "natural"),
    ("strong", "strong"),
];
const NOISE_METHODS: &[(&str, &str)] = &[
    ("reference", "reference"),
    ("rows", "multiscale_rows"),
    ("rows-columns", "multiscale_rows_and_columns"),
];
const BANDING_METHODS: &[(&str, &str)] =
    &[("reference", "reference"), ("directional", "directional")];

/// Every control, in the order help lists them.
#[rustfmt::skip]
pub const CONTROLS: &[Control] = &[
    control("wb", "/white_balance", Value::Name,
        "White balance preset. As Shot, the recorded choice, when omitted"),
    control("mode", "/color_mode", Value::Name,
        "Camera color mode. As Shot, the recorded choice, when omitted"),
    control("rendering", "/rendering", Value::Choice(&[("color", "color"), ("monochrome", "monochrome")]),
        "Color or monochrome rendering"),
    control("mono-mix", "/monochrome/mix", Value::Combined { form: "R,G,B", apply: mono_mix },
        "Merrill monochrome sensor-layer amounts, normalized to one. Selects monochrome").also(MONOCHROME),
    control("mono-noise", "/monochrome/noise", Value::Whole(0, 4),
        "Merrill monochrome noise preset, 0 skips. Selects monochrome").also(MONOCHROME),
    control("mono-banding", "/monochrome/banding", Value::Whole(0, 4),
        "Merrill monochrome column correction. Selects monochrome").also(MONOCHROME),
    control("mono-smoothness", "/monochrome_smoothness", Value::Number(0., 1.),
        "Quattro monochrome Smooth/Crisp. Selects monochrome").also(MONOCHROME),
    control("exposure", "/exposure", Value::Number(-UNLIMITED, UNLIMITED), "Exposure in stops. Turns automatic exposure off")
        .also(&[("/exposure_auto", "false")]),
    control("auto-exposure", "/exposure_auto", Value::Switch,
        "Undo the capture's exposure compensation per photo"),
    control("auto-exposure-compensation", "/exposure_auto_compensation", Value::Choice(AUTO_EXPOSURE_COMPENSATIONS),
        "Which compensation automatic exposure undoes"),
    control("tone-method", "/photographic/tone_method", Value::Choice(METHODS),
        "The camera's own tone or universal tone"),
    control("base-response", "/photographic/base_response", Value::Choice(BASE_RESPONSES),
        "Merrill universal tone response"),
    control("contrast", "/tone/contrast", Value::Number(-2., 2.), "Contrast"),
    control("shadows", "/tone/shadows", Value::Number(-2., 2.), "Shadows"),
    control("highlights", "/tone/highlights", Value::Number(-2., 2.), "Highlights"),
    control("blacks", "/tonal_ranges/blacks", Value::Number(-1., 1.), "HDR blacks"),
    control("hdr-shadows", "/tonal_ranges/shadows", Value::Number(-1., 1.), "HDR shadows"),
    control("hdr-highlights", "/tonal_ranges/highlights", Value::Number(-1., 1.), "HDR highlights"),
    control("whites", "/tonal_ranges/whites", Value::Number(-1., 1.), "HDR whites"),
    control("brightness", "/photographic/brightness", Value::Number(-1., 1.), "Universal tone brightness"),
    control("local-contrast", "/photographic/local_contrast", Value::Number(-1., 1.),
        "Multiscale local contrast"),
    control("adaptive-black-limit", "",
        Value::Combined { form: "0..1", apply: |s, v| adaptive_limit(s, v, |l| &mut l.blacks) },
        "Adaptive tone black cap for both profiles"),
    control("adaptive-shadow-limit", "",
        Value::Combined { form: "0..1", apply: |s, v| adaptive_limit(s, v, |l| &mut l.shadows) },
        "Adaptive tone shadow cap for both profiles"),
    control("adaptive-highlight-limit", "",
        Value::Combined { form: "0..1", apply: |s, v| adaptive_limit(s, v, |l| &mut l.highlights) },
        "Adaptive tone highlight cap for both profiles"),
    control("adaptive-white-limit", "",
        Value::Combined { form: "0..1", apply: |s, v| adaptive_limit(s, v, |l| &mut l.whites) },
        "Adaptive tone white cap for both profiles"),
    control("dehaze", "/dehaze/amount", Value::Number(-100., 100.), "Remove or add haze"),
    control("haze-color", "/dehaze/shadow", Value::Combined { form: "auto|R,G,B", apply: haze_color },
        "Haze color in normalized linear sRGB"),
    control("warmth", "/white_balance_bias/warmth", Value::Number(-1., 1.),
        "Warmer or cooler than the white balance"),
    control("tint", "/white_balance_bias/tint", Value::Number(-1., 1.),
        "Greener or more magenta than the white balance"),
    control("saturation", "/saturation", Value::Number(0., UNLIMITED), "The camera's saturation factor"),
    control("saturation-method", "/photographic/saturation_method", Value::Choice(METHODS),
        "The camera's own saturation or universal saturation"),
    control("universal-saturation", "/photographic/perceptual/saturation", Value::Number(-1., 2.),
        "Universal saturation. The app's +1 is 2"),
    control("saturation-contrast", "/photographic/perceptual/contrast", Value::Number(-1., 1.),
        "Universal colorfulness contrast"),
    control("saturation-shadows", "/photographic/perceptual/bands/0/saturation", Value::Number(-1., 2.),
        "Universal shadow saturation"),
    control("saturation-midtones", "/photographic/perceptual/bands/1/saturation", Value::Number(-1., 2.),
        "Universal midtone saturation"),
    control("saturation-highlights", "/photographic/perceptual/bands/2/saturation", Value::Number(-1., 2.),
        "Universal highlight saturation"),
    control("prevent-color-clipping", "/prevent_color_clipping", Value::Switch,
        "Protect saturated colors from clipping"),
    control("color-sensitivity", "/photographic/color_editor", Value::Combined { form: "R,O,Y,G,C,B,P,M", apply: color_sensitivity },
        "Lightness of eight hues, each -1..1"),
    control("sharpen-method", "/photographic/sharpening/method", Value::Choice(METHODS),
        "The camera's own sharpening or universal sharpening"),
    control("universal-sharpen", "/photographic/sharpening/amount", Value::Number(0., 4.),
        "Universal sharpening amount"),
    control("sharpen-radius", "/photographic/sharpening/radius", Value::Number(0.3, 4.),
        "Universal sharpening radius in pixels"),
    control("sharpen-threshold", "/photographic/sharpening/threshold", Value::Number(0., 0.2),
        "Universal sharpening threshold"),
    control("halo-suppression", "/photographic/sharpening/halo_suppression", Value::Number(0., 1.),
        "Universal sharpening halo suppression"),
    control("sharpen", "/sharpen_amount", Value::Combined { form: "auto|off|AMOUNT", apply: sharpen },
        "The camera's sharpening amount"),
    control("tone-section", "/tone_enabled", Value::Switch, "Apply the Tone section"),
    control("saturation-section", "/saturation_enabled", Value::Switch, "Apply the Saturation section"),
    control("color-range-section", "/color_editor_enabled", Value::Switch, "Apply the Color Range section"),
    control("sharpening-section", "/sharpening_enabled", Value::Switch, "Apply the Sharpening section"),
    control("corrections-section", "/corrections_enabled", Value::Switch, "Apply the Corrections section"),
    control("repair", "/repair", Value::Optional(repair), "Camera-record bad-pixel repair"),
    control("repair-badness", "/repair", Value::Combined { form: "0..15", apply: repair_badness },
        "Repair with a manual cutoff"),
    control("despeckle", "/despeckle", Value::Switch, "Correct remaining speckles"),
    control("highlight-restoration", "/highlight_restoration", Value::Switch,
        "Restore clipped highlight color"),
    control("highlight-threshold", "/highlight_threshold_ev", Value::NumberOrAuto(-2., 2.),
        "Merrill clip threshold in EV from the camera's"),
    control("highlight-mode", "/highlight_mode", Value::Combined { form: "classic|color-field-local|color-field-global", apply: highlight_mode },
        "Merrill highlight restoration method"),
    control("highlight-amount", "/highlight_amount", Value::Number(0., 1.), "Quattro highlight recovery"),
    control("color-field-selectivity", "/color_field/selectivity", Value::Number(0., 1.),
        "How strongly color-field restoration rejects inconsistent evidence"),
    control("row-correction", "/row_correction", Value::Switch, "Reduce per-row sensor banding"),
    control("color-dq-gain", "/color_dq_gain", Value::Number(0., UNLIMITED),
        "Override the ColorDQ gain. 0 turns it off"),
    control("reconstruction", "/reconstruction", Value::Optional(reconstruction),
        "Classic noise processing. Other cameras turn noise and detail off by their own switches"),
    noise("noise", "/reconstruction/noise_enabled", Value::Switch, "Noise cleanup"),
    noise("detail-restoration", "/reconstruction/detail_enabled", Value::Switch,
        "Detail restoration"),
    noise("chroma-noise", "/reconstruction/chroma", Value::Whole(0, 4), "Chroma noise cleanup"),
    noise("luma-noise", "/reconstruction/luminance", Value::Whole(0, 4), "Luma noise cleanup"),
    noise("banding-noise", "/reconstruction/banding", Value::Whole(0, 4), "Column noise cleanup"),
    noise("smooth-crisp", "/reconstruction/detail", Value::Number(0., 1.), "Quattro Smooth/Crisp"),
    noise("fine-detail", "/reconstruction/texture/fine", DETAIL, "Fine texture restoration"),
    noise("coarse-detail", "/reconstruction/texture/coarse", DETAIL, "Coarse texture restoration"),
    noise("fine-size", "/reconstruction/texture/fine_size", BOUNDARY, "Fine boundary size"),
    noise("coarse-size", "/reconstruction/texture/coarse_size", BOUNDARY, "Coarse boundary size"),
    noise("merrill-noise-method", "/merrill_noise_method", Value::Choice(NOISE_METHODS),
        "Merrill noise method"),
    control("merrill-banding-method", "/merrill_banding/method", Value::Choice(BANDING_METHODS),
        "Merrill banding method. Turns banding correction on")
        .also(&[("/merrill_banding/enabled", "true")]),
    control("tiff-color-space", "", Value::Combined { form: "camera|srgb|adobe-rgb|prophoto-rgb", apply: tiff_color_space },
        "TIFF, PNG and JPEG destination colors"),
    control("size", "", Value::Combined { form: "WIDTHxHEIGHT", apply: size }, "Exact final dimensions"),
];

/// A flag the table offers, and whether it was the `--no-` form.
pub struct Use {
    pub control: &'static Control,
    pub negated: bool,
}

impl Use {
    pub fn takes_value(&self) -> bool {
        !self.control.value.has_off_form()
    }
}

/// The control `arg` names, such as `--contrast` or `--no-despeckle`.
pub fn lookup(arg: &str) -> Option<Use> {
    let name = arg.strip_prefix("--")?;
    let find = |flag: &str| CONTROLS.iter().find(|control| control.flag == flag);
    if let Some(control) = find(name) {
        return Some(Use {
            control,
            negated: false,
        });
    }
    let control = find(name.strip_prefix("no-")?)?;
    control.value.has_off_form().then_some(Use {
        control,
        negated: true,
    })
}

impl Value {
    /// Switches and optional parts are named alone, with a `--no-` form.
    fn has_off_form(&self) -> bool {
        matches!(self, Self::Switch | Self::Optional(_))
    }
}

impl Control {
    /// Apply this control to `settings`. `value` is the flag's value when it
    /// takes one. `noise` is the family's noise defaults, used when a control
    /// needs reconstruction and it is off.
    pub fn apply(
        &self,
        settings: &mut Settings,
        negated: bool,
        value: Option<&str>,
        noise: crate::noise::Controls,
    ) -> Result<()> {
        let flag = self.flag;
        let value_text = || value.ok_or_else(|| format!("missing value for --{flag}"));
        if self.fills_reconstruction {
            settings.reconstruction.get_or_insert(noise);
        }
        let written = match self.value {
            Value::Combined { apply, .. } => {
                apply(settings, value_text()?).map_err(|error| format!("--{flag}: {error}"))?;
                None
            }
            Value::Optional(apply) => {
                apply(settings, !negated, noise);
                None
            }
            Value::Switch => Some(Json::Bool(!negated)),
            Value::Name => Some(Json::String(value_text()?.into())),
            Value::Number(low, high) => Some(Json::from(number(flag, value_text()?, low, high)?)),
            Value::NumberOrAuto(low, high) => Some(match value_text()? {
                "auto" => Json::Null,
                text => Json::from(number(flag, text, low, high)?),
            }),
            Value::Whole(low, high) => {
                let whole: u32 = value_text()?
                    .parse()
                    .map_err(|_| format!("--{flag} must be a whole number"))?;
                if !(low..=high).contains(&whole) {
                    return Err(format!("--{flag} must be in {low}..{high}").into());
                }
                Some(Json::from(whole))
            }
            Value::Choice(choices) => {
                let text = value_text()?;
                let (_, saved) = choices
                    .iter()
                    .find(|(spelling, _)| *spelling == text)
                    .ok_or_else(|| format!("--{flag} must be {}", spellings(choices, ", ")))?;
                Some(Json::String((*saved).into()))
            }
        };
        let mut writes: Vec<_> = written
            .map(|value| (self.pointer, value))
            .into_iter()
            .collect();
        for (pointer, set) in self.sets {
            writes.push((pointer, serde_json::from_str(set)?));
        }
        if writes.is_empty() {
            return Ok(());
        }
        write(settings, &writes)
    }
}

/// Write JSON values at pointers into the saved recipe. Render parameters are
/// not part of the saved recipe and pass through unchanged.
fn write(settings: &mut Settings, writes: &[(&str, Json)]) -> Result<()> {
    let mut recipe = serde_json::to_value(&*settings)?;
    for (pointer, value) in writes {
        *recipe
            .pointer_mut(pointer)
            .ok_or_else(|| format!("no recipe field at {pointer}"))? = value.clone();
    }
    let parameters = std::mem::take(&mut settings.parameters);
    *settings = serde_json::from_value(recipe)?;
    settings.parameters = parameters;
    Ok(())
}

fn number(flag: &str, text: &str, low: f32, high: f32) -> Result<f32> {
    let number: f32 = text
        .parse()
        .map_err(|_| format!("--{flag} must be a number"))?;
    if !number.is_finite() || !(low..=high).contains(&number) {
        return Err(format!("--{flag} must be {}", range(low, high)).into());
    }
    Ok(number)
}

fn range(low: f32, high: f32) -> String {
    match (low.is_finite(), high.is_finite()) {
        (true, true) => format!("in {low}..{high}"),
        (true, false) => format!("{low} or more"),
        _ => "a finite number".into(),
    }
}

fn spellings(choices: &[(&str, &str)], separator: &str) -> String {
    let names: Vec<_> = choices.iter().map(|(spelling, _)| *spelling).collect();
    names.join(separator)
}

/// Help lines for every control, generated from the table.
pub fn help() -> String {
    let mut lines = Vec::new();
    for control in CONTROLS {
        let form = match control.value {
            Value::Switch | Value::Optional(_) => None,
            Value::Name => Some("NAME".into()),
            Value::Number(low, high) => Some(match (low.is_finite(), high.is_finite()) {
                (true, true) => format!("{low}..{high}"),
                (true, false) => format!("{low}.."),
                _ => "N".into(),
            }),
            Value::Whole(low, high) => Some(format!("{low}..{high}")),
            Value::NumberOrAuto(low, high) => Some(format!("auto|{low}..{high}")),
            Value::Choice(choices) => Some(spellings(choices, "|")),
            Value::Combined { form, .. } => Some(form.into()),
        };
        let usage = match form {
            Some(form) => format!("--{} {form}", control.flag),
            None => format!("--{0}, --no-{0}", control.flag),
        };
        if usage.len() < HELP_COLUMN {
            lines.push(format!("  {usage:<HELP_COLUMN$} {}", control.help));
        } else {
            lines.push(format!("  {usage}\n  {:HELP_COLUMN$} {}", "", control.help));
        }
    }
    lines.join("\n")
}

/// Where help descriptions start, after the flag and its value form.
const HELP_COLUMN: usize = 32;

/// A finite number for a Combined control, whose own checks come later.
fn finite(text: &str) -> Result<f32> {
    text.parse()
        .ok()
        .filter(|number: &f32| number.is_finite())
        .ok_or_else(|| format!("{text} is not a finite number").into())
}

fn floats<const N: usize>(text: &str) -> Result<[f32; N]> {
    let values = text.split(',').map(finite).collect::<Result<Vec<f32>>>()?;
    values
        .try_into()
        .map_err(|_| format!("needs {N} comma-separated numbers").into())
}

fn mono_mix(settings: &mut Settings, text: &str) -> Result<()> {
    settings.monochrome.mix = super::MonochromeControls::normalized_mix(floats(text)?)?;
    Ok(())
}

fn adaptive_limit(
    settings: &mut Settings,
    text: &str,
    limit: fn(&mut crate::nodes::finish::base_response::Limits) -> &mut f32,
) -> Result<()> {
    let amount = finite(text)?;
    let tuning = &mut settings.parameters.adaptive_tone_tuning;
    *limit(&mut tuning.natural) = amount;
    *limit(&mut tuning.strong) = amount;
    Ok(())
}

fn haze_color(settings: &mut Settings, text: &str) -> Result<()> {
    settings.dehaze.shadow = match text {
        "auto" => None,
        _ => Some(floats(text)?),
    };
    Ok(())
}

fn color_sensitivity(settings: &mut Settings, text: &str) -> Result<()> {
    settings.photographic.color_editor = super::ColorEditorControls::from_lightness(floats(text)?);
    Ok(())
}

fn sharpen(settings: &mut Settings, text: &str) -> Result<()> {
    settings.sharpen_amount = match text {
        "auto" => None,
        "off" => Some(0.),
        _ => Some(finite(text)?),
    };
    Ok(())
}

fn repair(settings: &mut Settings, on: bool, _: crate::noise::Controls) {
    settings.repair = on.then_some(RepairThreshold::Camera);
}

fn repair_badness(settings: &mut Settings, text: &str) -> Result<()> {
    settings.repair = Some(RepairThreshold::Manual(text.parse()?));
    Ok(())
}

fn reconstruction(settings: &mut Settings, on: bool, noise: crate::noise::Controls) {
    if on {
        settings.reconstruction.get_or_insert(noise);
    } else {
        settings.reconstruction = None;
    }
}

fn highlight_mode(settings: &mut Settings, text: &str) -> Result<()> {
    use super::{ColorFieldApproach, HighlightMode};
    let (mode, approach) = match text {
        "classic" => (HighlightMode::Classic, None),
        "color-field-local" => (
            HighlightMode::ColorField,
            Some(ColorFieldApproach::LocalGradient),
        ),
        "color-field-global" => (
            HighlightMode::ColorField,
            Some(ColorFieldApproach::Faithful),
        ),
        _ => {
            return Err(
                "--highlight-mode must be classic, color-field-local or color-field-global".into(),
            )
        }
    };
    settings.highlight_mode = mode;
    if let Some(approach) = approach {
        settings.color_field.approach = approach;
    }
    Ok(())
}

fn tiff_color_space(settings: &mut Settings, text: &str) -> Result<()> {
    settings.parameters.tiff_color_space = match text {
        "camera" => None,
        "srgb" => Some(TiffColorSpace::Srgb),
        "adobe-rgb" => Some(TiffColorSpace::AdobeRgb),
        "prophoto-rgb" => Some(TiffColorSpace::ProPhotoRgb),
        _ => {
            return Err("--tiff-color-space must be camera, srgb, adobe-rgb or prophoto-rgb".into())
        }
    };
    Ok(())
}

fn size(settings: &mut Settings, text: &str) -> Result<()> {
    let (width, height) = text.split_once('x').ok_or("--size needs WIDTHxHEIGHT")?;
    settings.parameters.output_size = Some([width.parse()?, height.parse()?]);
    Ok(())
}

#[cfg(test)]
#[path = "controls_test.rs"]
mod tests;
