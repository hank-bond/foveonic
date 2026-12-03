//! Defines supported operations, parameter keys, typed ports, and named side outputs.

use super::DataType;
use crate::color_space::ColorSpace;
use crate::nodes::sensor::calibration::{Calibration, ColorParams, EncodeParams};
use crate::nodes::{
    color::{color_dq, pattern},
    monochrome::{Prepared as MonoPrepared, Stage as MonoStage},
    sensor::{banding, calibration, camera_repair, color_field, despeckle, highlight},
};
use crate::render::TiffColorSpace;

pub enum Operation {
    HighlightEvidence(crate::nodes::sensor::highlight_restoration::Evidence),
    PoolSignal(crate::nodes::sensor::pool::Prepared),
    /// Average disjoint sensor blocks onto an explicit working grid.
    ReduceLayers {
        prepared: crate::nodes::sensor::pool::Prepared,
        data: DataType,
    },
    ResampleRgb {
        params: EncodeParams,
        space: ColorSpace,
    },
    ImageRegion {
        prepared: crate::nodes::finish::image_region::Prepared,
        data: DataType,
        output: &'static str,
    },
    /// Publish a recipe-established linear-light interpretation without changing its codes.
    LinearCodeBase,
    /// Attach declared primaries to pre-curve linear codes without changing units.
    LinearCodeRgb {
        space: ColorSpace,
        white: u32,
    },
    CodeChannelMap(std::sync::Arc<crate::nodes::finish::code_channel_map::Prepared>),
    ChannelNoise(std::sync::Arc<crate::nodes::color::channel_noise::Prepared>),
    ExtractBlue([u32; 2]),
    BoxContrast(std::sync::Arc<crate::nodes::finish::box_contrast::Prepared>),
    ColumnGain(std::sync::Arc<crate::nodes::sensor::column_gain::Prepared>),
    CalibratedDefects(std::sync::Arc<crate::nodes::sensor::calibrated_defects::Prepared>),
    Multiscale(std::sync::Arc<crate::nodes::sensor::multiscale::Prepared>),
    ShieldNoise(std::sync::Arc<crate::nodes::sensor::shield_noise::Prepared>),
    RowGuard(std::sync::Arc<crate::nodes::sensor::row_guard::Prepared>),
    DirectionalBanding {
        stage: crate::nodes::color::directional_banding::Stage,
        prepared: std::sync::Arc<crate::nodes::color::directional_banding::Prepared>,
    },
    BluePattern(std::sync::Arc<crate::nodes::sensor::blue_pattern::Prepared>),
    Fppd(std::sync::Arc<crate::nodes::sensor::fppd::Prepared>),
    PurpleFringe(std::sync::Arc<crate::nodes::color::purple_fringe::Prepared>),
    PackedLab(crate::nodes::color::packed_lab::Prepared),
    WaveletContrast(std::sync::Arc<crate::nodes::finish::wavelet_contrast::Prepared>),
    ColorSharpen(crate::nodes::finish::color_sharpen::Params),
    ProportionalSharpen(std::sync::Arc<crate::nodes::finish::proportional_sharpen::Prepared>),
    CellGain(std::sync::Arc<crate::nodes::color::cell_gain::Prepared>),
    SpatialColorGain {
        prepared: std::sync::Arc<crate::nodes::color::spatial_color_gain::Prepared>,
        output: &'static str,
    },
    RawColorBlend(std::sync::Arc<crate::nodes::color::raw_color_blend::Prepared>),
    SectorColor(std::sync::Arc<crate::nodes::color::sector_color::Prepared>),
    ByteMaskDouble(crate::nodes::color::byte_mask_double::Params),
    MaskImage {
        params: crate::nodes::finish::mask_image::Params,
        output: &'static str,
    },
    BlueGuidedReconstruct(std::sync::Arc<crate::nodes::color::blue_guided_reconstruct::Prepared>),
    ResidualRgb {
        params: crate::nodes::color::residual_finish::Params,
        wait_for_reconstruction: bool,
    },
    ResidualDetail(crate::nodes::color::residual_finish::Params),
    Source,
    SourcePhaseCells,
    CodeCrop(std::sync::Arc<crate::nodes::finish::code_crop::Prepared>),
    EmptyDefectFlags([u32; 2]),
    TwoScaleNoise(std::sync::Arc<crate::nodes::color::two_scale_noise::Prepared>),
    PhaseExtraction(crate::nodes::sensor::phase_extraction::Params),
    PhaseGain(std::sync::Arc<crate::nodes::sensor::phase_gain::Prepared>),
    BlueRefresh(crate::nodes::sensor::blue_refresh::Params),
    HlpCalibration(std::sync::Arc<crate::nodes::sensor::hlp_calibration::Prepared>),
    OrderedBlueRepair(std::sync::Arc<crate::nodes::sensor::ordered_blue_repair::Prepared>),
    BlueMismatch(std::sync::Arc<crate::nodes::sensor::blue_mismatch::Prepared>),
    HighlightRestoration(std::sync::Arc<crate::nodes::sensor::highlight_restoration::Prepared>),
    BlueDespeckle(std::sync::Arc<crate::nodes::sensor::blue_despeckle::Prepared>),
    LumaClusters(std::sync::Arc<crate::nodes::sensor::luma_cluster::Prepared>),
    SparseRepair(std::sync::Arc<crate::nodes::sensor::sparse_repair::Prepared>),
    RgbDespeckle(std::sync::Arc<crate::nodes::sensor::rgb_despeckle::Prepared>),
    ChromaClusters(std::sync::Arc<crate::nodes::sensor::chroma_clusters::Prepared>),
    ChromaRepair {
        prepared: std::sync::Arc<crate::nodes::sensor::chroma_repair::Prepared>,
        stage: crate::nodes::sensor::chroma_repair::Stage,
    },
    RenderedInput {
        data: DataType,
    },
    FixedPointCalibration(std::sync::Arc<crate::nodes::sensor::fixed_point::Correction>),
    FixedPointColor(std::sync::Arc<crate::nodes::sensor::fixed_point::Transform>),
    ChromaSmooth(crate::nodes::color::chroma::Prepared),
    CodeChromaSmooth(crate::nodes::color::chroma::Prepared),
    SignedRepair(std::sync::Arc<crate::nodes::sensor::signed_repair::Defects>),
    SignedDespeckle(crate::nodes::sensor::signed_repair::Despeckle),
    RedDetail(crate::nodes::sensor::red_detail::Params),
    HighlightStream(crate::nodes::color::highlight_stream::Prepared),
    LogReconstruct(crate::nodes::color::log_reconstruction::Prepared),
    CodeGain(crate::nodes::color::code_gain::Prepared),
    RangeReconstruct(std::sync::Arc<crate::nodes::color::range_reconstruction::Prepared>),
    RootDetail(crate::nodes::finish::root_detail::Prepared),
    SignedLinearDetail(std::sync::Arc<crate::nodes::finish::signed_response::LinearDetail>),
    SignedPhotographic(std::sync::Arc<crate::nodes::finish::signed_response::Prepared>),
    LinearSignedResponse(std::sync::Arc<crate::nodes::finish::signed_response::Prepared>),
    LinearCodeResponse {
        prepared: std::sync::Arc<crate::nodes::finish::code_response::Prepared>,
        space: ColorSpace,
    },
    CodeResponse {
        prepared: std::sync::Arc<crate::nodes::finish::code_response::Prepared>,
        space: ColorSpace,
    },
    Black(calibration::CalibrationParams),
    Calibrate(Calibration),
    Color {
        params: ColorParams,
        /// The half-open part of its input to convert. None converts all of it.
        rectangle: Option<[u32; 4]>,
        space: ColorSpace,
    },
    Repair(std::sync::Arc<camera_repair::Prepared>),
    Despeckle(despeckle::Prepared),
    Highlights(std::sync::Arc<highlight::Prepared>),
    HighlightDensity(std::sync::Arc<highlight::Prepared>),
    ColorField(color_field::Prepared),
    Banding(banding::Description),
    Monochrome {
        stage: MonoStage,
        prepared: std::sync::Arc<MonoPrepared>,
        space: ColorSpace,
    },
    MonoTexture {
        controls: crate::noise::TextureControls,
        scale: f32,
    },
    MonoSharpen {
        amount: f32,
        space: ColorSpace,
    },
    NoiseContext(crate::noise::Parameters),
    NoiseBase(crate::noise::Parameters),
    Column {
        params: crate::noise::Parameters,
        enabled: bool,
    },
    Ratio(crate::noise::Parameters),
    Pattern {
        params: crate::noise::Parameters,
        prepared: pattern::Prepared,
    },
    Texture {
        params: crate::noise::Parameters,
        prepared: crate::nodes::color::texture::Prepared,
    },
    /// Stitches restored sensor tiles into one layer image, blending across seams.
    StitchLayers {
        params: crate::noise::Parameters,
    },
    ColorDq {
        table: color_dq::Table,
        space: ColorSpace,
    },
    Saturation {
        params: ColorParams,
        space: ColorSpace,
    },
    SharpSignal {
        space: ColorSpace,
        /// High-pass spatial scale. One preserves the established Full/Fast kernels.
        scale: f32,
    },
    Sharpen {
        amount: f32,
        space: ColorSpace,
    },
    /// Retain an image under a recipe-owned inspection name without copying it.
    ImageAlias {
        dehaze_basis: Option<crate::nodes::finish::dehaze::Basis>,
        data: DataType,
        output: &'static str,
    },
    PhotographicTone {
        params: crate::nodes::finish::photographic::Params,
        space: ColorSpace,
    },
    LinearUniversalSharpen {
        params: crate::nodes::finish::photographic::Params,
        space: ColorSpace,
    },
    ShadowNeutralGuide {
        params: crate::nodes::finish::shadow_neutralize::Params,
        space: ColorSpace,
    },
    ShadowNeutralize {
        params: crate::nodes::finish::shadow_neutralize::Params,
        space: ColorSpace,
    },
    LinearColorEditor {
        params: crate::nodes::finish::color_editor::Params,
        space: ColorSpace,
    },
    PerceptualGrade {
        params: crate::nodes::finish::perceptual_grade::Params,
        space: ColorSpace,
    },
    AdvancedColor {
        params: Box<crate::nodes::finish::advanced_color::Params>,
        space: ColorSpace,
    },
    DehazeEstimate {
        params: crate::nodes::finish::dehaze::Estimate,
        space: ColorSpace,
    },
    Dehaze {
        params: crate::nodes::finish::dehaze::Params,
        space: ColorSpace,
    },
    LinearBasis {
        rows: [[f32; 4]; 3],
        space: ColorSpace,
        data: DataType,
    },
    LinearWhiteBalance {
        rows: [[f32; 4]; 3],
        space: ColorSpace,
    },
    TransferLinearGain {
        data: DataType,
        space: ColorSpace,
    },
    LinearBrightness {
        params: crate::nodes::finish::photographic::Params,
        space: ColorSpace,
    },
    LinearLocalContrast {
        params: crate::nodes::finish::photographic::Params,
        space: ColorSpace,
    },
    AdaptiveToneGuide {
        guide: crate::nodes::finish::tone_equalizer::Guide,
        space: ColorSpace,
    },
    /// Fits the scene response from whole-photo RGB and its guide.
    AdaptiveToneFit {
        analysis: crate::nodes::finish::adaptive_tone::Params,
        curve: crate::recipe::Shared<f32>,
        space: ColorSpace,
    },
    AdaptiveTone {
        window: crate::nodes::finish::image_region::Window,
        params: crate::nodes::finish::adaptive_tone::Params,
        curve: crate::recipe::Shared<f32>,
        space: ColorSpace,
    },
    ExpandBrightnessGuide {
        guide: crate::nodes::finish::tone_equalizer::Guide,
        output: &'static str,
    },
    ToneMask {
        guide: crate::nodes::finish::tone_equalizer::Guide,
        space: ColorSpace,
    },
    TonalRanges {
        sampling: Option<crate::nodes::finish::tone_equalizer::GuideSampling>,
        window: crate::nodes::finish::image_region::Window,
        white: f32,
        controls: crate::render::TonalRanges,
        pivot: f32,
        space: ColorSpace,
    },
    Tone {
        curve: crate::recipe::Shared<f32>,
        exposure: f32,
        space: ColorSpace,
    },
    Encode {
        params: EncodeParams,
        space: ColorSpace,
        destination: TiffColorSpace,
    },
}

