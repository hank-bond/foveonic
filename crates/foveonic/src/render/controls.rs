//! Describes every editing control: its id in the saved recipe, the camera families that offer it, the values it takes, a label and its command-line flags. Applies a map of control values to a photo.

use super::recipes::quattro::EXPOSURE_RANGE as QUATTRO_EXPOSURE;
use super::{
    BandingBand, MerrillBandingControls, MerrillSpeckleControls, Noise, Recipe, Restoration,
    ShadowNeutralizeControls, Sharpening, UniversalSharpening, AS_SHOT,
};
use crate::noise::TextureControls;
use crate::source::{CameraOffers, MetadataSummary, ProcessingFamily, Result};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use ProcessingFamily::{Classic, Merrill, Quattro};

/// Control ids and the values a recipe source gives them. A copied photo,
/// a preset, a family's defaults and command-line flags are all one of these.
pub type Entries = BTreeMap<String, Json>;

/// A recipe input that hosts can read without repeating the path or field selection.
pub struct Input<S, T, D = ()> {
    pub id: &'static str,
    pub(crate) get: fn(&S) -> T,
    pub domain: D,
}

impl<S, T, D> Input<S, T, D> {
    pub fn read(&self, source: &S) -> T {
        (self.get)(source)
    }
}

pub type NumberInput<S> = Input<S, f32, std::ops::RangeInclusive<f32>>;

impl<S> NumberInput<S> {
    const fn on<const N: usize>(self, families: [ProcessingFamily; N]) -> Offers<N> {
        let range = Value::Number(*self.domain.start(), *self.domain.end());
        Offers {
            id: self.id,
            values: offered(families, range),
        }
    }
}

struct Offers<const N: usize> {
    id: &'static str,
    values: [(ProcessingFamily, Value); N],
}

impl<const N: usize> Offers<N> {
    const fn named(&'static self, label: &'static str) -> Control {
        control(self.id, label, &self.values)
    }
}

/// The source of an automatic recommendation. A manual amount can still
/// show its recommendation, so selection and value are independent.
#[derive(Clone, Copy)]
pub enum Automatic {
    Metadata {
        selected: fn(&Recipe) -> bool,
        amount: fn(&Recipe, &MetadataSummary, Option<&Recipe>) -> Option<f32>,
    },
    Graph(&'static str),
}

pub const DEHAZE_ANALYSIS: &str = crate::nodes::finish::dehaze::ANALYSIS_OUTPUT;

/// One editing control.
pub struct Control {
    /// Where it sits in the saved recipe, as a JSON pointer. Presets,
    /// defaults and the clipboard name controls by it, so it never changes
    /// once saved.
    pub id: &'static str,
    /// What messages call it, in lower case.
    pub label: &'static str,
    pub automatic: Option<Automatic>,
    /// The families that offer it, with the values each takes.
    pub offers: &'static [(ProcessingFamily, Value)],
    /// Its command-line flags, in the order help lists them.
    pub flags: &'static [Flag],
}

/// The values a control takes.
#[derive(Clone, Copy)]
pub enum Value {
    /// A finite number in an inclusive range. An infinite end means no limit.
    Number(f32, f32),
    /// A double-precision field with inclusive limits.
    Double(f64, f64),
    /// A whole number in an inclusive range.
    Whole(u32, u32),
    Switch,
    /// One of a fixed set, as command-line spelling and saved spelling.
    Choice(&'static [(&'static str, &'static str)]),
    /// Auto, saved as null, or a number in an inclusive range.
    Automatic(f32, f32),
    /// As Shot or one of the options the photo's camera offers.
    CameraOption(fn(&CameraOffers) -> &[String]),
    /// Any value the field takes, checked by the recipe's own value checks.
    Any,
}

/// The entries one flag gives, with the ids from the table.
pub type Given = Vec<(&'static str, Json)>;

/// One command-line flag of a control.
pub struct Flag {
    /// The flag without its leading `--`.
    pub name: &'static str,
    pub help: &'static str,
    pub form: Form,
    /// Entries the flag also gives, as JSON: choosing a monochrome mix
    /// selects monochrome.
    pub also: &'static [(&'static str, &'static str)],
}

/// How a flag is written.
#[derive(Clone, Copy)]
pub enum Form {
    /// The control's own values: `--flag VALUE`, or `--flag` and `--no-flag`
    /// for a switch.
    Value,
    /// A value form for help, and its parse into entries.
    Custom {
        form: &'static str,
        parse: fn(&str) -> Result<Given>,
    },
}

/// An entry a photo did not take, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Skipped {
    pub id: String,
    pub value: Json,
    pub why: Why,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// No control has this id, as in a preset from a newer version.
    Unknown,
    /// The photo's family does not offer the control.
    NotOffered,
    /// The photo's camera does not offer this option.
    CameraDoesNotOffer,
    /// The value is not one the photo's family takes.
    Invalid(String),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown => f.write_str("is not a control this version knows"),
            Self::NotOffered => f.write_str("is not offered for this camera family"),
            Self::CameraDoesNotOffer => f.write_str("is not available on this camera"),
            Self::Invalid(why) => f.write_str(why),
        }
    }
}

impl Why {
    /// Whether to tell the person: the photo kept its own value for a
    /// choice it could have taken. Controls its family lacks and ids this
    /// version does not know are never shown for the photo, so they are not.
    pub fn reported(&self) -> bool {
        matches!(self, Self::CameraDoesNotOffer | Self::Invalid(_))
    }
}

impl std::fmt::Display for Skipped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {}", self.label(), self.value, self.why)
    }
}

impl Skipped {
    /// The control's label, or its id when no control has it.
    pub fn label(&self) -> &str {
        find(&self.id).map_or(&self.id, |control| control.label)
    }
}

const UNLIMITED: f32 = f32::INFINITY;
/// One adjustment can preserve separate settings for color and monochrome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderingFields {
    pub color: &'static str,
    pub monochrome: &'static str,
}

impl RenderingFields {
    pub fn active(self, recipe: &Recipe) -> &'static str {
        if recipe.is_monochrome() {
            self.monochrome
        } else {
            self.color
        }
    }
}

pub const SMOOTH_CRISP: RenderingFields = RenderingFields {
    color: COLOR_SMOOTH_CRISP,
    monochrome: MONOCHROME_SMOOTH_CRISP,
};
pub const COLUMN_STRENGTH: RenderingFields = RenderingFields {
    color: MerrillBandingControls::COLOR_AMOUNT.id,
    monochrome: MerrillBandingControls::MONOCHROME_AMOUNT.id,
};
pub const COLOR_SMOOTH_CRISP: &str = Restoration::COLOR_SMOOTH_CRISP.id;
pub const MONOCHROME_SMOOTH_CRISP: &str = Restoration::MONOCHROME_SMOOTH_CRISP.id;

