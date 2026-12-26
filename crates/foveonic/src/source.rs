//! Owns original sensor storage layouts and typed camera metadata.
//!
//! Adapted from the reference implementation's source types and camera checks.

use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Completed source-load boundaries, observed without changing decoded samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadStage {
    FileRead,
    Decoded,
}

pub use crate::capture_metadata::CaptureFacts;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Capture compensation components. Net includes the dial and any bracket offset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct CaptureExposureCompensation {
    pub dial: Option<f64>,
    pub bracket: Option<f64>,
    pub net: Option<f64>,
}
impl CaptureExposureCompensation {
    /// Read EV components without guessing an unknown bracket offset.
    pub fn from_properties(properties: &BTreeMap<String, String>) -> Self {
        let number = |key: &str| {
            // Keep the recorded decimal exactly; processing applies it as an f32 gain.
            properties.get(key)?.trim().parse::<f64>().ok().filter(|v| {
                let gain = (-(*v as f32)).exp2();
                v.is_finite() && gain.is_finite() && gain > 0.
            })
        };
        let dial = number("EXPCOMP").or_else(|| number("EXIF_EXPOSURE_BIAS"));
        let net = number("EXPNET");
        let bracketed = properties
            .get("BRACKET")
            .is_some_and(|v| !v.trim().is_empty());
        let bracket = match (net, dial) {
            // Subtract in f32, as processing does, so the bracket gain stays bit-identical.
            (Some(net), Some(dial)) => Some(f64::from(net as f32 - dial as f32)),
            (_, Some(_)) if !bracketed => Some(0.),
            _ => None,
        };
        Self {
            dial,
            bracket,
            net: net.or_else(|| (!bracketed).then_some(dial).flatten()),
        }
    }
}

/// Select exactly one set of capture components for automatic exposure compensation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoExposureCompensation {
    Bracket,
    Dial,
    #[default]
    Both,
}
impl AutoExposureCompensation {
    /// Auto applies zero stops when the capture lacks the selected compensation.
    pub fn exposure_ev(self, values: CaptureExposureCompensation) -> f32 {
        self.inverse(values).unwrap_or(0.)
    }

    /// Inverse EV for the selected components, or None if unavailable or unrepresentable.
    pub fn inverse(self, values: CaptureExposureCompensation) -> Option<f32> {
        let inverse = -match self {
            Self::Bracket => values.bracket,
            Self::Dial => values.dial,
            Self::Both => values.net,
        }?;
        let inverse = inverse as f32;
        let gain = inverse.exp2();
        (inverse.is_finite() && gain.is_finite() && gain > 0.).then_some(if inverse == 0. {
            0.
        } else {
            inverse
        })
    }
}

const SENSOR_WIDTH: usize = 4928;
const SENSOR_HEIGHT: usize = 3264;

/// Processing selection belongs to input and recipes, never pixel operations.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum ProcessingFamily {
    Merrill,
    Classic,
    Quattro,
}

impl ProcessingFamily {
    /// Every family, oldest sensor generation first.
    pub const ALL: [Self; 3] = [Self::Classic, Self::Merrill, Self::Quattro];

    /// Identify processing from a camera model name alone.
    pub fn from_camera_model(model: &str) -> Option<Self> {
        family(Some(model))
    }

    /// Identify processing from the lightweight capture properties before RAW decoding.
    pub fn from_properties(properties: &BTreeMap<String, String>) -> Result<Self> {
        family(properties.get("CAMMODEL").map(String::as_str))
            .ok_or_else(|| "unsupported camera family".into())
    }
}

/// Original CAMF numeric categories, retained separately from widened values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[repr(u32)]
#[serde(into = "u32")]
pub enum MatrixEncoding {
    Int16 = 0,
    Int32 = 1,
    Uint32 = 2,
    Float32 = 3,
    Uint8 = 5,
    Uint16 = 6,
}

impl From<MatrixEncoding> for u32 {
    fn from(value: MatrixEncoding) -> Self {
        value as u32
    }
}

impl TryFrom<u32> for MatrixEncoding {
    type Error = &'static str;