/// Native encoding reads only its crop. Resizing and affine sampling retain
/// their complete input until their numerical support is declared separately.
pub(super) fn native_encoding(params: &EncodeParams) -> bool {
    let [l, t, r, b] = params.crop;
    if l >= r || t >= b || params.mapping[0][3] != 0. {
        return false;
    }
    let extent = if params.source[2].is_multiple_of(180) {
        [r - l, b - t]
    } else {
        [b - t, r - l]
    };
    params.output[..2] == extent
}

impl Operation {
    /// Accounts owned parameter storage for the initial Merrill admission scope.
    /// Other prepared owners remain unestimated even when their nodes are cached.
    pub(super) fn account(&self, retained: &mut crate::recipe::RetainedBytes) -> Option<()> {
        match self {
            Self::Calibrate(prepared) => {
                prepared.grid_values.account(retained);
            }
            Self::Repair(prepared) => {
                if retained.owner(
                    prepared.clone(),
                    std::mem::size_of::<camera_repair::Prepared>(),
                ) {
                    prepared.account(retained);
                }
            }
            Self::Highlights(prepared) | Self::HighlightDensity(prepared) => {
                if retained.owner(prepared.clone(), std::mem::size_of::<highlight::Prepared>()) {
                    if let Some(flags) = &prepared.flags {
                        flags.account(retained);
                    }
                }
            }
            Self::Despeckle(prepared) => {
                retained.add_bytes(prepared.tables.capacity() * std::mem::size_of::<f32>());
            }
            Self::ColorField(prepared) => {
                retained.add_bytes(prepared.repairs.capacity() * std::mem::size_of::<u32>());
            }
            Self::Pattern { prepared, .. } => {
                retained.add_bytes(prepared.offsets.capacity() * std::mem::size_of::<u32>());
            }
            Self::ColorDq { table, .. } => {
                retained.add_bytes(table.values.capacity() * std::mem::size_of::<i32>());
            }
            Self::Tone { curve, .. }
            | Self::AdaptiveToneFit { curve, .. }
            | Self::AdaptiveTone { curve, .. } => {
                curve.account(retained);
            }
            Self::AdvancedColor { params, .. } => {
                retained.add_bytes(std::mem::size_of_val(params.as_ref()));
            }
            Self::Source
            | Self::RenderedInput { .. }
            | Self::Black(_)
            | Self::PoolSignal(_)
            | Self::ReduceLayers { .. }
            | Self::ResampleRgb { .. }
            | Self::ImageRegion { .. }
            | Self::LinearCodeBase
            | Self::LinearCodeRgb { .. }
            | Self::Color { .. }
            | Self::Banding(_)
            | Self::NoiseContext(_)
            | Self::NoiseBase(_)
            | Self::Column { .. }
            | Self::Ratio(_)
            | Self::Texture { .. }
            | Self::StitchLayers { .. }
            | Self::Saturation { .. }
            | Self::SharpSignal { .. }
            | Self::Sharpen { .. }
            | Self::ImageAlias { .. }
            | Self::PhotographicTone { .. }
            | Self::LinearUniversalSharpen { .. }
            | Self::ShadowNeutralGuide { .. }
            | Self::ShadowNeutralize { .. }
            | Self::LinearColorEditor { .. }
            | Self::PerceptualGrade { .. }
            | Self::DehazeEstimate { .. }
            | Self::Dehaze { .. }
            | Self::LinearBasis { .. }
            | Self::LinearWhiteBalance { .. }
            | Self::TransferLinearGain { .. }
            | Self::LinearBrightness { .. }
            | Self::LinearLocalContrast { .. }
            | Self::AdaptiveToneGuide { .. }
            | Self::ExpandBrightnessGuide { .. }
            | Self::ToneMask { .. }
            | Self::TonalRanges { .. }
            | Self::Encode { .. } => {}
            _ => return None,
        }
        Some(())
    }

    /// The extent of the operation's outputs, given its first input's.
    pub(crate) fn extent(&self, inherited: [u32; 2]) -> [u32; 2] {
        match self {
            Self::HighlightEvidence(prepared) => prepared.grid().output_extent(),
            Self::PoolSignal(prepared) => prepared.output_extent(),
            Self::ReduceLayers { prepared, .. } => prepared.output_extent(),
            Self::ResampleRgb { params, .. } => [params.output[0], params.output[1]],
            Self::ToneMask { guide, .. }
            | Self::AdaptiveToneGuide { guide, .. }
            | Self::ExpandBrightnessGuide { guide, .. } => guide.extent(),
            Self::ImageRegion { prepared, .. } => prepared.extent(),
            // An inverted rectangle has no extent here and is refused when it runs.
            Self::Color {
                rectangle: Some([left, top, right, bottom]),
                ..
            } => [right.saturating_sub(*left), bottom.saturating_sub(*top)],
            Self::Color {
                rectangle: None, ..
            } => inherited,
            Self::AdaptiveTone { window, .. } | Self::TonalRanges { window, .. } => window
                .output
                .map_or(inherited, |b| [b[2] - b[0], b[3] - b[1]]),
            Self::StitchLayers { params } => params.output_extent(),
            Self::NoiseContext(p) => crate::nodes::color::reconstruction::context_extent(*p),
            Self::Banding(p) => {
                let [l, t, r, b] = p.output_bounds();
                [r - l, b - t]
            }
            Self::PackedLab(p) => p.extent(),
            Self::CodeCrop(p) => p.extent(),
            Self::WaveletContrast(p) => p.extent(),
            Self::CodeChannelMap(p) => p.extent(),
            Self::ChannelNoise(p) => p.extent(),
            Self::Multiscale(p) => p.extent(),
            Self::ShieldNoise(p) => p.extent(),
            Self::RowGuard(p) => p.extent(),
            Self::ColorSharpen(p) => p.extent(),
            Self::ProportionalSharpen(p) => p.extent(),
            Self::Encode { params, .. } => [params.output[0], params.output[1]],
            Self::BlueGuidedReconstruct(p) => p.output_extent(),
            // Sources take the graph's source extent; the rest keep their input's.
            Self::LinearCodeBase
            | Self::LinearCodeRgb { .. }
            | Self::ExtractBlue(_)
            | Self::BoxContrast(_)
            | Self::ColumnGain(_)
            | Self::CalibratedDefects(_)
            | Self::DirectionalBanding { .. }
            | Self::BluePattern(_)
            | Self::Fppd(_)
            | Self::PurpleFringe(_)
            | Self::CellGain(_)
            | Self::SpatialColorGain { .. }
            | Self::RawColorBlend(_)
            | Self::SectorColor(_)
            | Self::ByteMaskDouble(_)
            | Self::MaskImage { .. }
            | Self::ResidualRgb { .. }
            | Self::ResidualDetail(_)
            | Self::Source
            | Self::SourcePhaseCells
            | Self::EmptyDefectFlags(_)
            | Self::TwoScaleNoise(_)
            | Self::PhaseExtraction(_)
            | Self::PhaseGain(_)
            | Self::BlueRefresh(_)
            | Self::HlpCalibration(_)
            | Self::OrderedBlueRepair(_)
            | Self::BlueMismatch(_)
            | Self::HighlightRestoration(_)
            | Self::BlueDespeckle(_)
            | Self::LumaClusters(_)
            | Self::SparseRepair(_)
            | Self::RgbDespeckle(_)
            | Self::ChromaClusters(_)
            | Self::ChromaRepair { .. }
            | Self::RenderedInput { .. }
            | Self::FixedPointCalibration(_)
            | Self::FixedPointColor(_)
            | Self::ChromaSmooth(_)
            | Self::CodeChromaSmooth(_)
            | Self::SignedRepair(_)
            | Self::SignedDespeckle(_)
            | Self::RedDetail(_)
            | Self::HighlightStream(_)
            | Self::LogReconstruct(_)
            | Self::CodeGain(_)
            | Self::RangeReconstruct(_)
            | Self::RootDetail(_)
            | Self::SignedLinearDetail(_)
            | Self::SignedPhotographic(_)
            | Self::LinearSignedResponse(_)
            | Self::LinearCodeResponse { .. }
            | Self::CodeResponse { .. }
            | Self::Black(_)
            | Self::Calibrate(_)
            | Self::Repair(_)
            | Self::Despeckle(_)
            | Self::Highlights(_)
            | Self::HighlightDensity(_)
            | Self::ColorField(_)
            | Self::Monochrome { .. }
            | Self::MonoTexture { .. }
            | Self::MonoSharpen { .. }
            | Self::NoiseBase(_)
            | Self::Column { .. }
            | Self::Ratio(_)
            | Self::Pattern { .. }
            | Self::Texture { .. }
            | Self::ColorDq { .. }
            | Self::Saturation { .. }
            | Self::SharpSignal { .. }
            | Self::Sharpen { .. }
            | Self::ImageAlias { .. }
            | Self::PhotographicTone { .. }
            | Self::LinearUniversalSharpen { .. }
            | Self::ShadowNeutralGuide { .. }
            | Self::ShadowNeutralize { .. }
            | Self::LinearColorEditor { .. }
            | Self::PerceptualGrade { .. }
            | Self::AdvancedColor { .. }
            | Self::DehazeEstimate { .. }
            | Self::Dehaze { .. }
            | Self::LinearBasis { .. }
            | Self::LinearWhiteBalance { .. }
            | Self::TransferLinearGain { .. }
            | Self::LinearBrightness { .. }
            | Self::LinearLocalContrast { .. }
            | Self::AdaptiveToneFit { .. }
            | Self::Tone { .. } => inherited,
        }
    }