pub const MONOCHROME_MIX: Input<Recipe, [f32; 3]> = Input {
    id: "/monochrome/mix",
    get: |recipe| recipe.monochrome.mix,
    domain: (),
};

pub const WHITE_BALANCE: &str = "/white_balance";
pub const COLOR_MODE: &str = "/color_mode";
const PICKED_NEUTRAL: &str = "/white_balance_bias/neutral";
const CROP: &str = "/crop";
const ROTATION: &str = "/rotation";
pub const EXPOSURE: &str = "/exposure";
const AUTO_EXPOSURE: &str = "/exposure_auto";
const AUTO_SOURCE: &str = "/exposure_auto_compensation";
const ALL: [ProcessingFamily; 3] = [Merrill, Quattro, Classic];
const METHODS: &[(&str, &str)] = &[("reference", "reference"), ("universal", "universal")];
const MONOCHROME: &[(&str, &str)] = &[("/rendering", "\"monochrome\"")];
const DETAIL: Value = Value::Number(
    *TextureControls::AMOUNT_RANGE.start(),
    *TextureControls::AMOUNT_RANGE.end(),
);
const BOUNDARY: Value = Value::Number(
    *TextureControls::SIZE_RANGE.start(),
    *TextureControls::SIZE_RANGE.end(),
);
const SATURATION: Value = Value::Number(-1., 2.);
const UNIT: Value = Value::Number(-1., 1.);
const CAMERA_TONE: Value = Value::Double(-2., 2.);
const HDR: Value = Value::Number(
    -super::TonalRanges::MAX_AMOUNT,
    super::TonalRanges::MAX_AMOUNT,
);
const CAMERA_SHARPENING: Value = Value::Automatic(
    *Sharpening::CAMERA_RANGE.start(),
    *Sharpening::CAMERA_RANGE.end(),
);
const NOISE_LEVEL: Value = Value::Whole(0, 4);

/// The same values for each of `families`.
const fn offered<const N: usize>(
    families: [ProcessingFamily; N],
    value: Value,
) -> [(ProcessingFamily, Value); N] {
    let mut offers = [(Merrill, value); N];
    let mut index = 0;
    while index < N {
        offers[index].0 = families[index];
        index += 1;
    }
    offers
}

const fn control(
    id: &'static str,
    label: &'static str,
    offers: &'static [(ProcessingFamily, Value)],
) -> Control {
    Control {
        id,
        label,
        offers,
        flags: &[],
        automatic: None,
    }
}

impl Control {
    const fn automatic(self, source: Automatic) -> Self {
        Self {
            automatic: Some(source),
            ..self
        }
    }

    const fn flags(self, flags: &'static [Flag]) -> Self {
        Self { flags, ..self }
    }
}

/// A flag taking the control's own values.
const fn flag(name: &'static str, help: &'static str) -> Flag {
    Flag {
        name,
        help,
        form: Form::Value,
        also: &[],
    }
}

impl Flag {
    const fn also(self, also: &'static [(&'static str, &'static str)]) -> Self {
        Self { also, ..self }
    }
    const fn form(self, form: Form) -> Self {
        Self { form, ..self }
    }
}

fn white_balances(offers: &CameraOffers) -> &[String] {
    &offers.white_balances
}

fn color_modes(offers: &CameraOffers) -> &[String] {
    &offers.color_modes
}