    fn try_from(code: u32) -> std::result::Result<Self, Self::Error> {
        match code {
            0 => Ok(Self::Int16),
            1 => Ok(Self::Int32),
            2 => Ok(Self::Uint32),
            3 => Ok(Self::Float32),
            5 => Ok(Self::Uint8),
            6 => Ok(Self::Uint16),
            _ => Err("unsupported camera matrix encoding"),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Matrix {
    pub encoding: MatrixEncoding,
    pub representation: &'static str,
    pub dimensions: Vec<usize>,
    pub values: Vec<f64>,
}

/// Preserve camera order because named color modes use it to select tone rows.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(transparent)]
pub struct PropertyList(Vec<(String, String)>);

impl PropertyList {
    pub fn new(entries: Vec<(String, String)>) -> Result<Self> {
        for (i, (name, _)) in entries.iter().enumerate() {
            if entries[..i].iter().any(|(previous, _)| previous == name) {
                return Err("duplicate camera property name".into());
            }
        }
        Ok(Self(entries))
    }

    pub fn get(&self, name: &str) -> Option<&String> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }

    pub fn index(&self, name: &str) -> Option<usize> {
        self.0.iter().position(|(key, _)| key == name)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A camera's calibration as its file records it.
#[derive(Clone, Debug, Default)]
pub struct Calibration {
    /// Version-4 processing words, distinct from camera identity and compression.
    pub processing_version: Option<[u16; 4]>,
    pub matrices: BTreeMap<String, Matrix>,
    pub lists: BTreeMap<String, PropertyList>,
}

/// A decoded photograph's record and its camera's calibration.
#[derive(Clone, Debug)]
pub struct Metadata {
    pub record: MetadataSummary,
    pub calibration: Calibration,
}

/// Processing reads calibration entries far more often than the record, so
/// they are reached through the metadata directly.
impl std::ops::Deref for Metadata {
    type Target = Calibration;

    fn deref(&self) -> &Calibration {
        &self.calibration
    }
}

/// What a format's reader hands over for one photograph.
pub(crate) struct MetadataParts {
    pub stored: [usize; 2],
    /// Clockwise degrees as the file records them.
    pub rotation: u32,
    /// The photograph size the file declares, before orientation and independent of sensor sampling.
    pub declared: Option<[u32; 2]>,
    pub properties: BTreeMap<String, String>,
    pub calibration: Calibration,
}

/// What a file records, or why it gives none.
pub type Recorded<T> = std::result::Result<T, String>;

/// One choice a file records: its own wording, and what that is read as.
#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
pub struct Choice<T> {
    /// The text the file wrote, trimmed. A choice saved as a code has none.
    pub recorded: Option<String>,
    pub value: Recorded<T>,
}

impl<T> Choice<T> {
    pub(crate) fn new(recorded: Option<&str>, value: Recorded<T>) -> Self {
        Self {
            recorded: recorded
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned),
            value,
        }
    }

    pub fn value(&self) -> Result<&T> {
        self.value.as_ref().map_err(|error| error.clone().into())
    }
}

impl Choice<String> {
    /// The name the choice is listed by, or else the file's own wording.
    pub fn shown(&self) -> Option<&str> {
        self.value.as_deref().ok().or(self.recorded.as_deref())
    }
}

/// What the camera was set to when it took the photograph, and what its file
/// saves over that.
#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
pub struct RecordedChoices {
    /// Read as the name the family's white balance choices list it by.
    pub white_balance: Choice<String>,
    /// Read as the name the family's color mode choices list it by.
    pub color_mode: Choice<String>,
    pub monochrome: Recorded<bool>,
    pub exposure_compensation: CaptureExposureCompensation,
    /// The color space the camera's own output was set to.
    pub color_space: Choice<crate::color_space::ColorSpace>,
    /// The adjustments the file saves, which a family's default settings start from.
    pub adjustments: Recorded<CaptureAdjustments>,
}

impl RecordedChoices {
    pub fn adjustments(&self) -> Result<&CaptureAdjustments> {
        self.adjustments
            .as_ref()
            .map_err(|error| error.clone().into())
    }
}

/// A camera family's part of a photograph's record, read from what the
/// file's reader found before the record exists.
pub(crate) struct FamilyRecord {
    /// The photograph on the stored samples, half-open.
    pub window: Recorded<[u32; 4]>,
    pub white_balance: Choice<String>,
    pub color_mode: Choice<String>,
    pub monochrome: Recorded<bool>,
    pub adjustments: Recorded<CaptureAdjustments>,
    pub offers: CameraOffers,
}

/// The white balances and color modes a camera offers besides As Shot, in
/// camera order. A recipe from another photo may name only these for this one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct CameraOffers {
    pub white_balances: Vec<String>,
    /// Only the modes the family renders.
    pub color_modes: Vec<String>,
}

/// `foveonic inspect` prints these fields. The photograph size is the declared
/// one, or the window's for a file that declares none.
impl Serialize for Metadata {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let extent = &self.record.extent;
        let mut fields = serializer.serialize_struct("Metadata", 8)?;
        fields.serialize_field("width", &extent.stored[0])?;
        fields.serialize_field("height", &extent.stored[1])?;
        fields.serialize_field("rotation", &extent.orientation)?;
        fields.serialize_field("processing_version", &self.processing_version)?;
        fields.serialize_field("recorded_extent", &extent.size)?;
        fields.serialize_field("properties", &self.record.properties)?;
        fields.serialize_field("matrices", &self.matrices)?;
        fields.serialize_field("lists", &self.lists)?;
        fields.end()
    }
}

/// Optional photographic choices recorded in the version-4 file header.
/// Noise and smoothness values retain the normalized reference control scale.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct CaptureAdjustments {
    pub white_balance: Option<u16>,
    pub color_mode: Option<u16>,
    pub exposure: Option<f32>,
    pub contrast: Option<f32>,
    pub shadows: Option<f32>,
    pub highlights: Option<f32>,
    pub saturation: Option<f32>,
    pub sharpness: Option<f32>,
    pub fill_light: Option<f32>,
    pub highlight_correction: Option<f32>,
    pub chroma_noise: Option<f32>,
    pub luminance_noise: Option<f32>,
    pub banding_noise: Option<f32>,
    pub smoothness: Option<f32>,
    pub mono_exposure: Option<f32>,
    pub mono_contrast: Option<f32>,
    pub mono_shadows: Option<f32>,
    pub mono_highlights: Option<f32>,
    pub mono_sharpness: Option<f32>,
    pub mono_fill_light: Option<f32>,
    pub mono_luminance_noise: Option<f32>,
    pub mono_banding_noise: Option<f32>,
    pub mono_smoothness: Option<f32>,
    /// Nonnegative RGB proportions, normalized from the saved UInt16 weights.
    pub mono_mix: Option<[f32; 3]>,
}