    /// A candidate that stores only the demanded rectangle of the main output,
    /// for the operations whose reach declares one. It changes numerical
    /// storage, not the requested semantic domain.
    pub(crate) fn regional_output(
        &self,
        demands: &[(&str, super::Demand)],
    ) -> crate::source::Result<Option<Self>> {
        use super::Demand;
        match self {
            Self::AdaptiveTone {
                params,
                curve,
                space,
                window,
            } => {
                if let Some((_, Demand::Region(bounds))) = demands.first() {
                    let bounds = params.aligned_output(*bounds)?;
                    if bounds != [0, 0, params.extent()[0], params.extent()[1]] {
                        return Ok(Some(Self::AdaptiveTone {
                            params: *params,
                            curve: curve.clone(),
                            space: *space,
                            window: crate::nodes::finish::image_region::Window {
                                output: Some(bounds),
                                ..*window
                            },
                        }));
                    }
                }
                Ok(None)
            }
            Self::TonalRanges {
                sampling,
                white,
                controls,
                pivot,
                space,
                window,
            } => {
                if let Some((_, Demand::Region(bounds))) = demands.first() {
                    Ok(Some(Self::TonalRanges {
                        sampling: *sampling,
                        white: *white,
                        controls: *controls,
                        pivot: *pivot,
                        space: *space,
                        window: crate::nodes::finish::image_region::Window {
                            output: Some(*bounds),
                            ..*window
                        },
                    }))
                } else {
                    Ok(None)
                }
            }
            Self::Banding(p) => {
                if demands
                    .iter()
                    .any(|(name, demand)| *name == "banding.rows" && *demand != Demand::Unused)
                {
                    return Ok(None);
                }
                if let Some((_, Demand::Region(bounds))) =
                    demands.iter().find(|(name, _)| *name == "banding.layers")
                {
                    if *bounds != p.output_bounds() {
                        return Ok(Some(Self::Banding(p.clone().for_region(*bounds)?)));
                    }
                }
                Ok(None)
            }
            // Reach declares every other main output whole.
            Self::HighlightEvidence(_)
            | Self::PoolSignal(_)
            | Self::ReduceLayers { .. }
            | Self::ResampleRgb { .. }
            | Self::ImageRegion { .. }
            | Self::LinearCodeBase
            | Self::LinearCodeRgb { .. }
            | Self::CodeChannelMap(_)
            | Self::ChannelNoise(_)
            | Self::ExtractBlue(_)
            | Self::BoxContrast(_)
            | Self::ColumnGain(_)
            | Self::CalibratedDefects(_)
            | Self::Multiscale(_)
            | Self::ShieldNoise(_)
            | Self::RowGuard(_)
            | Self::DirectionalBanding { .. }
            | Self::BluePattern(_)
            | Self::Fppd(_)
            | Self::PurpleFringe(_)
            | Self::PackedLab(_)
            | Self::WaveletContrast(_)
            | Self::ColorSharpen(_)
            | Self::ProportionalSharpen(_)
            | Self::CellGain(_)
            | Self::SpatialColorGain { .. }
            | Self::RawColorBlend(_)
            | Self::SectorColor(_)
            | Self::ByteMaskDouble(_)
            | Self::MaskImage { .. }
            | Self::BlueGuidedReconstruct(_)
            | Self::ResidualRgb { .. }
            | Self::ResidualDetail(_)
            | Self::Source
            | Self::SourcePhaseCells
            | Self::CodeCrop(_)
            | Self::EmptyDefectFlags(_)
            | Self::TwoScaleNoise(_)
            | Self::PhaseExtraction(_)
            | Self::PhaseGain(_)
            | Self::BlueRefresh(_)
            | Self::HlpCalibration(_)
            | Self::OrderedBlueRepair(_)
            | Self::BlueMismatch(_)
            | Self::HighlightRestoration(_)
            | Self::BlueDespeckle(_)
            | Self::LumaClusters(_)
            | Self::SparseRepair(_)
            | Self::RgbDespeckle(_)
            | Self::ChromaClusters(_)
            | Self::ChromaRepair { .. }
            | Self::RenderedInput { .. }
            | Self::FixedPointCalibration(_)
            | Self::FixedPointColor(_)
            | Self::ChromaSmooth(_)
            | Self::CodeChromaSmooth(_)
            | Self::SignedRepair(_)
            | Self::SignedDespeckle(_)
            | Self::RedDetail(_)
            | Self::HighlightStream(_)
            | Self::LogReconstruct(_)
            | Self::CodeGain(_)
            | Self::RangeReconstruct(_)
            | Self::RootDetail(_)
            | Self::SignedLinearDetail(_)
            | Self::SignedPhotographic(_)
            | Self::LinearSignedResponse(_)
            | Self::LinearCodeResponse { .. }
            | Self::CodeResponse { .. }
            | Self::Black(_)
            | Self::Calibrate(_)
            | Self::Color { .. }
            | Self::Repair(_)
            | Self::Despeckle(_)
            | Self::Highlights(_)
            | Self::HighlightDensity(_)
            | Self::ColorField(_)
            | Self::Monochrome { .. }
            | Self::MonoTexture { .. }
            | Self::MonoSharpen { .. }
            | Self::NoiseContext(_)
            | Self::NoiseBase(_)
            | Self::Column { .. }
            | Self::Ratio(_)
            | Self::Pattern { .. }
            | Self::Texture { .. }
            | Self::StitchLayers { .. }
            | Self::ColorDq { .. }
            | Self::Saturation { .. }
            | Self::SharpSignal { .. }
            | Self::Sharpen { .. }
            | Self::ImageAlias { .. }
            | Self::PhotographicTone { .. }
            | Self::LinearUniversalSharpen { .. }
            | Self::ShadowNeutralGuide { .. }
            | Self::ShadowNeutralize { .. }
            | Self::LinearColorEditor { .. }
            | Self::PerceptualGrade { .. }
            | Self::AdvancedColor { .. }
            | Self::DehazeEstimate { .. }
            | Self::Dehaze { .. }
            | Self::LinearBasis { .. }
            | Self::LinearWhiteBalance { .. }
            | Self::TransferLinearGain { .. }
            | Self::LinearBrightness { .. }
            | Self::LinearLocalContrast { .. }
            | Self::AdaptiveToneGuide { .. }
            | Self::AdaptiveToneFit { .. }
            | Self::ExpandBrightnessGuide { .. }
            | Self::ToneMask { .. }
            | Self::Tone { .. }
            | Self::Encode { .. } => Ok(None),
        }
    }

    /// Tell an operation which rectangle of each input it receives. Whether
    /// it can take one is declared in its reach; only operations that read
    /// their rectangle need their parameters moved onto it.
    pub(crate) fn take_input_windows(
        &mut self,
        storage: &[Option<[u32; 4]>],
    ) -> crate::source::Result<()> {
        use super::Window;
        let reach = self.reach();
        let mut kept = None;
        for (input, bounds) in reach.inputs.iter().zip(storage) {
            match (input.window, bounds) {
                (_, None) => {}
                (Window::Whole, Some(_)) => {
                    return Err("operation requires whole input storage".into())
                }
                (Window::Reads, Some(_)) => {}
                (Window::Keeps, Some(bounds)) => {
                    if kept.is_some_and(|kept| kept != *bounds) {
                        return Err("inputs kept together require one rectangle".into());
                    }
                    kept = Some(*bounds);
                }
            }
        }
        let Some(bounds) = storage.first().copied().flatten() else {
            return Ok(());
        };
        match self {
            Self::ToneMask { guide, .. } => *guide = guide.with_input_bounds(bounds)?,
            Self::ImageRegion { prepared, .. } => *prepared = prepared.with_input_bounds(bounds)?,
            Self::TonalRanges {
                window, sampling, ..
            } => {
                if let Some(mapping) = sampling {
                    *mapping = mapping.with_input_origin([bounds[0], bounds[1]]);
                }
                window.input = Some(bounds);
            }
            Self::Color {
                rectangle: Some(rectangle),
                ..
            } => {
                if rectangle[0] < bounds[0]
                    || rectangle[1] < bounds[1]
                    || rectangle[2] > bounds[2]
                    || rectangle[3] > bounds[3]
                {
                    return Err("color conversion rectangle exceeds its available input".into());
                }
                *rectangle = std::array::from_fn(|i| rectangle[i] - bounds[i % 2]);
            }
            Self::Encode { params, .. } => {
                if params.crop[0] < bounds[0]
                    || params.crop[1] < bounds[1]
                    || params.crop[2] > bounds[2]
                    || params.crop[3] > bounds[3]
                {
                    return Err("encoding crop exceeds its available RGB input".into());
                }
                params.source[..2].copy_from_slice(&[bounds[2] - bounds[0], bounds[3] - bounds[1]]);
                params.crop = std::array::from_fn(|i| params.crop[i] - bounds[i % 2]);
            }
            Self::NoiseBase(p) => *p = p.with_input_bounds(bounds)?,
            Self::Column { params, .. } => *params = params.with_input_bounds(bounds)?,
            // A whole-frame colour conversion keeps its input's rectangle.
            Self::Color {
                rectangle: None, ..
            } => {}
            // The rest keep their input's rectangle, or take none.
            Self::HighlightEvidence(_)
            | Self::PoolSignal(_)
            | Self::ReduceLayers { .. }
            | Self::ResampleRgb { .. }
            | Self::LinearCodeBase
            | Self::LinearCodeRgb { .. }
            | Self::CodeChannelMap(_)
            | Self::ChannelNoise(_)
            | Self::ExtractBlue(_)
            | Self::BoxContrast(_)
            | Self::ColumnGain(_)
            | Self::CalibratedDefects(_)
            | Self::Multiscale(_)
            | Self::ShieldNoise(_)
            | Self::RowGuard(_)
            | Self::DirectionalBanding { .. }
            | Self::BluePattern(_)
            | Self::Fppd(_)
            | Self::PurpleFringe(_)
            | Self::PackedLab(_)
            | Self::WaveletContrast(_)
            | Self::ColorSharpen(_)
            | Self::ProportionalSharpen(_)
            | Self::CellGain(_)
            | Self::SpatialColorGain { .. }
            | Self::RawColorBlend(_)
            | Self::SectorColor(_)
            | Self::ByteMaskDouble(_)
            | Self::MaskImage { .. }
            | Self::BlueGuidedReconstruct(_)
            | Self::ResidualRgb { .. }
            | Self::ResidualDetail(_)
            | Self::Source
            | Self::SourcePhaseCells
            | Self::CodeCrop(_)
            | Self::EmptyDefectFlags(_)
            | Self::TwoScaleNoise(_)
            | Self::PhaseExtraction(_)
            | Self::PhaseGain(_)
            | Self::BlueRefresh(_)
            | Self::HlpCalibration(_)
            | Self::OrderedBlueRepair(_)
            | Self::BlueMismatch(_)
            | Self::HighlightRestoration(_)
            | Self::BlueDespeckle(_)
            | Self::LumaClusters(_)
            | Self::SparseRepair(_)
            | Self::RgbDespeckle(_)
            | Self::ChromaClusters(_)
            | Self::ChromaRepair { .. }
            | Self::RenderedInput { .. }
            | Self::FixedPointCalibration(_)
            | Self::FixedPointColor(_)
            | Self::ChromaSmooth(_)
            | Self::CodeChromaSmooth(_)
            | Self::SignedRepair(_)
            | Self::SignedDespeckle(_)
            | Self::RedDetail(_)
            | Self::HighlightStream(_)
            | Self::LogReconstruct(_)
            | Self::CodeGain(_)
            | Self::RangeReconstruct(_)
            | Self::RootDetail(_)
            | Self::SignedLinearDetail(_)
            | Self::SignedPhotographic(_)
            | Self::LinearSignedResponse(_)
            | Self::LinearCodeResponse { .. }
            | Self::CodeResponse { .. }
            | Self::Black(_)
            | Self::Calibrate(_)
            | Self::Repair(_)
            | Self::Despeckle(_)
            | Self::Highlights(_)
            | Self::HighlightDensity(_)
            | Self::ColorField(_)
            | Self::Banding(_)
            | Self::Monochrome { .. }
            | Self::MonoTexture { .. }
            | Self::MonoSharpen { .. }
            | Self::NoiseContext(_)
            | Self::Ratio(_)
            | Self::Pattern { .. }
            | Self::Texture { .. }
            | Self::StitchLayers { .. }
            | Self::ColorDq { .. }
            | Self::Saturation { .. }
            | Self::SharpSignal { .. }
            | Self::Sharpen { .. }
            | Self::ImageAlias { .. }
            | Self::PhotographicTone { .. }
            | Self::LinearUniversalSharpen { .. }
            | Self::ShadowNeutralGuide { .. }
            | Self::ShadowNeutralize { .. }
            | Self::LinearColorEditor { .. }
            | Self::PerceptualGrade { .. }
            | Self::AdvancedColor { .. }
            | Self::DehazeEstimate { .. }
            | Self::Dehaze { .. }
            | Self::LinearBasis { .. }
            | Self::LinearWhiteBalance { .. }
            | Self::TransferLinearGain { .. }
            | Self::LinearBrightness { .. }
            | Self::LinearLocalContrast { .. }
            | Self::AdaptiveToneGuide { .. }
            | Self::AdaptiveToneFit { .. }
            | Self::AdaptiveTone { .. }
            | Self::ExpandBrightnessGuide { .. }
            | Self::Tone { .. } => {}
        }
        Ok(())
    }