/// Every control, in the order help lists them.
#[rustfmt::skip]
pub const CONTROLS: &[Control] = &[
    control(WHITE_BALANCE, "white balance", &offered(ALL, Value::CameraOption(white_balances)))
        .flags(&[flag("wb", "White balance preset. As Shot, the recorded choice, when omitted")]),
    control(COLOR_MODE, "color mode", &offered(ALL, Value::CameraOption(color_modes)))
        .flags(&[flag("mode", "Camera color mode. As Shot, the recorded choice, when omitted")]),
    control("/rendering", "rendering", &offered(ALL, Value::Choice(&[("color", "color"), ("monochrome", "monochrome")])))
        .flags(&[flag("rendering", "Color or monochrome rendering")]),
    control(MONOCHROME_MIX.id, "monochrome mix", &offered([Merrill, Quattro], Value::Any))
        .flags(&[flag("mono-mix", "Monochrome sensor-layer amounts, normalized to one. Selects monochrome")
            .form(Form::Custom { form: "R,G,B", parse: mono_mix }).also(MONOCHROME)]),
    control(Noise::MONOCHROME_LUMINANCE.id, "monochrome noise", &offered([Merrill, Quattro], NOISE_LEVEL))
        .flags(&[flag("mono-noise", "Monochrome noise preset, 0 skips. Selects monochrome").also(MONOCHROME)]),
    control(MerrillBandingControls::MONOCHROME_AMOUNT.id, "monochrome banding", &offered([Merrill], NOISE_LEVEL))
        .flags(&[flag("mono-banding", "Merrill monochrome column correction. Selects monochrome").also(MONOCHROME)]),
    control(MONOCHROME_SMOOTH_CRISP, "monochrome Smooth/Crisp", &offered([Quattro], Value::Automatic(0., 1.)))
        .automatic(Automatic::Metadata {
            selected: |s| s.detail.restoration.monochrome_smooth_crisp.is_none(),
            amount: |s, record, defaults| super::edits::capture_defaults(s, record, defaults)?.detail.restoration.monochrome_smooth_crisp,
        })
        .flags(&[flag("mono-smoothness", "Quattro monochrome Smooth/Crisp. Selects monochrome").also(MONOCHROME)]),
    control(EXPOSURE, "exposure", &[
        (Merrill, Value::Number(-UNLIMITED, UNLIMITED)),
        (Classic, Value::Number(-UNLIMITED, UNLIMITED)),
        (Quattro, Value::Number(QUATTRO_EXPOSURE[0], QUATTRO_EXPOSURE[1])),
    ])
        .automatic(Automatic::Metadata {
            selected: |s| s.exposure_auto,
            amount: |s, record, _| s.recommended_exposure(record),
        })
        .flags(&[flag("exposure", "Exposure in stops. Turns automatic exposure off").also(&[(AUTO_EXPOSURE, "false")])]),
    control(AUTO_EXPOSURE, "automatic exposure", &offered(ALL, Value::Switch))
        .flags(&[flag("auto-exposure", "Undo the capture's exposure compensation per photo")]),
    control(AUTO_SOURCE, "automatic exposure source",
        &offered(ALL, Value::Choice(&[("bracket", "bracket"), ("dial", "dial"), ("both", "both")])))
        .flags(&[flag("auto-exposure-compensation", "Which compensation automatic exposure undoes")]),
    control("/photographic/tone_method", "tone method", &offered(ALL, Value::Choice(METHODS)))
        .flags(&[flag("tone-method", "The camera's own tone or universal tone")]),
    control("/photographic/base_response", "base response",
        &offered(ALL, Value::Choice(&[("camera", "camera"), ("natural", "natural"), ("strong", "strong")])))
        .flags(&[flag("base-response", "Universal tone response")]),
    control("/tone/contrast", "contrast", &offered(ALL, CAMERA_TONE)).flags(&[flag("contrast", "Contrast")]),
    control("/tone/shadows", "shadows", &offered(ALL, CAMERA_TONE)).flags(&[flag("shadows", "Shadows")]),
    control("/tone/highlights", "highlights", &offered(ALL, CAMERA_TONE)).flags(&[flag("highlights", "Highlights")]),
    control("/tonal_ranges/blacks", "HDR blacks", &offered(ALL, HDR)).flags(&[flag("blacks", "HDR blacks")]),
    control("/tonal_ranges/shadows", "HDR shadows", &offered(ALL, HDR)).flags(&[flag("hdr-shadows", "HDR shadows")]),
    control("/tonal_ranges/highlights", "HDR highlights", &offered(ALL, HDR)).flags(&[flag("hdr-highlights", "HDR highlights")]),
    control("/tonal_ranges/whites", "HDR whites", &offered(ALL, HDR)).flags(&[flag("whites", "HDR whites")]),
    control("/photographic/brightness", "brightness", &offered(ALL, UNIT))
        .flags(&[flag("brightness", "Universal tone brightness")]),
    control("/photographic/local_contrast", "local contrast", &offered(ALL, UNIT))
        .flags(&[flag("local-contrast", "Multiscale local contrast")]),
    control("/dehaze/amount", "dehaze", &offered(ALL, Value::Number(-100., 100.)))
        .flags(&[flag("dehaze", "Remove or add haze")]),
    control("/dehaze/shadow", "haze color", &offered(ALL, Value::Any))
        .automatic(Automatic::Graph(DEHAZE_ANALYSIS))
        .flags(&[flag("haze-color", "Haze color in normalized linear sRGB")
            .form(Form::Custom { form: "auto|R,G,B", parse: haze_color })]),
    control("/white_balance_bias/warmth", "warmth", &offered(ALL, UNIT))
        .flags(&[flag("warmth", "Warmer or cooler than the white balance")]),
    control("/white_balance_bias/tint", "tint", &offered(ALL, UNIT))
        .flags(&[flag("tint", "Greener or more magenta than the white balance")]),
    control(PICKED_NEUTRAL, "picked neutral", &offered(ALL, Value::Any)),
    control("/saturation", "saturation", &offered(ALL, Value::Number(0., UNLIMITED)))
        .flags(&[flag("saturation", "The camera's saturation factor")]),
    control("/photographic/saturation_method", "saturation method", &offered(ALL, Value::Choice(METHODS)))
        .flags(&[flag("saturation-method", "The camera's own saturation or universal saturation")]),
    control("/photographic/perceptual/saturation", "universal saturation", &offered(ALL, SATURATION))
        .flags(&[flag("universal-saturation", "Universal saturation. The app's +1 is 2")]),
    control("/photographic/perceptual/contrast", "saturation contrast", &offered(ALL, UNIT))
        .flags(&[flag("saturation-contrast", "Universal colorfulness contrast")]),
    control("/photographic/perceptual/bands/0/saturation", "shadow saturation", &offered(ALL, SATURATION))
        .flags(&[flag("saturation-shadows", "Universal shadow saturation")]),
    control("/photographic/perceptual/bands/1/saturation", "midtone saturation", &offered(ALL, SATURATION))
        .flags(&[flag("saturation-midtones", "Universal midtone saturation")]),
    control("/photographic/perceptual/bands/2/saturation", "highlight saturation", &offered(ALL, SATURATION))
        .flags(&[flag("saturation-highlights", "Universal highlight saturation")]),
    control("/prevent_color_clipping", "saturation clipping protection", &offered(ALL, Value::Switch))
        .flags(&[flag("prevent-color-clipping", "Protect saturated colors from clipping")]),
    control("/photographic/color_editor/bands", "color ranges", &offered(ALL, Value::Any))
        .flags(&[flag("color-sensitivity", "Lightness of eight hues, each -1..1")
            .form(Form::Custom { form: "R,O,Y,G,C,B,P,M", parse: color_sensitivity })]),
    control("/photographic/color_editor/master", "all colors", &offered(ALL, Value::Any)),
    control("/photographic/color_editor/advanced", "custom color ranges", &offered(ALL, Value::Any)),
    control(Sharpening::METHOD.id, "sharpening method", &offered(ALL, Value::Choice(METHODS)))
        .flags(&[flag("sharpen-method", "The camera's own sharpening or universal sharpening")]),
    UniversalSharpening::AMOUNT.on(ALL).named("universal sharpening")
        .flags(&[flag("universal-sharpen", "Universal sharpening amount")]),
    UniversalSharpening::RADIUS.on(ALL).named("sharpening radius")
        .flags(&[flag("sharpen-radius", "Universal sharpening radius in pixels")]),
    UniversalSharpening::THRESHOLD.on(ALL).named("sharpening threshold")
        .flags(&[flag("sharpen-threshold", "Universal sharpening threshold")]),
    UniversalSharpening::HALO_SUPPRESSION.on(ALL).named("halo suppression")
        .flags(&[flag("halo-suppression", "Universal sharpening halo suppression")]),
    control(Sharpening::CAMERA_AMOUNT.id, "sharpening", &offered(ALL,
        CAMERA_SHARPENING))
        .automatic(Automatic::Metadata {
            selected: |s| s.detail.sharpening.camera_amount.is_none(),
            amount: |_, _, defaults| defaults?.detail.sharpening.camera_amount,
        })
        .flags(&[flag("sharpen", "The camera's sharpening amount")
        .form(Form::Custom { form: "auto|off|AMOUNT", parse: sharpen })]),
    control("/tone_enabled", "Tone section", &offered(ALL, Value::Switch))
        .flags(&[flag("tone-section", "Apply the Tone section")]),
    control("/saturation_enabled", "Saturation section", &offered(ALL, Value::Switch))
        .flags(&[flag("saturation-section", "Apply the Saturation section")]),
    control("/color_editor_enabled", "Color Range section", &offered(ALL, Value::Switch))
        .flags(&[flag("color-range-section", "Apply the Color Range section")]),
    control(Sharpening::ENABLED.id, "Sharpening section", &offered(ALL, Value::Switch))
        .flags(&[flag("sharpening-section", "Apply the Sharpening section")]),
    control(MerrillSpeckleControls::ENABLED.id, "despeckle", &offered([Merrill, Classic], Value::Switch))
        .flags(&[flag("despeckle", "Correct remaining speckles")]),
    control(MerrillSpeckleControls::METHOD.id, "speckle method", &offered([Merrill], Value::Choice(&[("reference","reference"),("compact","compact")]))),
    control(MerrillSpeckleControls::THRESHOLD.id, "speckle threshold", &offered([Merrill], Value::Any)),
    control(MerrillSpeckleControls::SIZE.id, "speckle size", &offered([Merrill], Value::Any)),
    ShadowNeutralizeControls::STRENGTH.on([Merrill]).named("shadow neutralization"),
    ShadowNeutralizeControls::SHADOW_EV.on([Merrill]).named("shadow neutralization level"),
    ShadowNeutralizeControls::COLOR_TOLERANCE.on([Merrill]).named("shadow neutralization tolerance"),
    ShadowNeutralizeControls::HUE_WIDTH.on([Merrill]).named("shadow neutralization hue width"),
    control("/highlight_restoration", "highlight restoration", &offered([Merrill, Classic], Value::Switch))
        .flags(&[flag("highlight-restoration", "Restore clipped highlight color")]),
    control("/highlight_threshold", "highlight threshold", &offered([Merrill, Quattro], Value::Automatic(0., 1.)))
        .automatic(Automatic::Metadata {
            selected: |s| s.highlight_threshold.is_none(),
            amount: |s, record, defaults| super::edits::capture_defaults(s, record, defaults)?.highlight_threshold,
        })
        .flags(&[flag("highlight-threshold", "Highlight recovery threshold from 0 to 1 or auto")]),
    control("/highlight_mode", "highlight method", &offered([Merrill], Value::Choice(&[("classic", "classic"), ("color-field", "color_field")])))
        .flags(&[flag("highlight-mode", "Merrill highlight restoration method")
            .form(Form::Custom { form: "classic|color-field-local|color-field-global", parse: highlight_mode })]),
    control("/color_field/approach", "color-field approach", &offered([Merrill], Value::Choice(&[("faithful", "faithful"), ("local-gradient", "local_gradient")]))),
    control("/color_field/selectivity", "color-field selectivity", &offered([Merrill], Value::Number(0., 1.)))
        .flags(&[flag("color-field-selectivity", "How strongly color-field restoration rejects inconsistent evidence")]),

    control(MerrillBandingControls::ROW_CORRECTION.id, "row correction", &offered([Merrill], Value::Switch))
        .flags(&[flag("row-correction", "Reduce per-row sensor banding")]),
    control(Noise::ENABLED.id, "noise reduction", &offered(ALL, Value::Switch))
        .flags(&[flag("noise", "Noise cleanup")]),
    control(Restoration::ENABLED.id, "detail restoration", &offered([Merrill, Quattro], Value::Switch))
        .flags(&[flag("detail-restoration", "Detail restoration")]),
    control(Noise::CHROMA.id, "chroma noise", &offered([Merrill, Quattro], NOISE_LEVEL))
        .flags(&[flag("chroma-noise", "Chroma noise cleanup")]),
    control(Noise::COLOR_LUMINANCE.id, "luma noise", &offered([Merrill, Quattro], NOISE_LEVEL))
        .flags(&[flag("luma-noise", "Luma noise cleanup")]),
    control(MerrillBandingControls::COLOR_AMOUNT.id, "column noise", &offered([Merrill], NOISE_LEVEL))
        .flags(&[flag("banding-noise", "Column noise cleanup")]),
    control(COLOR_SMOOTH_CRISP, "Smooth/Crisp", &offered([Quattro], Value::Number(0., 1.)))
        .flags(&[flag("smooth-crisp", "Quattro Smooth/Crisp")]),
    control(TextureControls::FINE.id, "fine detail", &offered([Merrill], DETAIL))
        .flags(&[flag("fine-detail", "Fine texture restoration")]),
    control(TextureControls::COARSE.id, "coarse detail", &offered([Merrill], DETAIL))
        .flags(&[flag("coarse-detail", "Coarse texture restoration")]),
    control(TextureControls::FINE_SIZE.id, "fine size", &offered([Merrill], BOUNDARY))
        .flags(&[flag("fine-size", "Fine boundary size")]),
    control(TextureControls::COARSE_SIZE.id, "coarse size", &offered([Merrill], BOUNDARY))
        .flags(&[flag("coarse-size", "Coarse boundary size")]),
    control(Noise::METHOD.id, "noise method", &offered([Merrill], Value::Choice(&[
        ("reference", "reference"),
        ("rows", "multiscale_rows"),
        ("rows-columns", "multiscale_rows_and_columns"),
    ]))).flags(&[flag("merrill-noise-method", "Merrill noise method")]),
    control(MerrillBandingControls::ENABLED.id, "banding correction", &offered([Merrill], Value::Switch)),
    control(MerrillBandingControls::METHOD.id, "banding method", &offered([Merrill], Value::Choice(&[("reference", "reference"), ("directional", "directional")])))
        .flags(&[flag("merrill-banding-method", "Merrill banding method. Turns banding correction on")
            .also(&[(MerrillBandingControls::ENABLED.id, "true")])]),
    control(MerrillBandingControls::ROWS.id, "row banding curve", &offered([Merrill], Value::Any)),
    control(MerrillBandingControls::COLUMNS.id, "column banding curve", &offered([Merrill], Value::Any)),
    control(CROP, "crop", &offered(ALL, Value::Any)),
    control(ROTATION, "rotation", &offered(ALL, Value::Any)),
];