// The header stores unit monochrome channel gain as this UInt16 code.
const MONO_MIX_UNITY_CODE: f32 = 32768.;

impl CaptureAdjustments {
    /// The property-only capture path can resolve controls before RAW decoding.
    pub fn from_properties(properties: &BTreeMap<String, String>) -> Result<Self> {
        let number = |name: &str| -> Result<Option<f32>> {
            properties
                .get(&format!(
                    "{}{name}",
                    crate::x3f::adjustments::PROPERTY_PREFIX
                ))
                .map(|value| {
                    let value: f32 = value.parse()?;
                    if !value.is_finite() {
                        return Err("nonfinite recorded X3F adjustment".into());
                    }
                    Ok(value)
                })
                .transpose()
        };
        let preset = |name: &str| -> Result<Option<u16>> {
            properties
                .get(&format!(
                    "{}{name}",
                    crate::x3f::adjustments::PROPERTY_PREFIX
                ))
                .map(|value| value.parse().map_err(Into::into))
                .transpose()
        };
        let mix = [
            preset("MONO_MIX_RED")?,
            preset("MONO_MIX_GREEN")?,
            preset("MONO_MIX_BLUE")?,
        ];
        let mono_mix = if mix.iter().any(Option::is_some) {
            let values = mix.map(|v| v.map(f32::from).unwrap_or(MONO_MIX_UNITY_CODE / 3.));
            let sum: f32 = values.iter().sum();
            Some(if sum > 0. {
                values.map(|v| v / sum)
            } else {
                [1. / 3.; 3]
            })
        } else {
            None
        };
        Ok(Self {
            white_balance: preset("WHITE_BALANCE")?,
            color_mode: preset("COLOR_MODE")?,
            exposure: number("EXPOSURE")?,
            contrast: number("CONTRAST")?,
            shadows: number("SHADOWS")?,
            highlights: number("HIGHLIGHTS")?,
            saturation: number("SATURATION")?,
            sharpness: number("SHARPNESS")?,
            fill_light: number("FILL_LIGHT")?,
            highlight_correction: number("HIGHLIGHT_CORRECTION")?,
            chroma_noise: number("CHROMA_NOISE")?,
            luminance_noise: number("LUMINANCE_NOISE")?,
            banding_noise: number("BANDING_NOISE")?,
            smoothness: number("SMOOTHNESS")?,
            mono_exposure: number("MONO_EXPOSURE")?,
            mono_contrast: number("MONO_CONTRAST")?,
            mono_shadows: number("MONO_SHADOWS")?,
            mono_highlights: number("MONO_HIGHLIGHTS")?,
            mono_sharpness: number("MONO_SHARPNESS")?,
            mono_fill_light: number("MONO_FILL_LIGHT")?,
            mono_luminance_noise: number("MONO_LUMINANCE_NOISE")?,
            mono_banding_noise: number("MONO_BANDING_NOISE")?,
            mono_smoothness: number("MONO_SMOOTHNESS")?,
            mono_mix,
        })
    }
}

impl Metadata {
    /// Build the record from what a reader found. The camera family states
    /// the photograph's window, so a file of no family, or one whose window
    /// cannot be derived, has no metadata.
    pub(crate) fn new(parts: MetadataParts) -> Result<Self> {
        Self::of_family(ProcessingFamily::from_properties(&parts.properties)?, parts)
    }

    fn of_family(family: ProcessingFamily, parts: MetadataParts) -> Result<Self> {
        let orientation = parts.rotation % 360;
        if ![0, 90, 180, 270].contains(&orientation) {
            return Err("unsupported image orientation".into());
        }
        let stored = parts.stored.map(|side| side as u32);
        let described =
            crate::render::describe(family, &parts.properties, &parts.calibration, stored);
        let window = described.window.clone()?;
        let extent = Extent {
            stored,
            window,
            size: parts
                .declared
                .unwrap_or([window[2] - window[0], window[3] - window[1]]),
            orientation,
        };
        Ok(Self {
            record: MetadataSummary::assemble(family, extent, parts.properties, described),
            calibration: parts.calibration,
        })
    }

    /// Made-up metadata for tests and examples: no calibration, and the whole
    /// stored area as the photograph.
    pub fn synthetic(
        family: ProcessingFamily,
        stored: [u32; 2],
        properties: BTreeMap<String, String>,
    ) -> Self {
        let extent = Extent {
            stored,
            window: [0, 0, stored[0], stored[1]],
            size: stored,
            orientation: 0,
        };
        Self {
            record: MetadataSummary::made_up(family, extent, properties),
            calibration: Calibration::default(),
        }
    }