    /// Let each processing stage decide which settings affect its result.
    /// Track inputs separately for each output so side outputs can be reused safely.
    pub(crate) fn key(&self, output: &str) -> crate::recipe::Key {
        use crate::{noise::RecipeStage as N, recipe::Key};
        let key = match self {
            Self::HighlightEvidence(p) => p.key(),
            Self::PoolSignal(p) => p.key(),
            Self::ReduceLayers { prepared, data } => {
                prepared.key().slice(format!("{data:?}").as_bytes())
            }
            Self::ResampleRgb { params, space } => Key::pod(params).with(&(*space as u32)),
            Self::ImageRegion {
                prepared,
                data,
                output,
            } => prepared
                .key()
                .slice(format!("{data:?}").as_bytes())
                .slice(output.as_bytes()),
            Self::LinearBasis { rows, .. } => Key::pod(rows),
            Self::LinearWhiteBalance { rows, .. } => Key::pod(rows),
            Self::LinearCodeBase => Key::default(),
            Self::LinearCodeRgb { white, .. } => Key::default().with(white),
            Self::BoxContrast(p) => p.key(),
            Self::ColumnGain(p) => p.key(),
            Self::BluePattern(p) => p.key(),
            Self::CalibratedDefects(p) => p.key(),
            Self::Multiscale(p) => p.key(),
            Self::ShieldNoise(p) => p.key(),
            Self::RowGuard(p) => p.key(),
            Self::DirectionalBanding { stage, prepared } => prepared.key(*stage),
            Self::Fppd(p) => p.key(),
            Self::PurpleFringe(p) => p.key(),
            Self::PackedLab(p) => p.key(),
            Self::WaveletContrast(p) => p.key(),
            Self::CodeChannelMap(p) => p.key(),
            Self::ChannelNoise(p) => p.key(),
            Self::ExtractBlue(extent) => Key::pod(extent),
            Self::ColorSharpen(p) => p.key(),
            Self::ProportionalSharpen(p) => p.key(),
            Self::CellGain(prepared) => prepared.key(),
            Self::EmptyDefectFlags(extent) => Key::pod(extent),
            Self::CodeCrop(p) => p.key(),
            Self::SpatialColorGain { prepared, .. } => prepared.key(),
            Self::RawColorBlend(prepared) => prepared.key(),
            Self::SectorColor(prepared) => prepared.key(),
            Self::Source | Self::SourcePhaseCells | Self::RenderedInput { .. } => Key::default(),
            Self::SharpSignal { scale, .. } => Key::pod(scale),
            Self::ByteMaskDouble(p) => p.key(),
            Self::MaskImage { params, .. } => params.key(),
            Self::BlueGuidedReconstruct(p) => p.key(),
            Self::ResidualRgb { params, .. } => params.rgb_key(),
            Self::ResidualDetail(p) => p.detail_key(),
            Self::PhaseExtraction(p) => p.key(),
            Self::PhaseGain(p) => p.key(),
            Self::BlueRefresh(p) => p.key(),
            Self::HlpCalibration(p) => p.key(),
            Self::OrderedBlueRepair(p) => p.key(),
            Self::BlueMismatch(p) => p.key(),
            Self::HighlightRestoration(p) => p.key(),
            Self::TwoScaleNoise(p) => p.key(),
            Self::BlueDespeckle(p) => p.key(),
            Self::LumaClusters(p) => p.key(),
            Self::SparseRepair(p) => p.key(),
            Self::RgbDespeckle(p) => p.key(),
            Self::ChromaClusters(p) => p.key(),
            Self::ChromaRepair { prepared, stage } => {
                let stage = match stage {
                    crate::nodes::sensor::chroma_repair::Stage::Single => 0_u32,
                    crate::nodes::sensor::chroma_repair::Stage::General => 1_u32,
                };
                prepared.key().join(Key::pod(&stage))
            }
            Self::FixedPointCalibration(p) => p.key(),
            Self::FixedPointColor(p) => p.key(),
            Self::RangeReconstruct(p) => p.key(),
            Self::ChromaSmooth(p) | Self::CodeChromaSmooth(p) => p.key(),
            Self::RootDetail(p) => p.key(),
            Self::LogReconstruct(p) => p.key(),
            Self::CodeGain(p) => p.key(),
            Self::HighlightStream(p) => Key::default()
                .with(&p.extent)
                .with(&p.fix)
                .with(&p.apriori)
                .with(&p.scaled)
                .with(&(p.bulb as u32)),
            Self::SignedRepair(p) => p.key(),
            Self::SignedDespeckle(p) => p.key(),
            Self::RedDetail(p) => Key::pod(p),
            Self::SignedLinearDetail(p) => p.key(),
            Self::SignedPhotographic(p) | Self::LinearSignedResponse(p) => p.key(),
            Self::LinearCodeResponse { prepared, .. } => prepared.key(),
            Self::CodeResponse { prepared, space } => prepared.key().with(&(*space as u32)),
            Self::Black(p) => Key::pod(p),
            Self::Calibrate(p) => p.key(),
            Self::Color {
                params,
                rectangle: Some(rectangle),
                ..
            } => Key::pod(params).with(rectangle),
            Self::Color { params, .. } | Self::Saturation { params, .. } => Key::pod(params),
            Self::Repair(p) => p.key(),
            Self::Despeckle(p) => p.key(),
            Self::Highlights(p) | Self::HighlightDensity(p) => p.key(),
            Self::ColorField(p) => p.key(),
            Self::Banding(p) => p.key(),
            Self::Monochrome {
                stage, prepared, ..
            } => prepared.key(*stage),
            Self::MonoSharpen { amount, .. } => Key::pod(amount),
            Self::NoiseContext(p) => p.full_frame().key(N::Base),
            Self::NoiseBase(p) => p.key(N::Base),
            Self::Column { params, enabled } => params.key(N::Column).with(&u32::from(*enabled)),
            Self::Ratio(p) => p.key(N::Ratio),
            Self::Pattern { params, prepared } => params.key(N::Geometry).join(prepared.key()),
            Self::Texture { params, prepared } => params.key(N::Texture).join(prepared.key()),
            Self::StitchLayers { params } => params.key(N::Geometry).with(&params.region),
            Self::ColorDq { table, .. } => table.key(),
            Self::Sharpen { amount, .. } => Key::pod(amount),
            Self::LinearColorEditor { params, .. } => params.key(),
            Self::ShadowNeutralize { params, .. } => params.key(),
            Self::ShadowNeutralGuide { params, .. } => params.guide_key(),
            Self::PerceptualGrade { params, .. } => params.key(),
            Self::AdvancedColor { params, .. } => params.key(),
            Self::DehazeEstimate { params, .. } => params.key(),
            Self::Dehaze { params, .. } => params.key(),
            Self::MonoTexture { controls: c, scale } => {
                Key::pod(&[c.fine, c.coarse, c.fine_size, c.coarse_size, *scale])
            }
            Self::ImageAlias { dehaze_basis, .. } => {
                dehaze_basis.map_or_else(Key::default, |b| b.key())
            }
            Self::TransferLinearGain { .. } => Key::default(),
            Self::PhotographicTone { params, .. }
            | Self::LinearBrightness { params, .. }
            | Self::LinearLocalContrast { params, .. }
            | Self::LinearUniversalSharpen { params, .. } => params.key(),
            Self::AdaptiveToneGuide { guide, .. }
            | Self::ToneMask { guide, .. }
            | Self::ExpandBrightnessGuide { guide, .. } => guide.key(),
            Self::AdaptiveToneFit {
                analysis, curve, ..
            } => analysis.key().join(curve.key()),
            Self::AdaptiveTone {
                window,
                params,
                curve,
                ..
            } => window.key(params.key().join(curve.key())),
            Self::TonalRanges {
                sampling,
                window,
                controls,
                pivot,
                white,
                ..
            } => {
                let key = Key::pod(&controls.amounts()).with(pivot).with(white);
                window.key(if let Some(sampling) = sampling {
                    key.join(sampling.key())
                } else {
                    key
                })
            }
            Self::Tone {
                curve, exposure, ..
            } => Key::pod(exposure).join(curve.key()),
            Self::Encode {
                params,
                destination,
                ..
            } => Key::pod(params).with(&(*destination as u32)),
        };
        // Compact tile buffers depend on their window. Only projected images
        // also depend on the physical output rectangle within those tiles.
        match self {
            Self::NoiseBase(p) if matches!(output, "noise.layers" | "noise.edges") => {
                key.with(&p.region)
            }
            Self::Column { params, .. } if output == "column.layers" => key.with(&params.region),
            Self::DirectionalBanding { prepared, .. } if output == "column.layers" => {
                key.with(&prepared.params().region)
            }
            Self::Ratio(p) if output == "detail.raw-ratio" => key.with(&p.region),
            Self::Pattern { params, .. } if matches!(output, "detail.ratio" | "pattern.mask") => {
                key.with(&params.region)
            }
            Self::Texture { params, .. } if output == "texture.change" => key.with(&params.region),
            _ => key,
        }
    }
    /// Stable exhaustive operation identity for diagnostic attribution.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::HighlightEvidence(_) => "HighlightEvidence",
            Self::PoolSignal(_) => "PoolSignal",
            Self::ReduceLayers { .. } => "ReduceLayers",
            Self::ResampleRgb { .. } => "ResampleRgb",
            Self::ImageRegion { .. } => "ImageRegion",
            Self::LinearCodeBase => "LinearCodeBase",
            Self::LinearCodeRgb { .. } => "LinearCodeRgb",
            Self::CodeChannelMap(_) => "CodeChannelMap",
            Self::ChannelNoise(_) => "ChannelNoise",
            Self::ExtractBlue(_) => "ExtractBlue",
            Self::BoxContrast(_) => "BoxContrast",
            Self::ColumnGain(_) => "ColumnGain",
            Self::CalibratedDefects(_) => "CalibratedDefects",
            Self::Multiscale(_) => "Multiscale",
            Self::ShieldNoise(_) => "ShieldNoise",
            Self::RowGuard(_) => "RowGuard",
            Self::DirectionalBanding { .. } => "DirectionalBanding",
            Self::BluePattern(_) => "BluePattern",
            Self::Fppd(_) => "Fppd",
            Self::PurpleFringe(_) => "PurpleFringe",
            Self::PackedLab(_) => "PackedLab",
            Self::WaveletContrast(_) => "WaveletContrast",
            Self::ColorSharpen(_) => "ColorSharpen",
            Self::ProportionalSharpen(_) => "ProportionalSharpen",
            Self::CellGain(_) => "CellGain",
            Self::SpatialColorGain { .. } => "SpatialColorGain",
            Self::RawColorBlend(_) => "RawColorBlend",
            Self::SectorColor(_) => "SectorColor",
            Self::ByteMaskDouble(_) => "ByteMaskDouble",
            Self::MaskImage { .. } => "MaskImage",
            Self::BlueGuidedReconstruct(_) => "BlueGuidedReconstruct",
            Self::ResidualRgb { .. } => "ResidualRgb",
            Self::ResidualDetail(_) => "ResidualDetail",
            Self::Source => "Source",
            Self::SourcePhaseCells => "SourcePhaseCells",
            Self::CodeCrop(_) => "CodeCrop",
            Self::EmptyDefectFlags(_) => "EmptyDefectFlags",
            Self::TwoScaleNoise(_) => "TwoScaleNoise",
            Self::PhaseExtraction(_) => "PhaseExtraction",
            Self::PhaseGain(_) => "PhaseGain",
            Self::BlueRefresh(_) => "BlueRefresh",
            Self::HlpCalibration(_) => "HlpCalibration",
            Self::OrderedBlueRepair(_) => "OrderedBlueRepair",
            Self::BlueMismatch(_) => "BlueMismatch",
            Self::HighlightRestoration(_) => "HighlightRestoration",
            Self::BlueDespeckle(_) => "BlueDespeckle",
            Self::LumaClusters(_) => "LumaClusters",
            Self::SparseRepair(_) => "SparseRepair",
            Self::RgbDespeckle(_) => "RgbDespeckle",
            Self::ChromaClusters(_) => "ChromaClusters",
            Self::ChromaRepair { .. } => "ChromaRepair",
            Self::RenderedInput { .. } => "RenderedInput",
            Self::FixedPointCalibration(_) => "FixedPointCalibration",
            Self::FixedPointColor(_) => "FixedPointColor",
            Self::ChromaSmooth(_) => "ChromaSmooth",
            Self::CodeChromaSmooth(_) => "CodeChromaSmooth",
            Self::SignedRepair(_) => "SignedRepair",
            Self::SignedDespeckle(_) => "SignedDespeckle",
            Self::RedDetail(_) => "RedDetail",
            Self::HighlightStream(_) => "HighlightStream",
            Self::LogReconstruct(_) => "LogReconstruct",
            Self::CodeGain(_) => "CodeGain",
            Self::RangeReconstruct(_) => "RangeReconstruct",
            Self::RootDetail(_) => "RootDetail",
            Self::SignedLinearDetail(_) => "SignedLinearDetail",
            Self::SignedPhotographic(_) => "SignedPhotographic",
            Self::LinearSignedResponse(_) => "LinearSignedResponse",
            Self::LinearCodeResponse { .. } => "LinearCodeResponse",
            Self::CodeResponse { .. } => "CodeResponse",
            Self::Black(_) => "Black",
            Self::Calibrate(_) => "Calibrate",
            Self::Color { .. } => "Color",
            Self::Repair(_) => "Repair",
            Self::Despeckle(_) => "Despeckle",
            Self::Highlights(_) => "Highlights",
            Self::HighlightDensity(_) => "HighlightDensity",
            Self::ColorField(_) => "ColorField",
            Self::Banding(_) => "Banding",
            Self::Monochrome { .. } => "Monochrome",
            Self::MonoTexture { .. } => "MonoTexture",
            Self::MonoSharpen { .. } => "MonoSharpen",
            Self::NoiseContext(_) => "NoiseContext",
            Self::NoiseBase(_) => "NoiseBase",
            Self::Column { .. } => "Column",
            Self::Ratio(_) => "Ratio",
            Self::Pattern { .. } => "Pattern",
            Self::Texture { .. } => "Texture",
            Self::StitchLayers { .. } => "StitchLayers",
            Self::ColorDq { .. } => "ColorDq",
            Self::Saturation { .. } => "Saturation",
            Self::SharpSignal { .. } => "SharpSignal",
            Self::Sharpen { .. } => "Sharpen",
            Self::ImageAlias { .. } => "ImageAlias",
            Self::PhotographicTone { .. } => "PhotographicTone",
            Self::LinearUniversalSharpen { .. } => "LinearUniversalSharpen",
            Self::ShadowNeutralGuide { .. } => "ShadowNeutralGuide",
            Self::ShadowNeutralize { .. } => "ShadowNeutralize",
            Self::LinearColorEditor { .. } => "LinearColorEditor",
            Self::PerceptualGrade { .. } => "PerceptualGrade",
            Self::AdvancedColor { .. } => "AdvancedColor",
            Self::DehazeEstimate { .. } => "DehazeEstimate",
            Self::Dehaze { .. } => "Dehaze",
            Self::LinearBasis { .. } => "LinearBasis",
            Self::LinearWhiteBalance { .. } => "LinearWhiteBalance",
            Self::TransferLinearGain { .. } => "TransferLinearGain",
            Self::LinearBrightness { .. } => "LinearBrightness",
            Self::LinearLocalContrast { .. } => "LinearLocalContrast",
            Self::AdaptiveToneGuide { .. } => "AdaptiveToneGuide",
            Self::AdaptiveToneFit { .. } => "AdaptiveToneFit",
            Self::AdaptiveTone { .. } => "AdaptiveTone",
            Self::ToneMask { .. } => "ToneMask",
            Self::ExpandBrightnessGuide { .. } => "ExpandBrightnessGuide",
            Self::TonalRanges { .. } => "TonalRanges",
            Self::Tone { .. } => "Tone",
            Self::Encode { .. } => "Encode",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::HighlightEvidence(_) => "pool original highlight evidence",
            Self::PoolSignal(_) => "pool corrected preview signals",
            Self::ReduceLayers { .. } => "reduce preview layers",
            Self::ResampleRgb { .. } => "frame linear photograph preview",
            Self::LinearCodeBase => "retain linear RGB code base",
            Self::LinearCodeRgb { .. } => "declare linear RGB primaries",
            Self::LinearSignedResponse(_) => "linear signed photographic response",
            Self::LinearCodeResponse { .. } => "linear code photographic response",
            Self::LinearUniversalSharpen { .. } => "linear.sharpen",
            Self::PackedLab(p) => match p.direction() {
                crate::nodes::color::packed_lab::Direction::Forward => {
                    "convert RGB codes to packed Lab"
                }
                crate::nodes::color::packed_lab::Direction::Inverse => {
                    "convert packed Lab to RGB codes"
                }
            },
            Self::WaveletContrast(_) => "apply wavelet local contrast",
            Self::CodeChannelMap(_) => "map integral color channels",
            Self::ChannelNoise(_) => "filter channel noise",
            Self::ExtractBlue(_) => "extract blue channel",
            Self::ColorSharpen(_) => "sharpen individual RGB channels",
            Self::ProportionalSharpen(_) => "apply adaptive proportional sharpening",
            Self::BoxContrast(_) => "apply averaged local contrast",
            Self::ColumnGain(_) => "correct packed sensor columns",
            Self::BluePattern(_) => "correct directional blue patterns",
            Self::CalibratedDefects(_) => "repair calibrated sensor defects",
            Self::Multiscale(_) => "filter layer color at physical scales",
            Self::ShieldNoise(_) => "correct shield-predicted native color errors",
            Self::RowGuard(_) => "estimate guarded fine native row errors",
            Self::DirectionalBanding { stage, .. } => stage.label(),
            Self::Fppd(_) => "correct sparse phase gains",
            Self::PurpleFringe(_) => "correct spatial purple fringes",
            Self::CellGain(_) => "apply gain to phase cells",
            Self::SpatialColorGain { .. } => "apply spatial color gain",
            Self::RawColorBlend(_) => "apply adaptive raw color",
            Self::SectorColor(_) => "apply chroma-sector matrices",
            Self::Source => "upload sensor",
            Self::SourcePhaseCells => "upload sensor phase cells",
            Self::EmptyDefectFlags(_) => "initialize empty defect flags",
            Self::ImageRegion { .. } => "copy numerical viewport region",
            Self::CodeCrop(_) => "crop and resample unsigned RGB codes",
            Self::PhaseExtraction(_) => "extract sensor phases",
            Self::PhaseGain(_) => "apply sensor phase gain maps",
            Self::BlueRefresh(_) => "refresh RGB blue from spatial phases",
            Self::HlpCalibration(_) => "calibrate sparse highlight pixels",
            Self::ByteMaskDouble(_) => "double highlight byte mask",
            Self::MaskImage { .. } => "display integer mask",
            Self::BlueGuidedReconstruct(p) => {
                if p.output_extent() == p.extent() {
                    "reconstruct same-resolution color"
                } else {
                    "reconstruct full-resolution color"
                }
            }
            Self::ResidualRgb { .. } => "finish reconstruction residual",
            Self::ResidualDetail(_) => "derive signed residual detail",
            Self::OrderedBlueRepair(_) => "repair ordered blue defects",
            Self::BlueMismatch(_) => "repair highlight blue mismatch",
            Self::HighlightRestoration(_) => "restore directional highlights",
            Self::TwoScaleNoise(_) => "filter RGB at two scales",
            Self::BlueDespeckle(_) => "filter blue speckles",
            Self::LumaClusters(_) => "repair ordered blue defect clusters",
            Self::SparseRepair(_) => "repair sparse highlight samples",
            Self::ChromaRepair { .. } => "repair ordered RGB defects",
            Self::RgbDespeckle(_) => "filter camera RGB speckles",
            Self::ChromaClusters(_) => "repair ordered RGB defect clusters",
            Self::RenderedInput { .. } => "import rendered image",
            Self::FixedPointCalibration(_) => "submit fixed-point calibration",
            Self::FixedPointColor(_) => "submit fixed-point color",
            Self::RangeReconstruct(_) => "submit range reconstruction",
            Self::ChromaSmooth(_) | Self::CodeChromaSmooth(_) => "submit signed chroma smoothing",
            Self::RootDetail(_) => "submit root-space detail",
            Self::LogReconstruct(_) => "submit logarithmic guided reconstruction",
            Self::CodeGain(_) => "submit signed code gain",
            Self::HighlightStream(_) => "submit streaming signed highlight neutralization",
            Self::SignedRepair(_) => "submit ordered signed defect repair",
            Self::SignedDespeckle(_) => "submit ordered signed despeckle",
            Self::RedDetail(_) => "submit red-layer detail",
            Self::SignedLinearDetail(_) => "submit signed linear detail",
            Self::SignedPhotographic(_) => "submit signed photographic response",
            Self::CodeResponse { .. } => "submit unsigned photographic response",
            Self::Black(_) => "submit black",
            Self::Calibrate(_) => "submit calibration",
            Self::Color { .. } => "submit color",
            Self::Repair(_) => "submit repair",
            Self::Despeckle(_) => "submit despeckle",
            Self::Highlights(_) => "submit highlight restoration",
            Self::HighlightDensity(_) => "submit original saturation density",
            Self::ColorField(_) => "complete color-field highlights",
            Self::Banding(_) => "submit row banding correction",
            Self::Monochrome { stage, .. } => stage.label(),
            Self::MonoSharpen { .. } => "submit monochrome sharpening",
            Self::NoiseContext(_) => "prepare reduced whole-image noise context",
            Self::NoiseBase(_) => "submit reference noise base",
            Self::Column { enabled: true, .. } => "submit reference column conditioning",
            Self::Column { enabled: false, .. } => "pack sensor tiles",
            Self::Ratio(_) => "submit reference luminance ratio",
            Self::Pattern { .. } => "submit reference pattern conditioning",
            Self::Texture { .. } => "submit texture restoration",
            Self::StitchLayers { .. } => "submit layer tile stitch",
            Self::ColorDq { .. } => "submit ColorDQ",
            Self::Saturation { .. } => "submit saturation",
            Self::SharpSignal { .. } => "submit native high-pass",
            Self::Sharpen { .. } => "submit sharpen",
            Self::LinearColorEditor { .. } => "submit linear Color Editor",
            Self::ShadowNeutralize { .. } => "neutralize green and magenta shadows",
            Self::ShadowNeutralGuide { .. } => "prepare regional shadow color",
            Self::PerceptualGrade { .. } => "submit perceptual grading",
            Self::AdvancedColor { .. } => "Advanced Color Range",
            Self::DehazeEstimate { .. } => "estimate haze color",
            Self::Dehaze { .. } => "Dehaze",
            Self::MonoTexture { .. } => "submit monochrome texture",
            Self::ImageAlias { .. } => "retain image alias",
            Self::LinearBasis { .. } => "bake linear color edits",
            Self::LinearWhiteBalance { .. } => "white balance bias",
            Self::TransferLinearGain { .. } => "bake linear brightness edits",
            Self::PhotographicTone { .. } => "finish.tone",
            Self::LinearBrightness { .. } => "linear.brightness",
            Self::LinearLocalContrast { .. } => "linear.local-contrast",
            Self::AdaptiveToneGuide { .. } => "prepare adaptive base guide",
            Self::AdaptiveToneFit { .. } => "fit whole-photo base response",
            Self::AdaptiveTone { .. } => "apply regional base response",
            Self::ToneMask { .. } => "submit tonal brightness mask",
            Self::ExpandBrightnessGuide { .. } => "expand brightness guide for inspection",
            Self::TonalRanges { .. } => "submit tonal range exposure",
            Self::Tone { .. } => "submit tone",
            Self::Encode { .. } => "submit encode",
        }
    }

    pub(super) fn types(&self) -> (Vec<DataType>, DataType) {
        use DataType::*;
        match self {
            Self::HighlightEvidence(_) => (vec![CorrectedSensorRgb], HighlightEvidence),
            Self::PoolSignal(p) => {
                use crate::nodes::sensor::pool::Signal;
                let data = match p.signal() {
                    Signal::Rgb => CorrectedSensorRgb,
                    Signal::Blue => CorrectedSensorBlue,
                    Signal::Mask | Signal::Flags => HighlightMask,
                };
                (vec![data], data)
            }
            Self::ReduceLayers { data, .. } => (vec![*data], *data),
            Self::ResampleRgb { space, .. } => (vec![LinearRgb(*space)], LinearRgb(*space)),
            Self::ImageRegion { data, .. } => (vec![*data], *data),
            Self::PackedLab(p) => match p.direction() {
                crate::nodes::color::packed_lab::Direction::Forward => {
                    (vec![UnsignedCodeRgb], PackedLabCodes)
                }
                crate::nodes::color::packed_lab::Direction::Inverse => {
                    (vec![PackedLabCodes], UnsignedCodeRgb)
                }
            },
            Self::BoxContrast(_) => (vec![UnsignedCodeRgb], UnsignedCodeRgb),
            Self::WaveletContrast(_) => (vec![PackedLabCodes], PackedLabCodes),
            Self::ChannelNoise(_) => (vec![CorrectedSensorRgb], CorrectedSensorRgb),
            Self::ExtractBlue(_) => (vec![CorrectedSensorRgb], CorrectedSensorBlue),
            Self::CodeChannelMap(_) | Self::ColorSharpen(_) => {
                (vec![UnsignedCodeRgb], UnsignedCodeRgb)
            }
            Self::ProportionalSharpen(_) => (vec![UnsignedCodeRgb, SignedDetail], UnsignedCodeRgb),
            Self::Fppd(p) => {
                if p.mono() {
                    (vec![CorrectedSensorBlue], CorrectedSensorBlue)
                } else {
                    (vec![CorrectedSensorRgb], CorrectedSensorRgb)
                }
            }
            Self::BluePattern(_) | Self::CellGain(_) => {
                (vec![CorrectedSensorBlue], CorrectedSensorBlue)
            }
            Self::PurpleFringe(_) | Self::SpatialColorGain { .. } | Self::SectorColor(_) => {
                (vec![CorrectedSensorRgb], CorrectedSensorRgb)
            }
            Self::RawColorBlend(p) => (
                if p.requires_highlight_mask() {
                    vec![CorrectedSensorRgb, HighlightMask]
                } else {
                    vec![CorrectedSensorRgb]
                },
                CorrectedSensorRgb,
            ),
            Self::ByteMaskDouble(_) => (vec![HighlightMask], HighlightMask),
            Self::MaskImage { .. } => (vec![HighlightMask], SensorMask),
            Self::BlueGuidedReconstruct(_) => (
                vec![
                    CorrectedSensorRgb,
                    CorrectedSensorRgb,
                    CorrectedSensorRgb,
                    CorrectedSensorBlue,
                ],
                UnsignedCodeRgb,
            ),
            Self::ResidualRgb { .. } => (vec![UnsignedCodeRgb, LuminanceRatio], UnsignedCodeRgb),
            Self::ResidualDetail(_) => (
                vec![UnsignedCodeRgb, LuminanceRatio, HighlightMask],
                SignedDetail,
            ),
            Self::Source => (vec![], SensorLayers),
            Self::CalibratedDefects(_) => (vec![SensorLayers], SensorLayers),
            Self::Multiscale(p) => {
                if p.grid().is_some() {
                    (vec![CalibratedLayers], CalibratedLayers)
                } else {
                    (vec![SensorLayers, SensorLayers, BlackLevels], SensorLayers)
                }
            }
            Self::ShieldNoise(_) => (vec![SensorLayers, SensorLayers, BlackLevels], SensorLayers),
            Self::RowGuard(p) => {
                if p.grid().is_some() {
                    (
                        vec![CalibratedLayers, SensorLayers, SensorLayers, BlackLevels],
                        CalibratedLayers,
                    )
                } else {
                    (vec![SensorLayers, SensorLayers, BlackLevels], SensorLayers)
                }
            }
            Self::ColumnGain(p) => {
                let data = if p.is_triplets() {
                    SensorLayers
                } else {
                    PhaseCells
                };
                (vec![data], data)
            }
            Self::SourcePhaseCells => (vec![], PhaseCells),
            Self::EmptyDefectFlags(_) => (vec![], DefectFlags),
            Self::CodeCrop(_) => (vec![UnsignedCodeRgb], UnsignedCodeRgb),
            Self::LinearCodeBase => (vec![UnsignedCodeRgb], LinearCodeRgb),
            Self::BlueMismatch(_)
            | Self::BlueDespeckle(_)
            | Self::LumaClusters(_)
            | Self::PhaseGain(_) => (vec![CorrectedSensorBlue], CorrectedSensorBlue),
            Self::OrderedBlueRepair(p) => (
                if p.stage() == crate::nodes::sensor::ordered_blue_repair::Stage::General {
                    vec![CorrectedSensorBlue, DefectFlags]
                } else {
                    vec![CorrectedSensorBlue]
                },
                CorrectedSensorBlue,
            ),
            Self::HighlightRestoration(p) if p.requires_evidence() => (
                vec![CorrectedSensorRgb, HighlightEvidence, CorrectedSensorRgb],
                CorrectedSensorRgb,
            ),
            Self::HighlightRestoration(_) | Self::TwoScaleNoise(_) => {
                (vec![CorrectedSensorRgb], CorrectedSensorRgb)
            }
            Self::RgbDespeckle(_) | Self::ChromaClusters(_) => {
                (vec![CorrectedSensorRgb, DefectFlags], CorrectedSensorRgb)
            }
            Self::ChromaRepair { .. } => {
                (vec![CorrectedSensorRgb, DefectFlags], CorrectedSensorRgb)
            }
            Self::BlueRefresh(_) | Self::HlpCalibration(_) | Self::SparseRepair(_) => (
                vec![CorrectedSensorRgb, CorrectedSensorBlue],
                CorrectedSensorRgb,
            ),
            Self::PhaseExtraction(p) => (
                vec![if p.is_triplets() {
                    SensorLayers
                } else {
                    PhaseCells
                }],
                if p.is_calibrated() {
                    CorrectedSensorRgb
                } else {
                    SensorRgb
                },
            ),
            Self::RenderedInput { data } => (vec![], *data),
            Self::FixedPointCalibration(_) => (vec![SensorLayers], CalibratedLayers),
            Self::FixedPointColor(p) => (
                vec![CalibratedLayers],
                match p.output_scale {
                    crate::nodes::sensor::fixed_point::CodeScale::Normalized => NormalizedCodeRgb,
                    crate::nodes::sensor::fixed_point::CodeScale::Ready => LinearCodeRgb,
                },
            ),
            Self::RangeReconstruct(_) => (vec![CalibratedLayers], LinearCodeRgb),
            Self::RootDetail(_) => (vec![LinearCodeRgb], SignedCodeRgb),
            Self::CodeGain(_) => (vec![NormalizedCodeRgb], LinearCodeRgb),
            Self::LogReconstruct(_) => (vec![NormalizedCodeRgb, CalibratedLayers], LinearCodeRgb),
            Self::HighlightStream(_) => (vec![CalibratedLayers], CalibratedLayers),
            Self::SignedRepair(_) | Self::SignedDespeckle(_) | Self::RedDetail(_) => {
                (vec![CalibratedLayers], CalibratedLayers)
            }
            Self::ChromaSmooth(_) => (vec![CalibratedLayers], CalibratedLayers),
            Self::CodeChromaSmooth(_) => (vec![LinearCodeRgb], LinearCodeRgb),
            Self::SignedLinearDetail(_) => (vec![SignedCodeRgb, SignedDetail], LinearCodeRgb),
            Self::CodeResponse { space, .. } => (vec![UnsignedCodeRgb], ToneMappedRgb(*space)),
            Self::SignedPhotographic(_) => (
                vec![SignedCodeRgb, SignedDetail],
                ToneMappedRgb(ColorSpace::ProPhotoRgb),
            ),
            Self::Black(_) => (vec![SensorLayers], BlackLevels),
            Self::Calibrate(_) => (vec![SensorLayers, BlackLevels], CalibratedLayers),
            Self::Color { space, .. } => (vec![CalibratedLayers], LinearRgb(*space)),
            Self::Repair(_) => (vec![CalibratedLayers, SensorLayers], CalibratedLayers),
            Self::Despeckle(p) => (
                if p.needs_sensor_codes() {
                    vec![CalibratedLayers, SensorLayers]
                } else {
                    vec![CalibratedLayers]
                },
                CalibratedLayers,
            ),
            Self::Highlights(_) => (vec![CalibratedLayers], CalibratedLayers),
            Self::Banding(_) => (vec![CalibratedLayers], CalibratedLayers),
            Self::HighlightDensity(_) => (vec![], ScalarField),
            Self::ColorField(_) => (
                vec![
                    CalibratedLayers,
                    SensorLayers,
                    BlackLevels,
                    CalibratedLayers,
                    CalibratedLayers,
                ],
                CalibratedLayers,
            ),
            Self::Monochrome { stage, space, .. } => match stage {
                MonoStage::Mix => (vec![CalibratedLayers], Monochrome),
                MonoStage::Directional => (vec![Monochrome], Monochrome),
                MonoStage::Column | MonoStage::Histogram | MonoStage::Despeckle => {
                    (vec![Monochrome, Monochrome], Monochrome)
                }
                MonoStage::Signal => (vec![Monochrome], SignedDetail),
                MonoStage::Expand => (vec![Monochrome], LinearRgb(*space)),
            },
            Self::MonoSharpen { space, .. } => {
                (vec![LinearRgb(*space), SignedDetail], LinearRgb(*space))
            }
            Self::NoiseContext(_) => (vec![CalibratedLayers], CalibratedLayers),
            Self::NoiseBase(p) => (
                if p.uses_global_context() {
                    vec![CalibratedLayers, ScalarField]
                } else {
                    vec![CalibratedLayers]
                },
                FilteredTiles,
            ),
            Self::Column { .. } => (vec![CalibratedLayers], ConditionedTiles),
            Self::DirectionalBanding { stage, .. } => {
                use crate::nodes::color::directional_banding::Stage;
                match stage {
                    Stage::Tiles => (vec![CalibratedLayers], ConditionedTiles),
                    Stage::Window => (vec![ConditionedTiles], ConditionedTiles),
                    Stage::Measure(..) => (vec![ConditionedTiles], BandEstimates),
                    Stage::Correct(..) => (vec![ConditionedTiles, BandEstimates], ConditionedTiles),
                }
            }
            Self::Ratio(_) => (vec![ConditionedTiles, FilteredTiles], RatioTiles),
            Self::Pattern { .. } => (vec![RatioTiles, PatternSeedTiles], RatioTiles),
            Self::Texture { prepared, .. } => {
                let mut inputs = vec![ConditionedTiles];
                if prepared.needs_base() {
                    inputs.push(FilteredTiles);
                }
                if prepared.needs_ratio() {
                    inputs.push(RatioTiles);
                }
                (inputs, FilteredTiles)
            }
            Self::StitchLayers { .. } => (vec![FilteredTiles], CalibratedLayers),
            Self::ColorDq { space, .. } => (vec![LinearRgb(*space)], LinearRgb(*space)),
            Self::Saturation { space, .. } => (vec![ToneMappedRgb(*space)], ToneMappedRgb(*space)),
            Self::SharpSignal { space, .. } => (vec![LinearRgb(*space)], SignedDetail),
            Self::Sharpen { space, .. } => {
                (vec![LinearRgb(*space), SignedDetail], LinearRgb(*space))
            }
            Self::ShadowNeutralGuide { space, .. } => (vec![LinearRgb(*space)], ShadowColorGuide),
            Self::ShadowNeutralize { space, .. } => {
                (vec![LinearRgb(*space), ShadowColorGuide], LinearRgb(*space))
            }
            Self::LinearColorEditor { space, .. } => {
                (vec![LinearRgb(*space); 2], LinearRgb(*space))
            }
            Self::PerceptualGrade { params, space } => (
                vec![LinearRgb(*space)],
                if params.is_mask() {
                    ScalarField
                } else {
                    LinearRgb(*space)
                },
            ),
            Self::MonoTexture { .. } => (vec![Monochrome], Monochrome),
            Self::LinearBasis { data, space, .. } => (vec![LinearRgb(*space)], *data),
            Self::LinearWhiteBalance { space, .. } => (vec![LinearRgb(*space)], LinearRgb(*space)),
            Self::AdvancedColor { space, .. } => (vec![LinearRgb(*space); 2], LinearRgb(*space)),
            Self::DehazeEstimate { space, .. } => (vec![LinearRgb(*space)], DehazeAnalysis),
            Self::Dehaze { space, .. } => {
                (vec![LinearRgb(*space), DehazeAnalysis], LinearRgb(*space))
            }
            Self::TransferLinearGain { data, space } => {
                (vec![*data, LinearRgb(*space), LinearRgb(*space)], *data)
            }
            Self::LinearCodeRgb { space, .. } => (vec![LinearCodeRgb], LinearRgb(*space)),
            Self::LinearSignedResponse(_) => (
                vec![LinearRgb(ColorSpace::ProPhotoRgb)],
                ToneMappedRgb(ColorSpace::ProPhotoRgb),
            ),
            Self::LinearCodeResponse { space, .. } => {
                (vec![LinearRgb(*space)], ToneMappedRgb(*space))
            }
            Self::LinearUniversalSharpen { space, .. } => {
                (vec![LinearRgb(*space)], LinearRgb(*space))
            }
            Self::LinearBrightness { space, .. } | Self::LinearLocalContrast { space, .. } => {
                (vec![LinearRgb(*space)], LinearRgb(*space))
            }
            Self::ImageAlias { data, .. } => (vec![*data], *data),
            Self::PhotographicTone { space, .. } => {
                (vec![ToneMappedRgb(*space)], ToneMappedRgb(*space))
            }
            Self::AdaptiveToneGuide { space, .. } | Self::ToneMask { space, .. } => {
                (vec![LinearRgb(*space)], BrightnessGuide)
            }
            Self::ExpandBrightnessGuide { .. } => (vec![BrightnessGuide], ScalarField),
            Self::AdaptiveToneFit { space, .. } => {
                (vec![LinearRgb(*space), BrightnessGuide], AdaptiveToneFit)
            }
            Self::AdaptiveTone { space, .. } => (
                vec![LinearRgb(*space), BrightnessGuide, AdaptiveToneFit],
                LinearRgb(*space),
            ),
            Self::TonalRanges { space, .. } => {
                (vec![LinearRgb(*space), BrightnessGuide], LinearRgb(*space))
            }
            Self::Tone { space, .. } => (vec![LinearRgb(*space)], ToneMappedRgb(*space)),
            Self::Encode {
                space, destination, ..
            } => (vec![ToneMappedRgb(*space)], EncodedRgb16(*destination)),
        }
    }
}