/// The control with this id.
pub fn find(id: &str) -> Option<&'static Control> {
    CONTROLS.iter().find(|control| control.id == id)
}

/// Whether `family` offers the control `id` itself. Presets, defaults and
/// sections name controls by id, so a group such as noise reduction's is no
/// control of a family that offers only its parts.
pub fn offers_control(family: ProcessingFamily, id: &str) -> bool {
    find(id).is_some_and(|control| control.value_for(family).is_some())
}

/// Whether `family` offers an edit to the recipe field at `pointer`: a
/// control's id, a part of one or a group of them. Several photos edited
/// together share only such fields.
pub fn offers(family: ProcessingFamily, pointer: &str) -> bool {
    matching(family, pointer).next().is_some()
}

fn matching(
    family: ProcessingFamily,
    pointer: &str,
) -> impl Iterator<Item = &'static Control> + '_ {
    let within = |inner: &str, outer: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    CONTROLS.iter().filter(move |control| {
        control.value_for(family).is_some()
            && (within(pointer, control.id) || within(control.id, pointer))
    })
}

/// Shared identity for a camera choice. Calibration and recipes keep the local key.
pub fn camera_option_id<'a>(id: &str, name: &'a str) -> &'a str {
    match (id, name.trim()) {
        (_, "") => name, // Only the empty string means As Shot.
        (WHITE_BALANCE, wb) if wb.eq_ignore_ascii_case("Daylight") => "Sunlight",
        (_, name) => name,
    }
}