    /// Made-up metadata with this calibration, described as its family
    /// describes a file. Calibration that states no photograph area leaves
    /// the extent as it was, which is the whole stored area unless a test set
    /// another.
    ///
    /// # Panics
    ///
    /// When the calibration states a photograph area its family cannot read
    /// as a window.
    pub fn calibrated(self, calibration: Calibration) -> Self {
        let MetadataSummary {
            family,
            mut extent,
            properties,
            ..
        } = self.record;
        let described = crate::render::describe(family, &properties, &calibration, extent.stored);
        if calibration.matrix("ActiveImageArea").is_some() {
            let window = described
                .window
                .clone()
                .expect("made-up calibration states a usable photograph area");
            extent.window = window;
            extent.size = [window[2] - window[0], window[3] - window[1]];
        }
        Self {
            record: MetadataSummary::assemble(family, extent, properties, described),
            calibration,
        }
    }

    /// Describe this metadata again after its properties or calibration changed.
    pub(crate) fn redescribe(&mut self) {
        let calibration = std::mem::take(&mut self.calibration);
        *self = self.clone().calibrated(calibration);
    }

    /// Build this metadata again after a test changed its properties, stored
    /// size, calibration or orientation, with the size the file would declare.
    #[cfg(test)]
    pub(crate) fn reread(&self, declared: Option<[u32; 2]>) -> Result<Self> {
        Self::of_family(
            self.record.family,
            MetadataParts {
                stored: [self.width(), self.height()],
                rotation: self.record.extent.orientation,
                declared,
                properties: self.record.properties.clone(),
                calibration: self.calibration.clone(),
            },
        )
    }

    pub fn width(&self) -> usize {
        self.record.extent.stored[0] as usize
    }

    pub fn height(&self) -> usize {
        self.record.extent.stored[1] as usize
    }

    /// Logical metadata storage, excluding allocator and map-node overhead.
    pub fn retained_bytes(&self) -> u64 {
        let properties: usize = self
            .record
            .properties
            .iter()
            .map(|(k, v)| k.capacity() + v.capacity())
            .sum();
        let matrices: usize = self
            .matrices
            .iter()
            .map(|(k, v)| {
                k.capacity()
                    + std::mem::size_of_val(v)
                    + v.values.capacity() * std::mem::size_of::<f64>()
                    + v.dimensions.capacity() * std::mem::size_of::<usize>()
            })
            .sum();
        let lists: usize = self
            .lists
            .iter()
            .map(|(key, list)| {
                key.capacity()
                    + list
                        .0
                        .iter()
                        .map(|(name, value)| {
                            name.len() + value.capacity() + std::mem::size_of::<(String, String)>()
                        })
                        .sum::<usize>()
            })
            .sum();
        (std::mem::size_of_val(self) + properties + matrices + lists) as u64
    }
    /// Equal-resolution RGB storage used by Quattro LOW captures.
    pub(crate) fn is_quattro_low(&self) -> bool {
        self.record.family == ProcessingFamily::Quattro
            && matches!(
                [self.width(), self.height()],
                [2944, 1836] | [2944, 1888] | [3328, 2240]
            )
    }
}

