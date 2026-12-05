//! Owns original sensor storage layouts and typed camera metadata.
//!
//! Adapted from the reference implementation's source types and camera checks.

use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

/// Completed source-load boundaries, observed without changing decoded samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadStage {
    FileRead,
    Decoded,
}

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Capture compensation components. Net includes the dial and any bracket offset.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CaptureExposureCompensation {
    pub dial: Option<f32>,
    pub bracket: Option<f32>,
    pub net: Option<f32>,
}
impl CaptureExposureCompensation {
    /// Read EV components without guessing an unknown bracket offset.
    pub fn from_properties(properties: &BTreeMap<String, String>) -> Self {
        let number = |key: &str| {
            properties.get(key)?.trim().parse::<f32>().ok().filter(|v| {
                let gain = (-*v).exp2();
                v.is_finite() && gain.is_finite() && gain > 0.
            })
        };
        let dial = number("EXPCOMP").or_else(|| number("EXIF_EXPOSURE_BIAS"));
        let net = number("EXPNET");
        let bracketed = properties
            .get("BRACKET")
            .is_some_and(|v| !v.trim().is_empty());
        let bracket = match (net, dial) {
            (Some(net), Some(dial)) => Some(net - dial),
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
    /// Inverse EV for the selected components, or None if unavailable or unrepresentable.
    pub fn inverse(self, values: CaptureExposureCompensation) -> Option<f32> {
        let inverse = -match self {
            Self::Bracket => values.bracket,
            Self::Dial => values.dial,
            Self::Both => values.net,
        }?;
        let gain = inverse.exp2();
        (inverse.is_finite() && gain.is_finite() && gain > 0.).then_some(if inverse == 0. {
            0.
        } else {
            inverse
        })
    }
}

/// Exposure in stops that cancels all recorded capture compensation.
pub fn inverse_exposure_compensation(properties: &BTreeMap<String, String>) -> Option<f32> {
    AutoExposureCompensation::Both.inverse(CaptureExposureCompensation::from_properties(properties))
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
    /// Identify processing from the lightweight capture properties before RAW decoding.
    pub fn from_camera_model(model: &str) -> Option<Self> {
        family(Some(model))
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

#[derive(Clone, Debug, Serialize)]
pub struct Metadata {
    pub width: usize,
    pub height: usize,
    pub rotation: u32,
    /// Version-4 processing words, distinct from camera identity and compression.
    pub processing_version: Option<[u16; 4]>,
    pub properties: BTreeMap<String, String>,
    pub matrices: BTreeMap<String, Matrix>,
    pub lists: BTreeMap<String, PropertyList>,
}

/// Optional photographic choices recorded in the version-4 file header.
/// Noise and smoothness values retain the normalized reference control scale.
#[derive(Clone, Debug, Default)]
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
    /// Logical metadata storage, excluding allocator and map-node overhead.
    pub fn retained_bytes(&self) -> u64 {
        let properties: usize = self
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
            .map(|(k, list)| {
                k.capacity()
                    + list
                        .names()
                        .map(|name| {
                            name.len()
                                + list.get(name).map_or(0, String::capacity)
                                + std::mem::size_of::<(String, String)>()
                        })
                        .sum::<usize>()
            })
            .sum();
        (std::mem::size_of_val(self) + properties + matrices + lists) as u64
    }
    /// Equal-resolution RGB storage used by Quattro LOW captures.
    pub(crate) fn is_quattro_low(&self) -> bool {
        self.processing_family().ok() == Some(ProcessingFamily::Quattro)
            && matches!(
                [self.width, self.height],
                [2944, 1836] | [2944, 1888] | [3328, 2240]
            )
    }

    /// Unrotated photographic dimensions declared by the file, independent of sensor sampling.
    pub fn recorded_extent(&self) -> Option<[u32; 2]> {
        Some([
            self.properties.get("X3F_IMAGE_WIDTH")?.parse().ok()?,
            self.properties.get("X3F_IMAGE_HEIGHT")?.parse().ok()?,
        ])
    }

    /// Read saved numeric choices without substituting family defaults.
    pub fn capture_adjustments(&self) -> Result<CaptureAdjustments> {
        CaptureAdjustments::from_properties(&self.properties)
    }

    pub fn processing_family(&self) -> Result<ProcessingFamily> {
        family_of(&self.properties).ok_or_else(|| "unsupported camera family".into())
    }

    /// Camera-ordered illuminants. Classic monochrome is a separate rendering choice.
    pub fn white_balance_presets(&self) -> Vec<&str> {
        let classic = self.processing_family().ok() == Some(ProcessingFamily::Classic);
        self.white_balance_catalogue()
            .map(|list| {
                list.names()
                    .filter(|name| !classic || *name != "Monochrome")
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Camera-ordered modes, including the fixed Standard mode of early cached profiles.
    pub fn color_mode_presets(&self) -> Vec<&str> {
        if let Some(list) = self.lists.get("ColorModeCompensations") {
            list.names().collect()
        } else if self.processing_family().ok() == Some(ProcessingFamily::Classic) {
            vec!["Standard"]
        } else {
            Vec::new()
        }
    }

    fn white_balance_catalogue(&self) -> Option<&PropertyList> {
        let name = if self.processing_family().ok() == Some(ProcessingFamily::Classic)
            && self.lists.contains_key("DP1_WhiteBalanceGains")
        {
            "DP1_WhiteBalanceGains"
        } else {
            "WhiteBalanceGains"
        };
        self.lists.get(name).or_else(|| {
            (self.processing_family().ok() == Some(ProcessingFamily::Classic))
                .then(|| self.lists.get("WhiteBalanceCorrections"))
                .flatten()
        })
    }

    /// Resolve the recorded WB label to this file's canonical CAMF preset name.
    pub fn recorded_white_balance(&self) -> Result<String> {
        let recorded = self
            .properties
            .get("WB_DESC")
            .ok_or("missing recorded white balance (WB_DESC)")?
            .trim();
        // Merrill property labels call the CAMF Sunlight preset Daylight.
        let name = if recorded.eq_ignore_ascii_case("Daylight") {
            "Sunlight"
        } else {
            recorded
        };
        self.white_balance_catalogue()
            .and_then(|list| {
                list.names()
                    .find(|key| key.trim().eq_ignore_ascii_case(name))
            })
            .map(str::to_owned)
            .ok_or_else(|| format!("unavailable recorded white balance: {name}").into())
    }

    pub fn recorded_color_mode(&self) -> Result<String> {
        if self.processing_family().ok() == Some(ProcessingFamily::Classic)
            && !self.properties.contains_key("CM_DESC")
            && !self.lists.contains_key("ColorModeCompensations")
        {
            return Ok("Standard".into());
        }
        let recorded = self
            .properties
            .get("CM_DESC")
            .ok_or("missing recorded color mode (CM_DESC)")?
            .trim();
        self.recorded_preset("ColorModeCompensations", recorded, "color mode")
    }

    fn recorded_preset(&self, list: &str, name: &str, kind: &str) -> Result<String> {
        self.lists
            .get(list)
            .and_then(|list| {
                list.names()
                    .find(|key| key.trim().eq_ignore_ascii_case(name))
            })
            .map(str::to_owned)
            .ok_or_else(|| format!("unavailable recorded {kind}: {name}").into())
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

/// A photograph's metadata as read without decoding sensor data or calibration.
/// Browsing and planning read its facts here instead of interpreting property
/// keys, so another raw format only has to produce this summary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetadataSummary {
    pub family: Option<ProcessingFamily>,
    /// The size as shown: the recorded size after the file's orientation,
    /// before authored rotation and crop. Rendering produces this size.
    pub extent: Option<[u32; 2]>,
    /// Every recorded property, for display and recipe defaults.
    pub properties: BTreeMap<String, String>,
}

impl MetadataSummary {
    pub fn from_properties(properties: BTreeMap<String, String>) -> Self {
        Self {
            family: family_of(&properties),
            extent: oriented_extent(&properties),
            properties,
        }
    }
}

fn family_of(properties: &BTreeMap<String, String>) -> Option<ProcessingFamily> {
    family(properties.get("CAMMODEL").map(String::as_str))
}

fn oriented_extent(properties: &BTreeMap<String, String>) -> Option<[u32; 2]> {
    let extent: [u32; 2] = [
        properties.get("X3F_IMAGE_WIDTH")?.parse().ok()?,
        properties.get("X3F_IMAGE_HEIGHT")?.parse().ok()?,
    ];
    match properties.get("X3F_ROTATION")?.parse::<u32>().ok()? % 360 {
        0 | 180 => Some(extent),
        90 | 270 => Some([extent[1], extent[0]]),
        _ => None,
    }
}

/// Read a photograph's metadata summary without loading sensor samples or CAMF
/// calibration, so capture details appear while those are still loading.
pub fn read_metadata_summary(path: impl AsRef<Path>) -> Result<MetadataSummary> {
    read_capture_properties(path).map(MetadataSummary::from_properties)
}

pub(crate) fn read_capture_properties(path: impl AsRef<Path>) -> Result<BTreeMap<String, String>> {
    let path = path.as_ref();
    let _scope = crate::diagnostics::scope_with(
        crate::diagnostics::Category::Io,
        "source.capture_properties",
        |fields| {
            fields.str("source", &path.to_string_lossy());
        },
    );
    crate::input_error::read(path, || {
        let file = crate::platform::files::open(path)?;
        let mut file = crate::diagnostics::io::ObservedReader::new(file, "original-metadata", path);
        let properties = crate::x3f::capture::read_for_export(&mut file)?;
        file.complete();
        if family_of(&properties).is_none() {
            return Err("unsupported camera family".into());
        }
        Ok(properties)
    })
}

/// Ordering of immutable samples returned by `Source::samples`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceStorage {
    /// One R, G, B triplet per sensor location.
    InterleavedRgb,
    /// One R, G, B00, B01, B10, B11 group per low-resolution cell.
    PackedRgbBluePhases,
}

/// The existing decoded-cache freshness contract, shared by every source loader.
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
        // A chosen browser file has no location beyond the path it was registered under.
        #[cfg(target_arch = "wasm32")]
        {
            let entry = crate::platform::files::entry(path)?;
            return Ok(Self {
                location: path.as_os_str().as_encoded_bytes().to_vec(),
                length: entry.length,
                modified_seconds: entry.modified_milliseconds / 1000,
                modified_nanos: (entry.modified_milliseconds % 1000) as u32 * 1_000_000,
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let canonical = path.canonicalize()?;
            let metadata = std::fs::metadata(&canonical)?;
            let modified = metadata.modified()?.duration_since(std::time::UNIX_EPOCH)?;
            Ok(Self {
                location: canonical.as_os_str().as_encoded_bytes().to_vec(),
                length: metadata.len(),
                modified_seconds: modified.as_secs(),
                modified_nanos: modified.subsec_nanos(),
            })
        }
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

pub struct Source {
    pub(crate) origin: SourceOrigin,
    pub metadata: std::sync::Arc<Metadata>,
    /// Immutable samples in original camera code units, presented in `storage` order.
    pub(crate) pixels: SensorSamples,
    pub(crate) storage: SourceStorage,
    pub camf: Vec<u8>,
    pub(crate) timings: Vec<crate::profile::Timing>,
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
            self.metadata.width / divisor,
            self.metadata.height / divisor,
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

    /// Decode an original already held in memory, for hosts without file paths.
    pub fn from_bytes(data: Vec<u8>) -> Result<Self> {
        let source = crate::x3f::decode_bytes(data)?;
        source.validate()?;
        Ok(source)
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_progress(path, |_| {})
    }

    /// Observe file reading and complete decoding, including metadata and geometry checks.
    pub fn open_with_progress(
        path: impl AsRef<Path>,
        progress: impl Fn(LoadStage),
    ) -> Result<Self> {
        Self::open_with_original(path.as_ref(), progress).map(|(source, _)| source)
    }

    /// Cache population shares decoding, validation and progress with ordinary loading.
    pub(crate) fn open_with_original(
        path: &Path,
        progress: impl Fn(LoadStage),
    ) -> Result<(Self, Vec<u8>)> {
        crate::input_error::read(path, || {
            crate::priority::decode_priority();
            let (source, original) =
                crate::x3f::read_owned(path, || progress(LoadStage::FileRead))?;
            source.validate()?;
            progress(LoadStage::Decoded);
            Ok((source, original))
        })
    }

    pub(crate) fn validate(&self) -> Result<()> {
        match self.metadata.processing_family()? {
            ProcessingFamily::Merrill => {
                let extent = [self.metadata.width, self.metadata.height];
                let reduced = matches!(
                    (
                        self.metadata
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
        .properties
        .get("CAMMODEL")
        .map(|m| m.trim().to_ascii_uppercase());
    let early = matches!(model.as_deref(), Some("SIGMA SD9" | "SIGMA SD10"));
    let full = if early { [2304, 1531] } else { [2688, 1792] };
    let stored = [metadata.width, metadata.height];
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
    let photograph = match metadata.properties.get("RESOLUTION").map(String::as_str) {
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
    metadata.recorded_extent() == Some(photograph)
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
        Some("SIGMA DP1 Merrill" | "SIGMA DP2 Merrill" | "SIGMA DP3 Merrill" | "SIGMA SD1 Merrill")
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