/// File labels and calibration tables can also disagree about capitalization.
pub(crate) fn metadata_key<'a>(
    id: &str,
    list: &'a crate::source::PropertyList,
    name: &str,
) -> Option<&'a str> {
    let shared = camera_option_id(id, name);
    list.names()
        .find(|key| key.eq_ignore_ascii_case(name))
        .or_else(|| {
            list.names()
                .find(|key| camera_option_id(id, key).eq_ignore_ascii_case(shared))
        })
}

fn camera_keys<'a>(id: &str, record: &'a MetadataSummary) -> &'a [String] {
    match find(id).and_then(|control| control.value_for(record.family)) {
        Some(Value::CameraOption(options)) => options(&record.offers),
        _ => &[],
    }
}

/// Shared choices in camera order, with As Shot first.
pub fn camera_options<'a>(id: &str, record: &'a MetadataSummary) -> Vec<&'a str> {
    let keys = camera_keys(id, record);
    let mut options = Vec::with_capacity(keys.len() + 1);
    options.push(AS_SHOT);
    for key in keys {
        let name = camera_option_id(id, key);
        if !options.contains(&name) {
            options.push(name);
        }
    }
    options
}

/// Prefer a saved native key when resolving a choice on its original camera.
pub(super) fn camera_key<'a>(
    id: &str,
    record: &'a MetadataSummary,
    option: &str,
) -> Option<&'a str> {
    if option == AS_SHOT {
        return Some(AS_SHOT);
    }
    let keys = camera_keys(id, record);
    let name = camera_option_id(id, option);
    keys.iter()
        .find(|key| *key == option)
        .or_else(|| keys.iter().find(|key| camera_option_id(id, key) == name))
        .map(String::as_str)
}

/// Whether a photo's camera offers this choice. Every camera offers As Shot.
pub fn camera_offers(id: &str, record: &MetadataSummary, option: &str) -> bool {
    camera_key(id, record, option).is_some()
}

impl Control {
    /// A supported slider can be on Auto while its amount is still pending.
    pub fn automatic_number(
        &self,
        settings: &Recipe,
        record: &MetadataSummary,
        defaults: Option<&Recipe>,
    ) -> Option<(bool, Option<f32>)> {
        let Automatic::Metadata { selected, amount } = self.automatic? else {
            return None;
        };
        self.value_for(record.family)?;
        Some((selected(settings), amount(settings, record, defaults)))
    }

    /// The values `family` takes, when it offers this control.
    pub fn value_for(&self, family: ProcessingFamily) -> Option<Value> {
        self.offers
            .iter()
            .find(|(offering, _)| *offering == family)
            .map(|(_, value)| *value)
    }
}

/// The numbers `family` takes for the control `id`, when it takes numbers.
pub fn number_range(family: ProcessingFamily, id: &str) -> Option<[f32; 2]> {
    match find(id)?.value_for(family)? {
        Value::Whole(low, high) => Some([low as f32, high as f32]),
        kind => Some(kind.continuous_range()?.map(|n| n as f32)),
    }
}

/// The HSL controls on an individual band, All Colors or an Advanced range.
pub fn color_range_amount(id: &str) -> Option<[f64; 2]> {
    let color = id.strip_prefix("/photographic/color_editor/")?;
    let member = if let Some(rest) = color.strip_prefix("master/") {
        rest
    } else if let Some(rest) = color.strip_prefix("bands/") {
        rest.split_once('/')?.1
    } else {
        let (_, member) = color.strip_prefix("advanced/")?.split_once('/')?;
        if member == "smoothness" {
            let bounds = super::AdvancedColorRange::SMOOTHNESS_RANGE;
            return Some([f64::from(*bounds.start()), f64::from(*bounds.end())]);
        }
        member.strip_prefix("adjustment/")?
    };
    let bounds = match member {
        "hue" | "lightness" => super::ColorEditorControls::HUE_LIGHTNESS_RANGE,
        "saturation" => super::PerceptualControls::SATURATION_RANGE,
        _ => return None,
    };
    Some([f64::from(*bounds.start()), f64::from(*bounds.end())])
}

/// Slider bounds for compound controls and amounts that depend on other settings.
pub fn dependent_range(id: &str, settings: &Recipe) -> Option<[f64; 2]> {
    if let Some(bounds) = color_range_amount(id) {
        return Some(bounds);
    }
    if id == MerrillSpeckleControls::THRESHOLD.id {
        let bounds = settings.noise.speckles.threshold_range();
        return Some([f64::from(*bounds.start()), f64::from(*bounds.end())]);
    }
    let (axis, rest) = id.split_once("/bands/")?;
    let controls = match axis {
        id if id == MerrillBandingControls::ROWS.id => &settings.noise.banding.rows,
        id if id == MerrillBandingControls::COLUMNS.id => &settings.noise.banding.columns,
        _ => return None,
    };
    let (index, member) = rest.split_once('/')?;
    let index = index.parse::<usize>().ok()?;
    controls.bands.get(index)?;
    match member {
        "size" => {
            let bounds = controls.size_range(index);
            Some([f64::from(*bounds.start()), f64::from(*bounds.end())])
        }
        "strength" => {
            let bounds = BandingBand::STRENGTH_RANGE;
            Some([f64::from(*bounds.start()), f64::from(*bounds.end())])
        }
        _ => None,
    }
}

/// The recipe as JSON, through its text, so a value reads as the saved
/// recipe writes it: 0.7, not the nearest double to the single-precision 0.7.
fn recipe(settings: &Recipe) -> Json {
    let text = serde_json::to_string(settings).expect("settings serialize");
    serde_json::from_str(&text).expect("serialized settings read back")
}

fn read(value: Json) -> Result<Recipe> {
    let recipe: Recipe = serde_json::from_value(value)?;
    recipe.validate_values()?;
    Ok(recipe)
}

fn decode<T: serde::de::DeserializeOwned>(
    entries: &Entries,
    id: &str,
) -> std::result::Result<Option<T>, Skipped> {
    let Some(value) = entries.get(id) else {
        return Ok(None);
    };
    serde_json::from_value(value.clone())
        .map(Some)
        .map_err(|error| Skipped {
            id: id.into(),
            value: value.clone(),
            why: Why::Invalid(error.to_string()),
        })
}