impl Calibration {
    /// Made-up calibration of a camera offering these white balances and
    /// color modes, for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn offering(white_balances: &[&str], color_modes: &[&str]) -> Self {
        let list = |names: &[&str]| {
            PropertyList::new(
                names
                    .iter()
                    .map(|&name| (name.into(), name.into()))
                    .collect(),
            )
            .unwrap()
        };
        Self {
            lists: [
                ("WhiteBalanceGains".into(), list(white_balances)),
                ("ColorModeCompensations".into(), list(color_modes)),
            ]
            .into(),
            ..Default::default()
        }
    }

    /// The camera's illuminants and modes, each in camera order. Classic
    /// monochrome is a separate rendering choice, and early Classic profiles
    /// have one fixed Standard mode.
    pub(crate) fn offers(&self, family: ProcessingFamily) -> CameraOffers {
        let owned = |names: Vec<&str>| names.into_iter().map(str::to_owned).collect();
        CameraOffers {
            white_balances: owned(self.white_balance_names(family)),
            color_modes: owned(self.color_mode_names(family)),
        }
    }

    pub(crate) fn white_balance_names(&self, family: ProcessingFamily) -> Vec<&str> {
        let classic = family == ProcessingFamily::Classic;
        self.white_balance_catalogue(family)
            .map(|list| {
                list.names()
                    .filter(|name| !classic || *name != "Monochrome")
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn color_mode_names(&self, family: ProcessingFamily) -> Vec<&str> {
        if let Some(list) = self.lists.get("ColorModeCompensations") {
            list.names().collect()
        } else if family == ProcessingFamily::Classic {
            vec!["Standard"]
        } else {
            Vec::new()
        }
    }

    fn white_balance_catalogue(&self, family: ProcessingFamily) -> Option<&PropertyList> {
        let classic = family == ProcessingFamily::Classic;
        let name = if classic && self.lists.contains_key("DP1_WhiteBalanceGains") {
            "DP1_WhiteBalanceGains"
        } else {
            "WhiteBalanceGains"
        };
        self.lists.get(name).or_else(|| {
            classic
                .then(|| self.lists.get("WhiteBalanceCorrections"))
                .flatten()
        })
    }

    /// Read the white balance label a file records (`WB_DESC`) as the name
    /// this file's white balance list gives that preset.
    pub(crate) fn recorded_white_balance(
        &self,
        family: ProcessingFamily,
        recorded: Option<&str>,
    ) -> Choice<String> {
        let value = (|| {
            let recorded = recorded
                .ok_or("missing recorded white balance (WB_DESC)")?
                .trim();
            // Property labels call the Sunlight preset Daylight, in every family.
            let name = if recorded.eq_ignore_ascii_case("Daylight") {
                "Sunlight"
            } else {
                recorded
            };
            self.white_balance_catalogue(family)
                .and_then(|list| {
                    list.names()
                        .find(|key| key.trim().eq_ignore_ascii_case(name))
                })
                .map(str::to_owned)
                .ok_or_else(|| format!("unavailable recorded white balance: {name}"))
        })();
        Choice::new(recorded, value)
    }

    /// Read the color mode label a file records (`CM_DESC`) as the name this
    /// file's color mode list gives it. A Classic file with neither a label
    /// nor a list has the one fixed mode.
    pub(crate) fn recorded_color_mode(
        &self,
        family: ProcessingFamily,
        recorded: Option<&str>,
    ) -> Choice<String> {
        let modes = self.lists.get("ColorModeCompensations");
        let value = (|| {
            if family == ProcessingFamily::Classic && recorded.is_none() && modes.is_none() {
                return Ok("Standard".into());
            }
            let name = recorded
                .ok_or("missing recorded color mode (CM_DESC)")?
                .trim();
            modes
                .and_then(|list| {
                    list.names()
                        .find(|key| key.trim().eq_ignore_ascii_case(name))
                })
                .map(str::to_owned)
                .ok_or_else(|| format!("unavailable recorded color mode: {name}"))
        })();
        Choice::new(recorded, value)
    }

    /// Camera matrix names are case-insensitive. Stored spelling stays intact.
    pub fn matrix(&self, name: &str) -> Option<&Matrix> {
        self.matrices
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, matrix)| matrix)
    }

    pub fn vector(&self, name: &str) -> Result<&[f64]> {
        self.matrix(name)
            .map(|m| m.values.as_slice())
            .ok_or_else(|| format!("missing CAMF matrix {name}").into())
    }

    pub fn scalar(&self, name: &str) -> Result<f64> {
        let values = self.vector(name)?;
        if values.len() != 1 {
            return Err(format!("{name} is not a scalar").into());
        }
        Ok(values[0])
    }

    pub fn fixed<const N: usize>(&self, name: &str) -> Result<[f64; N]> {
        self.vector(name)?
            .try_into()
            .map_err(|_| format!("{name} has wrong dimensions").into())
    }
}

/// Where a photograph lies on its stored samples and how it is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Extent {
    pub stored: [u32; 2],
    /// The photograph on the stored samples, half-open.
    pub window: [u32; 4],
    /// The photograph's size before orientation.
    pub size: [u32; 2],
    /// Clockwise degrees: 0, 90, 180 or 270.
    pub orientation: u32,
}

impl Extent {
    /// The size as shown, before authored rotation and crop. Rendering produces this size.
    pub fn shown(&self) -> [u32; 2] {
        let [width, height] = self.size;
        if matches!(self.orientation, 90 | 270) {
            [height, width]
        } else {
            [width, height]
        }
    }
}

/// A photograph's camera-neutral record: what browsing, planning and shared
/// code read about it. Another raw format only has to produce this.
#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
#[serde(from = "StoredSummary")]
pub struct MetadataSummary {
    pub family: ProcessingFamily,
    pub extent: Extent,
    pub choices: RecordedChoices,
    /// Every property the reader found. Capture details are resolved from
    /// it, and families read their own keys for processing.
    pub properties: BTreeMap<String, String>,
    /// Capture details resolved once from the properties.
    #[serde(skip_serializing)]
    pub capture: CaptureFacts,
    pub offers: CameraOffers,
}

/// A summary as the disk cache keeps it. The capture details are resolved
/// again from the properties when it is read. The choices are kept, because
/// naming them took the calibration.
#[derive(serde::Deserialize)]
struct StoredSummary {
    family: ProcessingFamily,
    extent: Extent,
    choices: RecordedChoices,
    properties: BTreeMap<String, String>,
    offers: CameraOffers,
}

impl From<StoredSummary> for MetadataSummary {
    fn from(stored: StoredSummary) -> Self {
        Self {
            family: stored.family,
            extent: stored.extent,
            choices: stored.choices,
            capture: CaptureFacts::from_properties(&stored.properties),
            properties: stored.properties,
            offers: stored.offers,
        }
    }
}

impl MetadataSummary {
    /// A made-up summary of a camera the properties name, with no calibration
    /// to name its recorded choices by.
    pub fn new(properties: BTreeMap<String, String>, extent: Extent) -> Result<Self> {
        Ok(Self::made_up(
            ProcessingFamily::from_properties(&properties)?,
            extent,
            properties,
        ))
    }

    fn made_up(
        family: ProcessingFamily,
        extent: Extent,
        properties: BTreeMap<String, String>,
    ) -> Self {
        let described =
            crate::render::describe(family, &properties, &Calibration::default(), extent.stored);
        Self::assemble(family, extent, properties, described)
    }