impl Operation {
    /// Named side outputs in the order `Operation::reach` declares their reads.
    pub(super) fn side_outputs(&self) -> Vec<(&'static str, DataType)> {
        use DataType::*;
        match self {
            Self::RawColorBlend(_) => vec![
                ("raw-color.neutralized", CorrectedSensorRgb),
                ("raw-color.response", CorrectedSensorRgb),
            ],
            Self::BlueGuidedReconstruct(_) => vec![("reconstruction.residual", LuminanceRatio)],
            Self::TwoScaleNoise(_) | Self::ChannelNoise(_) => {
                vec![("noise.source-after", CorrectedSensorRgb)]
            }
            Self::HighlightRestoration(p) => {
                let mut outputs = vec![("highlight-restoration.mask", HighlightMask)];
                if p.has_recovery_mask() {
                    outputs.push(("highlight-restoration.recovery-flags", HighlightMask));
                }
                outputs
            }
            Self::OrderedBlueRepair(p)
                if p.stage() == crate::nodes::sensor::ordered_blue_repair::Stage::Directional =>
            {
                vec![("luma-repair.defects", DefectFlags)]
            }
            Self::SparseRepair(_) => vec![
                ("hlp-repair.blue", CorrectedSensorBlue),
                ("hlp-repair.defects", DefectFlags),
            ],
            Self::HlpCalibration(_) => vec![
                ("hlp.blue", CorrectedSensorBlue),
                ("hlp.scratch", CorrectedSensorRgb),
            ],
            Self::PhaseExtraction(p) => vec![(
                if p.is_calibrated() {
                    "extraction.blue"
                } else {
                    "sensor.blue"
                },
                if p.is_calibrated() {
                    CorrectedSensorBlue
                } else {
                    SensorBlue
                },
            )],
            Self::FixedPointColor(_) => vec![("color.corrected-layers", CalibratedLayers)],
            Self::RootDetail(_) => vec![("detail.signal", SignedDetail)],
            Self::Black(_) => vec![("black.histogram", Histogram)],
            Self::Banding(_) => vec![("banding.rows", RowTable)],
            Self::NoiseContext(_) => vec![("noise.global-edges", ScalarField)],
            Self::NoiseBase(_) => vec![
                ("noise.layers", CalibratedLayers),
                ("noise.edges", ScalarField),
                ("noise.pattern-seed-tiles", PatternSeedTiles),
            ],
            Self::Column { .. } => vec![("column.layers", CalibratedLayers)],
            Self::DirectionalBanding {
                stage:
                    crate::nodes::color::directional_banding::Stage::Correct(
                        crate::nodes::color::directional_banding::Band::Coarse,
                        crate::nodes::color::directional_banding::Axis::Rows,
                    ),
                ..
            } => vec![("column.layers", CalibratedLayers)],
            Self::Ratio(_) => vec![("detail.raw-ratio", LuminanceRatio)],
            Self::Pattern { .. } => vec![
                ("detail.ratio", LuminanceRatio),
                ("pattern.mask", ScalarField),
            ],
            Self::Texture { .. } => vec![("texture.change", LuminanceRatio)],
            _ => Vec::new(),
        }
    }