/// Crop coordinates belong to the rotated photo. A turn changes both together.
#[derive(Clone, Copy)]
pub struct Framing {
    pub rotation: crate::rotation::Rotation,
    pub crop: crate::crop::Crop,
}

impl Framing {
    pub fn turned(settings: &Recipe, clockwise: bool) -> Self {
        let mut rotation = settings.rotation;
        let mut crop = settings.crop;
        rotation.turn(clockwise, &mut crop);
        Self { rotation, crop }
    }

    fn from_entries(entries: &Entries, settings: &Recipe) -> std::result::Result<Self, Skipped> {
        Ok(Self {
            rotation: decode(entries, ROTATION)?.unwrap_or(settings.rotation),
            crop: decode(entries, CROP)?.unwrap_or(settings.crop),
        })
    }

    pub fn applied_to(self, settings: &Recipe) -> (Recipe, Vec<Skipped>) {
        let mut result = settings.clone();
        let skipped = self.apply(&mut result).err().into_iter().collect();
        (result, skipped)
    }

    fn apply(self, settings: &mut Recipe) -> std::result::Result<(), Skipped> {
        self.rotation.validate().map_err(|error| Skipped {
            id: ROTATION.into(),
            value: serde_json::json!(self.rotation),
            why: Why::Invalid(error.to_string()),
        })?;
        self.crop.validate().map_err(|error| Skipped {
            id: CROP.into(),
            value: serde_json::json!(self.crop),
            why: Why::Invalid(error.to_string()),
        })?;
        settings.rotation = self.rotation;
        settings.crop = self.crop;
        Ok(())
    }
}

/// Auto keeps the manual amount stored by version 1 recipes. Leaving Auto
/// without a new amount uses the current effective EV instead.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Exposure {
    Auto { manual: f32 },
    Manual(f32),
}

impl Exposure {
    fn from_entries(
        entries: &Entries,
        settings: &Recipe,
        record: &MetadataSummary,
    ) -> std::result::Result<Self, Skipped> {
        let amount = decode(entries, EXPOSURE)?;
        let auto = decode(entries, AUTO_EXPOSURE)?;
        Ok(if auto.unwrap_or(false) {
            Self::Auto {
                manual: amount.unwrap_or(settings.exposure),
            }
        } else {
            Self::Manual(amount.unwrap_or_else(|| settings.effective_exposure(record)))
        })
    }

    /// Validate the complete choice before changing either saved field.
    fn apply(
        self,
        settings: &mut Recipe,
        record: &MetadataSummary,
    ) -> std::result::Result<(), Skipped> {
        let ev = match self {
            Self::Auto { manual } => manual,
            Self::Manual(ev) => ev,
        };
        let value = Json::from(ev);
        let kind = find(EXPOSURE).unwrap().value_for(record.family).unwrap();
        kind.check(&value)
            .and_then(|()| Recipe::validate_exposure(ev).map_err(|e| e.to_string()))
            .map_err(|why| Skipped {
                id: EXPOSURE.into(),
                value,
                why: Why::Invalid(why),
            })?;
        settings.exposure = ev;
        settings.exposure_auto = matches!(self, Self::Auto { .. });
        Ok(())
    }
}

/// A field may name part of a control (a colour channel) or several
/// controls (a bias reset). An exact ID always denotes just that control.
pub fn assignments<'a>(
    recipe: &Json,
    family: ProcessingFamily,
    fields: impl IntoIterator<Item = &'a str>,
) -> Entries {
    let mut result = Entries::new();
    for field in fields {
        if let Some(control) = find(field) {
            control.collect(recipe, family, &mut result);
        } else {
            for control in matching(family, field) {
                control.collect(recipe, family, &mut result);
            }
        }
    }
    result
}

impl Control {
    fn collect(&self, recipe: &Json, family: ProcessingFamily, result: &mut Entries) {
        if self.value_for(family).is_some() {
            if let Some(value) = recipe.pointer(self.id) {
                result.insert(self.id.into(), value.clone());
            }
        }
    }
}

/// The entries of every control the family offers and the recipe holds.
pub fn entries(settings: &Recipe, family: ProcessingFamily) -> Entries {
    let recipe = recipe(settings);
    let mut entries = Entries::new();
    for control in CONTROLS {
        control.collect(&recipe, family, &mut entries);
    }
    entries
}

/// Give a photo whose settings are `settings` each entry its family offers,
/// and return its new settings with the entries it did not take. Unsupported
/// choices leave the photo's own value intact.
pub fn apply(
    entries: &Entries,
    settings: &Recipe,
    record: &MetadataSummary,
) -> (Recipe, Vec<Skipped>) {
    let mut applied = settings.clone();
    let mut skipped = Vec::new();
    let mut refuse = |mut skip: Skipped| {
        // Report the caller's literal, before f32 rounding or filling omitted fields.
        if let Some(value) = entries.get(&skip.id) {
            skip.value = value.clone();
        }
        skipped.push(skip);
    };
    if entries.contains_key(CROP) || entries.contains_key(ROTATION) {
        if let Err(skip) =
            Framing::from_entries(entries, settings).and_then(|value| value.apply(&mut applied))
        {
            refuse(skip);
        }
    }
    if entries.contains_key(EXPOSURE) || entries.contains_key(AUTO_EXPOSURE) {
        if let Err(skip) = Exposure::from_entries(entries, settings, record)
            .and_then(|value| value.apply(&mut applied, record))
        {
            refuse(skip);
        }
    }
    let mut ordinary = entries
        .iter()
        .filter(|(id, _)| !matches!(id.as_str(), EXPOSURE | AUTO_EXPOSURE | CROP | ROTATION))
        .peekable();
    if ordinary.peek().is_none() {
        return (applied, skipped);
    }
    let settings = &applied;
    let mut recipe = recipe(settings);
    for (id, value) in ordinary.clone() {
        if let Err(why) = write(&mut recipe, id, value, record) {
            skipped.push(Skipped {
                id: id.clone(),
                value: value.clone(),
                why,
            });
        }
    }
    match read(recipe) {
        Ok(mut applied) => {
            // Choosing a preset replaces Custom. A saved recipe supplies both
            // the calibration anchor and its picked neutral explicitly.
            if entries.contains_key(WHITE_BALANCE)
                && !entries.contains_key(PICKED_NEUTRAL)
                && !skipped.iter().any(|skip| skip.id == WHITE_BALANCE)
            {
                applied.white_balance_bias.neutral = None;
            }
            (applied, skipped)
        }
        // Each entry passed its own checks, so only a combination the engine
        // refuses gets here. The photo then keeps its settings, and the
        // entries it would have taken carry the engine's reason.
        Err(error) => {
            let refused: Vec<_> = ordinary
                .filter(|(id, _)| !skipped.iter().any(|skip| &skip.id == *id))
                .map(|(id, value)| Skipped {
                    id: id.clone(),
                    value: value.clone(),
                    why: Why::Invalid(error.to_string()),
                })
                .collect();
            skipped.extend(refused);
            (settings.clone(), skipped)
        }
    }
}