    /// The reader's facts and the family's, as one record.
    fn assemble(
        family: ProcessingFamily,
        extent: Extent,
        properties: BTreeMap<String, String>,
        described: FamilyRecord,
    ) -> Self {
        Self {
            family,
            extent,
            choices: RecordedChoices {
                white_balance: described.white_balance,
                color_mode: described.color_mode,
                monochrome: described.monochrome,
                exposure_compensation: CaptureExposureCompensation::from_properties(&properties),
                color_space: crate::color_space::ColorSpace::recorded(&properties),
                adjustments: described.adjustments,
            },
            capture: CaptureFacts::from_properties(&properties),
            properties,
            offers: described.offers,
        }
    }
}

/// Ordering of immutable samples returned by `Source::samples`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceStorage {
    /// One R, G, B triplet per sensor location.
    InterleavedRgb,
    /// One R, G, B00, B01, B10, B11 group per low-resolution cell.
    PackedRgbBluePhases,
}

/// A file identity includes its modification time, so a file without one has none.
pub(crate) const NO_MODIFICATION_TIME: &str =
    "the file has no readable modification time since 1970";

/// The disk cache's freshness contract for a source file, shared by every source loader.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Hash)]
pub struct FileIdentity {
    pub(crate) location: Vec<u8>,
    pub(crate) length: u64,
    pub(crate) modified_seconds: u64,
    pub(crate) modified_nanos: u32,
}
impl FileIdentity {
    pub fn read(path: &Path) -> Result<Self> {
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Io,
            "source.identity",
            |fields| {
                fields.str("source", &path.to_string_lossy());
            },
        );
        let canonical = crate::platform::files::canonicalize(path)?;
        let metadata = crate::platform::files::metadata(&canonical)?;
        let modified = metadata.modified.ok_or(NO_MODIFICATION_TIME)?;
        Ok(Self {
            location: canonical.as_os_str().as_encoded_bytes().to_vec(),
            length: metadata.length,
            modified_seconds: modified.as_secs(),
            modified_nanos: modified.subsec_nanos(),
        })
    }
    pub fn length(&self) -> u64 {
        self.length
    }
}

/// Stable verified file provenance, or a unique lifetime for an in-memory input.
#[derive(Clone, Debug)]
pub enum SourceOrigin {
    File(FileIdentity),
    Memory(std::sync::Arc<()>),
}
impl Default for SourceOrigin {
    fn default() -> Self {
        Self::Memory(std::sync::Arc::new(()))
    }
}
impl PartialEq for SourceOrigin {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) => a == b,
            (Self::Memory(a), Self::Memory(b)) => std::sync::Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}
impl Eq for SourceOrigin {}
impl SourceOrigin {
    pub(crate) fn allocated_bytes(&self) -> usize {
        match self {
            Self::File(identity) => identity.location.capacity(),
            Self::Memory(_) => 0,
        }
    }
}

/// Immutable source samples in their exact decoded representation.
#[derive(Debug)]
pub(crate) enum SensorSamples {
    Float(Vec<f32>),
    Unsigned(Vec<u16>),
    UnsignedPlanes([Vec<u16>; 3]),
}
impl SensorSamples {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Float(v) => v.len(),
            Self::Unsigned(v) => v.len(),
            Self::UnsignedPlanes(v) => v[0].len() * 3,
        }
    }
    fn allocated_bytes(&self) -> usize {
        match self {
            Self::Float(v) => v.capacity() * std::mem::size_of::<f32>(),
            Self::Unsigned(v) => v.capacity() * std::mem::size_of::<u16>(),
            Self::UnsignedPlanes(v) => v
                .iter()
                .map(|plane| plane.capacity() * std::mem::size_of::<u16>())
                .sum(),
        }
    }
    fn as_float(&self) -> std::borrow::Cow<'_, [f32]> {
        match self {
            Self::Float(v) => std::borrow::Cow::Borrowed(v),
            Self::Unsigned(v) => std::borrow::Cow::Owned(v.iter().map(|&x| f32::from(x)).collect()),
            Self::UnsignedPlanes(v) => std::borrow::Cow::Owned(
                v[0].iter()
                    .zip(&v[1])
                    .zip(&v[2])
                    .flat_map(|((&a, &b), &c)| [f32::from(a), f32::from(b), f32::from(c)])
                    .collect(),
            ),
        }
    }
}
impl From<Vec<f32>> for SensorSamples {
    fn from(value: Vec<f32>) -> Self {
        Self::Float(value)
    }
}

/// Whether `path` names an original this reader opens, judged by its extension in any case.
pub fn is_x3f(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("x3f"))
}

pub struct Source {
    pub(crate) origin: SourceOrigin,
    pub metadata: std::sync::Arc<Metadata>,
    /// Immutable samples in original camera code units, presented in `storage` order.
    pub(crate) pixels: SensorSamples,
    pub(crate) storage: SourceStorage,
    pub camf: Vec<u8>,
    pub(crate) timings: Vec<crate::profile::Timing>,
}

/// Decodes of the originals a check watches. Empty unless a check asks, so
/// ordinary use records nothing.
static WATCHED_DECODES: std::sync::LazyLock<crate::platform::sync::Mutex<HashMap<PathBuf, u64>>> =
    std::sync::LazyLock::new(Default::default);