    pub fn output_name(&self) -> &'static str {
        match self {
            Self::HighlightEvidence(_) => "highlight-restoration.evidence",
            Self::PoolSignal(_) => "preview.corrected",
            Self::ReduceLayers { .. } => "preview.layers",
            Self::ResampleRgb { .. } => "preview.framed-linear",
            Self::ImageRegion { output, .. } => output,
            Self::PackedLab(p) => match p.direction() {
                crate::nodes::color::packed_lab::Direction::Forward => "local-contrast.lab",
                crate::nodes::color::packed_lab::Direction::Inverse => "local-contrast.rgb",
            },
            Self::WaveletContrast(_) => "local-contrast.filtered-lab",
            Self::CodeChannelMap(_) => "channel-map.rgb",
            Self::ColorSharpen(_) => "color-sharpen.rgb",
            Self::ProportionalSharpen(_) => "sharpen.rgb",
            Self::Fppd(p) => {
                if p.mono() {
                    "phase-detection.blue"
                } else {
                    "phase-detection.rgb"
                }
            }
            Self::BoxContrast(_) => "local-contrast.rgb",
            Self::ColumnGain(p) => {
                if p.is_triplets() {
                    "column-gain.layers"
                } else {
                    "column-gain.phase-cells"
                }
            }
            Self::BluePattern(_) => "blue-pattern.blue",
            Self::CalibratedDefects(p) => p.output(),
            Self::Multiscale(_) => "multiscale.layers",
            Self::ShieldNoise(_) => "shield-noise.layers",
            Self::RowGuard(_) => "row-guard.layers",
            Self::PurpleFringe(_) => "purple-fringe.rgb",
            Self::CellGain(_) => "shading.blue",
            Self::SpatialColorGain { output, .. } => output,
            Self::RawColorBlend(_) => "raw-color.rgb",
            Self::SectorColor(_) => "sector-color.rgb",
            Self::Source => "sensor.layers",
            Self::SourcePhaseCells => "sensor.phase-cells",
            Self::EmptyDefectFlags(_) => "repair.empty-defects",
            Self::CodeCrop(_) => "crop.rgb",
            Self::LinearCodeBase => "base.linear-codes",
            Self::LinearCodeRgb { .. } => "linear.codes",
            Self::LinearUniversalSharpen { .. } => "linear.sharpen",
            Self::PhaseGain(_) => "phase-gain.blue",
            Self::BlueRefresh(_) => "blue-refresh.rgb",
            Self::HlpCalibration(_) => "hlp.rgb",
            Self::ByteMaskDouble(_) => "reconstruction.mask",
            Self::MaskImage { output, .. } => output,
            Self::BlueGuidedReconstruct(_) => "reconstruction.rgb",
            Self::ResidualRgb { .. } => "residual.rgb",
            Self::ResidualDetail(_) => "reconstruction.detail",
            Self::OrderedBlueRepair(p) => match p.stage() {
                crate::nodes::sensor::ordered_blue_repair::Stage::Directional => {
                    "luma-repair.directional"
                }
                crate::nodes::sensor::ordered_blue_repair::Stage::DarkOffsets => {
                    "luma-repair.dark-offsets"
                }
                crate::nodes::sensor::ordered_blue_repair::Stage::General => "luma-repair.blue",
            },
            Self::BlueDespeckle(p) => match p.stage() {
                crate::nodes::sensor::blue_despeckle::Stage::DarkPairs => {
                    "luma-despeckle.dark-pairs"
                }
                crate::nodes::sensor::blue_despeckle::Stage::General => "luma-despeckle.blue",
                crate::nodes::sensor::blue_despeckle::Stage::NeighborRange => {
                    "neighbor-range-despeckle.blue"
                }
            },
            Self::LumaClusters(_) => "luma-clusters.blue",
            Self::BlueMismatch(_) => "blue-mismatch.blue",
            Self::HighlightRestoration(_) => "highlight-restoration.rgb",
            Self::TwoScaleNoise(_) | Self::ChannelNoise(_) => "noise.rgb",
            Self::ExtractBlue(_) => "blue-channel.codes",
            Self::SparseRepair(_) => "hlp-repair.rgb",
            Self::RgbDespeckle(_) => "chroma-despeckle.rgb",
            Self::ChromaClusters(_) => "chroma-clusters.rgb",
            Self::ChromaRepair { stage, .. } => match stage {
                crate::nodes::sensor::chroma_repair::Stage::Single => "chroma-repair.single",
                crate::nodes::sensor::chroma_repair::Stage::General => "chroma-repair.rgb",
            },
            Self::PhaseExtraction(p) => {
                if p.is_calibrated() {
                    "extraction.rgb"
                } else {
                    "sensor.rgb"
                }
            }
            Self::RenderedInput { .. } => "import.image",
            Self::FixedPointCalibration(_) => "calibration.layers",
            Self::FixedPointColor(_) => "color.codes",
            Self::RangeReconstruct(_) => "reconstruction.codes",
            Self::CodeChromaSmooth(_) => "chroma.rgb-codes",
            Self::ChromaSmooth(p) => {
                if p.params.shape[2] == 0 {
                    "chroma.small-layers"
                } else {
                    "chroma.layers"
                }
            }
            Self::RootDetail(_) => "root.rgb",
            Self::LogReconstruct(_) => "reconstruction.codes",
            Self::CodeGain(_) => "color.gained-codes",
            Self::HighlightStream(_) => "highlight.layers",
            Self::SignedRepair(_) => "repair.layers",
            Self::SignedDespeckle(_) => "despeckle.layers",
            Self::RedDetail(_) => "red-detail.layers",
            Self::SignedLinearDetail(_) => "detail.linear-codes",
            Self::SignedPhotographic(_)
            | Self::CodeResponse { .. }
            | Self::LinearSignedResponse(_)
            | Self::LinearCodeResponse { .. } => "tone.rgb",
            Self::Black(_) => "black.levels",
            Self::Calibrate(_) => "calibration.layers",
            Self::Repair(_) => "repair.layers",
            Self::Despeckle(_) => "despeckle.layers",
            Self::Highlights(_) | Self::ColorField(_) => "highlight.layers",
            Self::HighlightDensity(_) => "highlight.density",
            Self::Banding(_) => "banding.layers",
            Self::Monochrome { stage, .. } => stage.output_name(),
            Self::MonoSharpen { .. } => "sharpen.rgb",
            Self::NoiseContext(_) => "noise.global-context",
            Self::NoiseBase(_) => "noise.tiles",
            Self::Column { .. } => "column.tiles",
            Self::DirectionalBanding { stage, .. } => stage.output(),
            Self::Ratio(_) => "detail.raw-ratio-tiles",
            Self::Pattern { .. } => "detail.ratio-tiles",
            Self::Texture { .. } => "texture.layers-tiles",
            Self::StitchLayers { .. } => "reconstruction.layers",
            Self::Color { .. } => "color.rgb",
            Self::ColorDq { .. } => "color-dq.rgb",
            Self::LinearColorEditor { .. } => "color-editor.rgb",
            Self::ShadowNeutralize { .. } => "shadow-neutralize.rgb",
            Self::ShadowNeutralGuide { .. } => "shadow-neutralize.guide",
            Self::PerceptualGrade { params, .. } => params.name(),
            Self::AdvancedColor { .. } => "advanced-color.rgb",
            Self::DehazeEstimate { .. } => "dehaze.analysis",
            Self::Dehaze { .. } => "dehaze.rgb",
            Self::MonoTexture { .. } => "mono.texture",
            Self::ImageAlias { output, .. } => output,
            Self::LinearBasis { .. } => "dng.linear-color-edits",
            Self::LinearWhiteBalance { .. } => "white-balance.rgb",
            Self::TransferLinearGain { .. } => "dng.linear-edits",
            Self::PhotographicTone { .. } => "finish.tone",
            Self::LinearBrightness { .. } => "linear.brightness",
            Self::LinearLocalContrast { .. } => "linear.local-contrast",
            Self::AdaptiveToneGuide { .. } => "base-response.guide",
            Self::AdaptiveToneFit { .. } => "base-response.fit",
            Self::AdaptiveTone { .. } => "base-response.rgb",
            Self::ToneMask { .. } => "tonal-ranges.guide",
            Self::ExpandBrightnessGuide { output, .. } => output,
            Self::TonalRanges { .. } => "tonal-ranges.rgb",
            Self::Tone { .. } => "tone.rgb",
            Self::Saturation { .. } => "saturation.rgb",
            Self::SharpSignal { .. } => "detail.signal",
            Self::Sharpen { .. } => "sharpen.rgb",
            Self::Encode { .. } => "export.rgb16",
        }
    }
}