/// Write one entry into `recipe`, or say why the photo does not take it.
fn write(
    recipe: &mut Json,
    id: &str,
    value: &Json,
    record: &MetadataSummary,
) -> std::result::Result<(), Why> {
    let control = find(id).ok_or(Why::Unknown)?;
    let kind = control.value_for(record.family).ok_or(Why::NotOffered)?;
    let slot = recipe
        .pointer_mut(id)
        .ok_or_else(|| invalid("a field the recipe holds"))?;
    if let Value::CameraOption(_) = kind {
        let option = value.as_str().ok_or_else(|| invalid("a name"))?;
        if let Some(key) = camera_key(id, record, option) {
            *slot = Json::from(key);
        } else if slot != value {
            return Err(Why::CameraDoesNotOffer);
        }
        return Ok(());
    }
    kind.check(value).map_err(Why::Invalid)?;
    let before = std::mem::replace(slot, value.clone());
    // A whole value is checked by reading the recipe back.
    if matches!(kind, Value::Any) {
        if let Err(error) = read(recipe.clone()) {
            *recipe.pointer_mut(id).expect("written above") = before;
            return Err(Why::Invalid(error.to_string()));
        }
    }
    Ok(())
}

fn invalid(expected: &str) -> Why {
    Why::Invalid(format!("needs {expected}"))
}

impl Value {
    fn continuous_range(self) -> Option<[f64; 2]> {
        match self {
            Self::Number(low, high) | Self::Automatic(low, high) => {
                Some([low, high].map(f64::from))
            }
            Self::Double(low, high) => Some([low, high]),
            _ => None,
        }
    }

    /// Check `value` against these values, saying what was expected.
    fn check(self, value: &Json) -> std::result::Result<(), String> {
        // Check at the field's precision so a typed 0.3 matches a 0.3f32 limit.
        let number = |low: f32, high: f32| {
            value
                .as_f64()
                .map(|number| number as f32)
                .filter(|number| number.is_finite() && (low..=high).contains(number))
                .map(drop)
                .ok_or_else(|| format!("must be {}", range(low, high)))
        };
        match self {
            Self::Number(low, high) => number(low, high),
            Self::Double(low, high) => value
                .as_f64()
                .filter(|n| n.is_finite() && (low..=high).contains(n))
                .map(drop)
                .ok_or_else(|| format!("must be in {low}..{high}")),
            Self::Automatic(low, high) if !value.is_null() => number(low, high),
            Self::Automatic(..) | Self::Any | Self::CameraOption(_) => Ok(()),
            Self::Whole(low, high) => value
                .as_u64()
                .filter(|whole| (u64::from(low)..=u64::from(high)).contains(whole))
                .map(drop)
                .ok_or_else(|| format!("must be a whole number in {low}..{high}")),
            Self::Switch => value
                .is_boolean()
                .then_some(())
                .ok_or_else(|| "must be on or off".into()),
            Self::Choice(choices) => choices
                .iter()
                .any(|(_, saved)| value.as_str() == Some(saved))
                .then_some(())
                .ok_or_else(|| format!("must be {}", spellings(choices, ", "))),
        }
    }
}

/// Check `settings` against every control: what `record`'s family offers
/// takes its values, and what it does not offer keeps the camera's default.
/// Camera options are checked against the camera where the rendering uses them.
pub(super) fn validate(settings: &Recipe, record: &MetadataSummary) -> Result<()> {
    let family = super::family(record.family);
    let camera = recipe(&super::camera_settings(record, Some(settings.rendering))?);
    let recipe = recipe(settings);
    for control in CONTROLS {
        let Some(value) = recipe.pointer(control.id) else {
            continue;
        };
        match control.value_for(record.family) {
            Some(Value::CameraOption(_)) => {}
            Some(kind) => kind.check(value).map_err(|error| {
                format!(
                    "{} {error} on {} cameras",
                    capitalized(control.label),
                    family.name()
                )
            })?,
            None => {
                if camera
                    .pointer(control.id)
                    .is_some_and(|default| default != value)
                {
                    return Err(format!(
                        "{} is not available on {} cameras",
                        capitalized(control.label),
                        family.name()
                    )
                    .into());
                }
            }
        }
    }
    Ok(())
}