/// Count from zero the decodes of each of `paths`, for checks that nothing
/// decodes a photo before the display or an export needs it.
pub fn watch_decodes(paths: &[PathBuf]) {
    let mut watched = WATCHED_DECODES.lock().unwrap();
    for path in paths {
        watched.insert(path.clone(), 0);
    }
}

/// How many times a watched original has been decoded since its watch began.
pub fn decodes(path: &Path) -> Option<u64> {
    WATCHED_DECODES.lock().unwrap().get(path).copied()
}

pub(crate) fn record_decode(path: &Path) {
    if let Some(count) = WATCHED_DECODES.lock().unwrap().get_mut(path) {
        *count += 1;
    }
}

/// Lists originals to read as shot in the camera's monochrome mode, as the
/// platform separates paths, for native checks no tracked original was shot for.
pub const MONOCHROME_CAPTURES_VARIABLE: &str = "FOVEONIC_TEST_MONOCHROME_CAPTURES";

/// Originals read as shot in the camera's monochrome mode: those the
/// environment lists and those a check adds. Empty in ordinary use, so every
/// file is read as recorded.
static MONOCHROME_CAPTURES: std::sync::LazyLock<
    crate::platform::sync::Mutex<std::collections::HashSet<PathBuf>>,
> = std::sync::LazyLock::new(|| {
    // The browser has no environment override and cannot split native paths.
    crate::platform::sync::Mutex::new(
        std::env::var_os(MONOCHROME_CAPTURES_VARIABLE)
            .iter()
            .flat_map(std::env::split_paths)
            .filter_map(|path| crate::platform::files::canonicalize(&path).ok())
            .collect(),
    )
});

/// Read each of `paths` as if its camera had been set to its monochrome mode.
/// Give each check its own copy of an original, since every read of a listed
/// path in the process is changed.
#[cfg(any(test, feature = "test-support"))]
pub fn read_as_monochrome_captures(paths: &[PathBuf]) {
    MONOCHROME_CAPTURES.lock().unwrap().extend(
        paths
            .iter()
            .map(|path| crate::platform::files::canonicalize(path).unwrap()),
    );
}

/// Write the marks a monochrome capture records into a listed original's
/// properties, then describe it again as any file is described. Classic
/// files carry no monochrome mark and are read as recorded.
pub(crate) fn mark_monochrome_capture(path: &Path, metadata: &mut Metadata) {
    {
        let captures = MONOCHROME_CAPTURES.lock().unwrap();
        if captures.is_empty()
            || !crate::platform::files::canonicalize(path)
                .is_ok_and(|path| captures.contains(&path))
        {
            return;
        }
    }
    let properties = &mut metadata.record.properties;
    // Merrill records the mode as its color-mode label; Quattro also marks it.
    match metadata.record.family {
        ProcessingFamily::Merrill => {}
        ProcessingFamily::Quattro => crate::render::mark_quattro_monochrome_capture(properties),
        ProcessingFamily::Classic => return,
    }
    properties.insert("CM_DESC".into(), "Monochrome".into());
    metadata.redescribe();
}

impl Source {
    /// Decoded codes, retained CAMF and source bookkeeping. Metadata may have
    /// other shared owners and is inventoried independently.
    pub fn retained_source_bytes(&self) -> u64 {
        (std::mem::size_of::<Self>()
            + self.pixels.allocated_bytes()
            + self.camf.capacity()
            + self.timings.capacity() * std::mem::size_of::<crate::profile::Timing>()
            + self.origin.allocated_bytes()) as u64
    }
    pub fn origin(&self) -> &SourceOrigin {
        &self.origin
    }

    /// Sample ordering presented to processing.
    pub fn storage(&self) -> SourceStorage {
        self.storage
    }

    /// Number of represented triplets or six-sample cells along each axis.
    pub fn storage_extent(&self) -> [usize; 2] {
        let divisor = match self.storage {
            SourceStorage::InterleavedRgb => 1,
            SourceStorage::PackedRgbBluePhases => 2,
        };
        [
            self.metadata.width() / divisor,
            self.metadata.height() / divisor,
        ]
    }

    /// Original camera codes ordered according to `storage()`. Compact sources
    /// are widened into an owned buffer when floating samples are requested.
    pub fn samples(&self) -> std::borrow::Cow<'_, [f32]> {
        self.pixels.as_float()
    }

    /// Keep reading separate from decoding so cached-file speed is not mistaken
    /// for decoder speed. Read time includes opening, checks, allocation, and
    /// reading all bytes. Parallel-plane timings overlap the decode total, so
    /// adding them would count the same work twice. A first process read may
    /// still hit the filesystem cache and does not establish SD-card speed.
    pub fn load_timings(&self) -> &[crate::profile::Timing] {
        &self.timings
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_progress(path, |_| {})
    }

    /// Observe file reading and complete decoding, including metadata and geometry checks.
    pub fn open_with_progress(
        path: impl AsRef<Path>,
        progress: impl Fn(LoadStage),
    ) -> Result<Self> {
        let path = path.as_ref();
        crate::input_error::read(path, || {
            crate::priority::decode_priority();
            let source = crate::x3f::read_owned(path, || progress(LoadStage::FileRead))?;
            source.validate()?;
            progress(LoadStage::Decoded);
            Ok(source)
        })
    }

    pub(crate) fn validate(&self) -> Result<()> {
        match self.metadata.record.family {
            ProcessingFamily::Merrill => {
                let extent = [self.metadata.width(), self.metadata.height()];
                let reduced = matches!(
                    (
                        self.metadata
                            .record
                            .properties
                            .get("RESOLUTION")
                            .map(String::as_str),
                        extent
                    ),
                    (Some("LOW"), [2464, 1632]) | (Some("MED"), [4928, 1632])
                );
                if extent != [SENSOR_WIDTH, SENSOR_HEIGHT] && !reduced {
                    return Err(format!(
                        "Merrill RAW resolution {}×{} is not supported yet.",
                        extent[0], extent[1]
                    )
                    .into());
                }
            }
            ProcessingFamily::Classic => {
                if !classic_extent_supported(&self.metadata) {
                    return Err("unsupported Classic RAW resolution or sensor geometry".into());
                }
            }
            ProcessingFamily::Quattro => {
                let expected = if self.metadata.is_quattro_low() {
                    SourceStorage::InterleavedRgb
                } else {
                    SourceStorage::PackedRgbBluePhases
                };
                if self.storage != expected {
                    return Err("Quattro sensor storage does not match its resolution".into());
                }
            }
        }
        if let SensorSamples::UnsignedPlanes(planes) = &self.pixels {
            if self.storage != SourceStorage::InterleavedRgb
                || planes.iter().any(|p| p.len() != planes[0].len())
            {
                return Err("source sample plane geometry mismatch".into());
            }
        }
        let [w, h] = self.storage_extent();
        let components = if self.storage == SourceStorage::PackedRgbBluePhases {
            6
        } else {
            3
        };
        if w.checked_mul(h).and_then(|v| v.checked_mul(components)) != Some(self.pixels.len()) {
            return Err("source sample geometry mismatch".into());
        }
        Ok(())
    }
}

fn classic_extent_supported(metadata: &Metadata) -> bool {
    let model = metadata
        .record
        .properties
        .get("CAMMODEL")
        .map(|m| m.trim().to_ascii_uppercase());
    let early = matches!(model.as_deref(), Some("SIGMA SD9" | "SIGMA SD10"));
    let full = if early { [2304, 1531] } else { [2688, 1792] };
    let stored = [metadata.width(), metadata.height()];
    if stored == full {
        return true;
    }
    if !matches!(
        model.as_deref(),
        Some("SIGMA SD9" | "SIGMA SD10" | "SIGMA SD14" | "SIGMA SD15")
    ) || stored.contains(&0)
        || stored[0] > full[0]
        || stored[1] > full[1]
    {
        return false;
    }
    // Reduced storage is described by each file's CAMF rectangles. The reference
    // manager selects these photograph sizes independently of that storage.
    let photograph = match metadata
        .record
        .properties
        .get("RESOLUTION")
        .map(String::as_str)
    {
        Some("MED") => {
            if early {
                [1512, 1008]
            } else {
                [1776, 1184]
            }
        }
        Some("LOW") => {
            if early {
                [1134, 756]
            } else {
                [1296, 864]
            }
        }
        _ => return false,
    };
    metadata.record.extent.size == photograph
}

fn family(model: Option<&str>) -> Option<ProcessingFamily> {
    if is_merrill(model) {
        Some(ProcessingFamily::Merrill)
    } else if matches!(
        model.map(|m| m.trim().to_ascii_uppercase()).as_deref(),
        Some(
            "SIGMA SD9"
                | "SIGMA SD10"
                | "SIGMA SD14"
                | "SIGMA SD15"
                | "SIGMA DP1"
                | "SIGMA DP1S"
                | "SIGMA DP1X"
                | "SIGMA DP2"
                | "SIGMA DP2S"
                | "SIGMA DP2X"
        )
    ) {
        Some(ProcessingFamily::Classic)
    } else if matches!(
        model.map(|m| m.trim().to_ascii_uppercase()).as_deref(),
        Some(
            "SIGMA DP0 QUATTRO"
                | "SIGMA DP1 QUATTRO"
                | "SIGMA DP2 QUATTRO"
                | "SIGMA DP3 QUATTRO"
                | "SIGMA SD QUATTRO"
                | "SIGMA SD QUATTRO H"
                | "SD QUATTRO"
                | "SD QUATTRO H"
        )
    ) {
        Some(ProcessingFamily::Quattro)
    } else {
        None
    }
}

fn is_merrill(model: Option<&str>) -> bool {
    matches!(
        model,
        Some(
            "SIGMA DP1 Merrill"
                | "SIGMA DP2 Merrill"
                | "SIGMA DP3 Merrill"
                | "SIGMA SD1 Merrill"
                | "SIGMA SD1"
        )
    )
}

#[cfg(test)]
#[path = "source_test.rs"]
mod tests;

#[cfg(test)]
impl Source {
    pub(crate) fn samples_mut(&mut self) -> &mut Vec<f32> {
        if !matches!(&self.pixels, SensorSamples::Float(_)) {
            self.pixels = SensorSamples::Float(self.samples().into_owned());
        }
        let SensorSamples::Float(samples) = &mut self.pixels else {
            unreachable!("test samples were widened")
        };
        samples
    }
}