fn capitalized(label: &str) -> String {
    let mut chars = label.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A flag the table offers, and whether it was the `--no-` form.
pub struct Use {
    pub control: &'static Control,
    pub flag: &'static Flag,
    pub negated: bool,
}

/// The flag `arg` names, such as `--contrast` or `--no-despeckle`.
pub fn lookup(arg: &str) -> Option<Use> {
    let name = arg.strip_prefix("--")?;
    let find = |name: &str| {
        CONTROLS.iter().find_map(|control| {
            let flag = control.flags.iter().find(|flag| flag.name == name)?;
            Some((control, flag))
        })
    };
    if let Some((control, flag)) = find(name) {
        return Some(Use {
            control,
            flag,
            negated: false,
        });
    }
    let (control, flag) = find(name.strip_prefix("no-")?)?;
    control.has_off_form(flag).then_some(Use {
        control,
        flag,
        negated: true,
    })
}

impl Control {
    /// Switches are named alone, with a `--no-` form.
    fn has_off_form(&self, flag: &Flag) -> bool {
        match flag.form {
            Form::Value => matches!(self.widest(), Value::Switch),
            Form::Custom { .. } => false,
        }
    }

    /// The values any family takes, so a flag is checked before any photo's
    /// family is known. Each photo then takes only its own family’s values.
    fn widest(&self) -> Value {
        let (_, first) = self.offers[0];
        self.offers[1..]
            .iter()
            .fold(first, |widest, (_, value)| match (widest, *value) {
                (Value::Number(a, b), Value::Number(c, d)) => Value::Number(a.min(c), b.max(d)),
                (Value::Double(a, b), Value::Double(c, d)) => Value::Double(a.min(c), b.max(d)),
                (Value::Automatic(a, b), Value::Automatic(c, d)) => {
                    Value::Automatic(a.min(c), b.max(d))
                }
                (Value::Whole(a, b), Value::Whole(c, d)) => Value::Whole(a.min(c), b.max(d)),
                (widest, _) => widest,
            })
    }
}

impl Use {
    pub fn takes_value(&self) -> bool {
        !self.control.has_off_form(self.flag)
    }

    /// The entries this flag gives with `value`, its text when it takes one.
    /// A value no family takes is refused here, and each photo's family
    /// checks its own values when the entries are applied.
    pub fn entries(&self, value: Option<&str>) -> Result<Given> {
        let (flag, id) = (self.flag.name, self.control.id);
        let text = || -> Result<&str> {
            value.ok_or_else(|| format!("missing value for --{flag}").into())
        };
        let mut entries = match self.flag.form {
            Form::Custom { parse, .. } => {
                parse(text()?).map_err(|error| format!("--{flag}: {error}"))?
            }
            Form::Value => vec![(id, parse(self.control.widest(), self.negated, text, flag)?)],
        };
        for (other, value) in self.flag.also {
            entries.push((other, serde_json::from_str(value)?));
        }
        for (id, value) in &entries {
            check_somewhere(id, value).map_err(|error| format!("--{flag} {error}"))?;
        }
        Ok(entries)
    }
}

/// A control's own value from its flag, `--flag` alone or `--no-flag` for
/// a switch and `text` for the rest.
fn parse<'a>(
    kind: Value,
    negated: bool,
    text: impl FnOnce() -> Result<&'a str>,
    flag: &str,
) -> Result<Json> {
    let number = |text: &str| -> Result<Json> {
        // The destination may be f64, as it is for camera tone.
        text.parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Json::Number)
            .ok_or_else(|| format!("--{flag} must be a number").into())
    };
    Ok(match kind {
        Value::Switch => Json::Bool(!negated),
        Value::CameraOption(_) => Json::from(text()?),
        Value::Number(..) | Value::Double(..) => number(text()?)?,
        Value::Automatic(..) => match text()? {
            "auto" => Json::Null,
            text => number(text)?,
        },
        Value::Whole(..) => Json::from(
            text()?
                .parse::<u32>()
                .map_err(|_| format!("--{flag} must be a whole number"))?,
        ),
        Value::Choice(choices) => {
            let text = text()?;
            let (_, saved) = choices
                .iter()
                .find(|(spelling, _)| *spelling == text)
                .ok_or_else(|| format!("--{flag} must be {}", spellings(choices, ", ")))?;
            Json::from(*saved)
        }
        Value::Any => return Err(format!("--{flag} needs an on-off or custom form").into()),
    })
}

/// Check `value` against the values some family takes for `id`.
fn check_somewhere(id: &str, value: &Json) -> std::result::Result<(), String> {
    let control = find(id).ok_or_else(|| format!("names no control {id}"))?;
    match control.widest() {
        // A whole value is checked by the recipe's own checks.
        Value::Any => {
            let mut recipe = recipe(&Recipe::default());
            *recipe
                .pointer_mut(id)
                .ok_or_else(|| format!("names no recipe field {id}"))? = value.clone();
            read(recipe).map(drop).map_err(|error| error.to_string())
        }
        widest => widest.check(value),
    }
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

/// Help lines for every flag, generated from the table.
pub fn help() -> String {
    let mut lines = Vec::new();
    for control in CONTROLS {
        for flag in control.flags {
            let form = match (flag.form, control.widest()) {
                (Form::Custom { form, .. }, _) => Some(form.into()),
                (Form::Value, Value::Switch) => None,
                (Form::Value, Value::CameraOption(_)) => Some("NAME".into()),
                (Form::Value, Value::Number(low, high)) => Some(numbers(low, high)),
                (Form::Value, Value::Double(low, high)) => Some(format!("{low}..{high}")),
                (Form::Value, Value::Whole(low, high)) => Some(format!("{low}..{high}")),
                (Form::Value, Value::Automatic(low, high)) => {
                    Some(format!("auto|{}", numbers(low, high)))
                }
                (Form::Value, Value::Choice(choices)) => Some(spellings(choices, "|")),
                (Form::Value, _) => Some("VALUE".into()),
            };
            let usage = match form {
                Some(form) => format!("--{} {form}", flag.name),
                None => format!("--{0}, --no-{0}", flag.name),
            };
            if usage.len() < HELP_COLUMN {
                lines.push(format!("  {usage:<HELP_COLUMN$} {}", flag.help));
            } else {
                lines.push(format!("  {usage}\n  {:HELP_COLUMN$} {}", "", flag.help));
            }
        }
    }
    lines.join("\n")
}

/// A number range's value form in help.
fn numbers(low: f32, high: f32) -> String {
    match (low.is_finite(), high.is_finite()) {
        (true, true) => format!("{low}..{high}"),
        (true, false) => format!("{low}.."),
        _ => "N".into(),
    }
}

/// Where help descriptions start, after the flag and its value form.
const HELP_COLUMN: usize = 32;

/// A finite number for a custom flag, whose own checks come later.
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

fn mono_mix(text: &str) -> Result<Given> {
    let mix = super::MonochromeControls::normalized_mix(floats(text)?)?;
    Ok(vec![(MONOCHROME_MIX.id, serde_json::to_value(mix)?)])
}

fn haze_color(text: &str) -> Result<Given> {
    let shadow = match text {
        "auto" => None,
        _ => Some(floats::<3>(text)?),
    };
    Ok(vec![("/dehaze/shadow", serde_json::to_value(shadow)?)])
}

fn color_sensitivity(text: &str) -> Result<Given> {
    let editor = super::ColorEditorControls::from_lightness(floats(text)?);
    Ok(vec![(
        "/photographic/color_editor/bands",
        serde_json::to_value(editor.bands)?,
    )])
}

fn sharpen(text: &str) -> Result<Given> {
    let amount = match text {
        "auto" => None,
        "off" => return Ok(vec![(Sharpening::ENABLED.id, Json::Bool(false))]),
        _ => Some(finite(text)?),
    };
    Ok(vec![(
        Sharpening::CAMERA_AMOUNT.id,
        serde_json::to_value(amount)?,
    )])
}

fn highlight_mode(text: &str) -> Result<Given> {
    let mode = |mode: &str| ("/highlight_mode", Json::from(mode));
    let approach = |approach: &str| ("/color_field/approach", Json::from(approach));
    Ok(match text {
        "classic" => vec![mode("classic")],
        "color-field-local" => vec![mode("color_field"), approach("local_gradient")],
        "color-field-global" => vec![mode("color_field"), approach("faithful")],
        _ => return Err("must be classic, color-field-local or color-field-global".into()),
    })
}

#[cfg(test)]
#[path = "controls_test.rs"]
mod tests;
