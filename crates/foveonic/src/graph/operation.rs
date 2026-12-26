//! Defines supported operations, parameter keys, and storage window transforms.

use super::contract::RewriteSlots;
use crate::graph::contract::{NodeIdentity as _, PreparedNode as _};
use crate::nodes::sensor::calibration::Calibration;
use crate::nodes::sensor::pool;
use crate::nodes::{
    color::{color_dq, pattern, reconstruction},
    finish::sharpen,
    monochrome::texture,
    sensor::{
        banding, calibration, camera_repair, color_field, despeckle, highlight, ordered_blue_repair,
    },
};

#[derive(foveonic_derive::Operations)]
pub enum Operation {
    HighlightEvidence(crate::nodes::sensor::highlight_restoration::Evidence),
    PoolSignal(pool::Corrected),
    /// Average disjoint sensor blocks onto an explicit working grid.
    ReduceLayers(pool::Layers),
    ImageRegion(crate::nodes::finish::image_region::Region),
    /// Publish a recipe-established linear-light interpretation without changing its codes.
    LinearCodeBase(crate::graph::boundary::LinearCodeBase),
    /// Attach declared primaries to pre-curve linear codes without changing units.
    LinearCodeRgb(crate::graph::boundary::LinearCodeRgb),
    CodeChannelMap(crate::nodes::finish::code_channel_map::Prepared),
    ChannelNoise(std::sync::Arc<crate::nodes::color::channel_noise::Prepared>),
    ExtractBlue(crate::nodes::color::extract_blue::Prepared),
    BoxContrast(crate::nodes::finish::box_contrast::Prepared),
    ColumnGain(crate::nodes::sensor::column_gain::Prepared),
    CalibratedDefects(crate::nodes::sensor::calibrated_defects::Prepared),
    AlignLayers(crate::nodes::sensor::layer_alignment::Prepared),
    Defringe(crate::nodes::sensor::defringe::Prepared),
    Multiscale(std::sync::Arc<crate::nodes::sensor::multiscale::Prepared>),
    ShieldNoise(std::sync::Arc<crate::nodes::sensor::shield_noise::Prepared>),
    RowGuard(std::sync::Arc<crate::nodes::sensor::row_guard::Prepared>),
    DirectionalBanding(crate::nodes::color::directional_banding::Pass),
    BluePattern(crate::nodes::sensor::blue_pattern::Prepared),
    /// Paired mono phase-detection repair on the full-resolution blue plane.
    FppdMono(std::sync::Arc<crate::nodes::sensor::fppd::Mono>),
    /// Sparse phase-detection gains on the RGB layers.
    FppdColor(std::sync::Arc<crate::nodes::sensor::fppd::Color>),
    PurpleFringe(std::sync::Arc<crate::nodes::color::purple_fringe::Prepared>),
    PackedLab(crate::nodes::color::packed_lab::Prepared),
    WaveletContrast(std::sync::Arc<crate::nodes::finish::wavelet_contrast::Prepared>),
    ColorSharpen(crate::nodes::finish::color_sharpen::Params),
    ProportionalSharpen(crate::nodes::finish::proportional_sharpen::Prepared),
    CellGain(std::sync::Arc<crate::nodes::color::cell_gain::Prepared>),
    SpatialColorGain(crate::nodes::color::spatial_color_gain::Named),
    RawColorBlend(std::sync::Arc<crate::nodes::color::raw_color_blend::Prepared>),
    SectorColor(crate::nodes::color::sector_color::Prepared),
    MaskImage(crate::nodes::finish::mask_image::Prepared),
    BlueGuidedReconstruct(std::sync::Arc<crate::nodes::color::blue_guided_reconstruct::Prepared>),
    ResidualRgb(crate::nodes::color::residual_finish::Rgb),
    ResidualDetail(crate::nodes::color::residual_finish::Params),
    Source(crate::graph::boundary::Source),
    SourcePhaseCells(crate::graph::boundary::SourcePhaseCells),
    CodeCrop(std::sync::Arc<crate::nodes::finish::code_crop::Prepared>),
    TwoScaleNoise(std::sync::Arc<crate::nodes::color::two_scale_noise::Prepared>),
    PhaseExtraction(crate::nodes::sensor::phase_extraction::Params),
    PhaseGain(std::sync::Arc<crate::nodes::sensor::phase_gain::Prepared>),
    BlueRefresh(crate::nodes::sensor::blue_refresh::Params),
    HlpCalibration(std::sync::Arc<crate::nodes::sensor::hlp_calibration::Prepared>),
    /// Directional blue repair. It also returns the packed defect map that general repair continues.
    DirectionalBlueRepair(std::sync::Arc<ordered_blue_repair::Directional>),
    /// Dark-offset blue repair.
    DarkOffsetBlueRepair(std::sync::Arc<ordered_blue_repair::DarkOffsets>),
    /// General blue repair, continuing the directional defect map.
    GeneralBlueRepair(std::sync::Arc<ordered_blue_repair::General>),
    BlueMismatch(crate::nodes::sensor::blue_mismatch::Params),
    HighlightRestoration(crate::nodes::sensor::highlight_restoration::Prepared),
    BlueDespeckle(crate::nodes::sensor::blue_despeckle::Prepared),
    LumaClusters(std::sync::Arc<crate::nodes::sensor::luma_cluster::Prepared>),
    SparseRepair(std::sync::Arc<crate::nodes::sensor::sparse_repair::Prepared>),
    RgbDespeckle(std::sync::Arc<crate::nodes::sensor::rgb_despeckle::Prepared>),
    ChromaClusters(std::sync::Arc<crate::nodes::sensor::chroma_clusters::Prepared>),
    ChromaRepair(crate::nodes::sensor::chroma_repair::Repair),
    RenderedInput(crate::graph::boundary::RenderedInput),
    FixedPointCalibration(std::sync::Arc<crate::nodes::sensor::fixed_point::Correction>),
    FixedPointColor(std::sync::Arc<crate::nodes::sensor::fixed_point::Transform>),
    ChromaSmooth(crate::nodes::color::chroma::Tapered),
    CodeChromaSmooth(crate::nodes::color::chroma::Recursive),
    SignedRepair(crate::nodes::sensor::signed_repair::Defects),
    SignedDespeckle(crate::nodes::sensor::signed_repair::Despeckle),
    RedDetail(crate::nodes::sensor::red_detail::Params),
    HighlightStream(crate::nodes::color::highlight_stream::Prepared),
    LogReconstruct(crate::nodes::color::log_reconstruction::Prepared),
    CodeGain(crate::nodes::color::code_gain::Prepared),
    RangeReconstruct(std::sync::Arc<crate::nodes::color::range_reconstruction::Prepared>),
    RootDetail(crate::nodes::finish::root_detail::Prepared),
    SignedLinearDetail(crate::nodes::finish::signed_response::LinearDetail),
    SignedPhotographic(crate::nodes::finish::signed_response::Photographic),
    LinearSignedResponse(std::sync::Arc<crate::nodes::finish::signed_response::Prepared>),
    LinearCodeResponse(crate::nodes::finish::code_response::LinearResponse),
    CodeResponse(crate::nodes::finish::code_response::UnsignedResponse),
    Black(calibration::CalibrationParams),
    Calibrate(Calibration),
    Color(crate::nodes::color::matrix::Prepared),
    Repair(std::sync::Arc<camera_repair::Prepared>),
    Despeckle(despeckle::Prepared),
    Highlights(std::sync::Arc<highlight::Prepared>),
    HighlightDensity(highlight::Density),
    ColorField(color_field::Prepared),
    Banding(banding::Description),
    Monochrome(crate::nodes::monochrome::Pass),
    MonoTexture(texture::Prepared),
    MonoSharpen(sharpen::Monochrome),
    NoiseContext(reconstruction::NoiseContext),
    NoiseBase(reconstruction::NoiseBase),
    Column(reconstruction::Column),
    Ratio(reconstruction::Ratio),
    Pattern(pattern::Prepared),
    Texture(crate::nodes::color::texture::Restore),
    StitchLayers(reconstruction::Stitch<super::contract::FilteredTiles>),
    StitchEdges(reconstruction::Stitch<super::contract::EdgeTiles>),
    ColorDq(color_dq::Prepared),
    Saturation(crate::nodes::finish::reference_saturation::Prepared),
    SharpSignal(sharpen::SharpSignal),
    Sharpen(sharpen::Color),
    /// Retain an image under a recipe-owned inspection name without copying it.
    ImageAlias(crate::graph::boundary::ImageAlias),
    PhotographicTone(crate::nodes::finish::photographic::tone::Contrast),
    LinearUniversalSharpen(crate::nodes::finish::photographic::sharpen::Prepared),
    ShadowNeutralGuide(crate::nodes::finish::shadow_neutralize::Guide),
    ShadowNeutralize(crate::nodes::finish::shadow_neutralize::Prepared),
    LinearColorEditor(crate::nodes::finish::color_editor::Prepared),
    PerceptualGrade(crate::nodes::finish::perceptual_grade::Prepared),
    PerceptualMask(crate::nodes::finish::perceptual_grade::Mask),
    AdvancedColor(std::sync::Arc<crate::nodes::finish::advanced_color::Prepared>),
    DehazeEstimate(crate::nodes::finish::dehaze::Analysis),
    Dehaze(crate::nodes::finish::dehaze::Correction),
    LinearBasis(crate::nodes::finish::linear_basis::Basis),
    LinearWhiteBalance(crate::nodes::finish::linear_basis::WhiteBalance),
    TransferLinearGain(crate::nodes::finish::linear_gain::Prepared),
    LinearBrightness(crate::nodes::finish::photographic::tone::Brightness),
    LinearLocalContrast(crate::nodes::finish::photographic::local_contrast::Prepared),
    AdaptiveToneGuide(crate::nodes::finish::tone_equalizer::AdaptiveGuide),
    /// Fits the scene response from whole-photo RGB and its guide.
    AdaptiveToneFit(crate::nodes::finish::adaptive_tone::Fit),
    AdaptiveTone(crate::nodes::finish::adaptive_tone::Apply),
    ExpandBrightnessGuide(crate::nodes::finish::tone_equalizer::Expand),
    ToneMask(crate::nodes::finish::tone_equalizer::ToneMask),
    TonalRanges(crate::nodes::finish::tone_equalizer::Ranges),
    Tone(crate::nodes::finish::tone::Tone),
    Encode(crate::nodes::finish::resize::Encode),
}

impl Operation {
    /// The entire operation returns its first input unchanged, as its only output.
    pub(crate) fn passes_through(&self) -> bool {
        match self {
            Self::Sharpen(p) => p.is_identity(),
            Self::MonoSharpen(p) => p.is_identity(),
            Self::MonoTexture(p) => p.is_identity(),
            Self::DarkOffsetBlueRepair(p) => p.is_identity(),
            Self::GeneralBlueRepair(p) => p.is_identity(),
            Self::LumaClusters(p) => p.is_identity(),
            Self::CalibratedDefects(p) => p.is_identity(),
            Self::AlignLayers(p) => p.is_identity(),
            Self::Defringe(p) => p.is_identity(),
            Self::SignedRepair(p) => p.is_identity(),
            Self::SignedDespeckle(p) => p.is_identity(),
            Self::ChromaClusters(p) => p.is_identity(),
            Self::ChromaRepair(p) => p.is_identity(),
            _ => false,
        }
    }

    /// The output and input that share storage, when known before execution.
    pub(crate) fn storage_alias(&self) -> Option<RewriteSlots> {
        let first = || {
            Some(RewriteSlots {
                input: 0,
                output: 0,
            })
        };
        match self {
            Self::ImageAlias(_) | Self::LinearCodeBase(_) | Self::LinearCodeRgb(_) => first(),
            Self::DirectionalBanding(p) if p.returns_input_tiles() => {
                let ports = p.handles();
                Some(RewriteSlots {
                    input: ports.input.slot(),
                    output: ports.result.slot(),
                })
            }
            Self::TonalRanges(p) if p.passes_through() => first(),
            Self::SparseRepair(p) => match p.handles().blue {
                super::contract::Transform::Pass(pair) => Some(pair.slots()),
                super::contract::Transform::Compute { .. } => None,
            },
            Self::RedDetail(p) if p.passes_through() => first(),
            Self::LinearColorEditor(p) if p.passes_through() => first(),
            Self::CellGain(p) if p.passes_through() => first(),
            Self::SpatialColorGain(p) if p.passes_through() => first(),
            Self::DirectionalBlueRepair(p) if p.is_identity() => Some(p.handles().blue.slots()),
            Self::ChannelNoise(p) => Some(p.handles().source.slots()),
            Self::PoolSignal(p) if p.grid().passes_through() => first(),
            Self::ReduceLayers(p) if p.grid().passes_through() => first(),
            Self::Texture(p) if p.prepared.returns_raw_layers() => {
                let ports = p.handles();
                Some(RewriteSlots {
                    input: ports.raw.slot(),
                    output: ports.layers.slot(),
                })
            }
            _ if self.passes_through() => first(),
            _ => None,
        }
    }

    pub(super) fn account(&self, retained: &mut crate::recipe::RetainedBytes) -> Option<()> {
        crate::graph::on_nodes!(self, |p, _k| p.account_node(retained))
    }

    /// Rebase input coordinates onto the rectangles allowed by the
    /// operation's region requirements. Return the window inherited by outputs.
    pub(crate) fn take_input_windows(
        &mut self,
        storage: &[Option<[u32; 4]>],
    ) -> crate::source::Result<Option<[u32; 4]>> {
        use super::Window;
        let mut kept = None;
        let reads = self.region_requirements().inputs;
        let inherited = reads
            .iter()
            .zip(storage)
            .find(|(input, _)| input.window == Window::Keeps)
            .and_then(|(_, bounds)| *bounds);
        for (input, bounds) in reads.iter().zip(storage) {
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
            return Ok(inherited);
        };
        match self {
            Self::ToneMask(node) => node.set_input_bounds(bounds)?,
            Self::ImageRegion(region) => region.rebase(bounds)?,
            Self::TonalRanges(node) => node.set_input_bounds(bounds),
            Self::Color(node) => node.set_input_bounds(bounds)?,
            Self::Encode(node) => node.set_input_bounds(bounds)?,
            Self::NoiseBase(node) => node.set_input_bounds(bounds)?,
            Self::Column(node) => node.set_input_bounds(bounds)?,
            // The rest keep their input's rectangle, or take none.
            Self::HighlightEvidence(_)
            | Self::PoolSignal(_)
            | Self::ReduceLayers(_)
            | Self::LinearCodeBase(_)
            | Self::LinearCodeRgb(_)
            | Self::CodeChannelMap(_)
            | Self::ChannelNoise(_)
            | Self::ExtractBlue(_)
            | Self::BoxContrast(_)
            | Self::ColumnGain(_)
            | Self::CalibratedDefects(_)
            | Self::AlignLayers(_)
            | Self::Defringe(_)
            | Self::Multiscale(_)
            | Self::ShieldNoise(_)
            | Self::RowGuard(_)
            | Self::DirectionalBanding(_)
            | Self::BluePattern(_)
            | Self::FppdMono(_)
            | Self::FppdColor(_)
            | Self::PurpleFringe(_)
            | Self::PackedLab(_)
            | Self::WaveletContrast(_)
            | Self::ColorSharpen(_)
            | Self::ProportionalSharpen(_)
            | Self::CellGain(_)
            | Self::SpatialColorGain(_)
            | Self::RawColorBlend(_)
            | Self::SectorColor(_)
            | Self::MaskImage(_)
            | Self::BlueGuidedReconstruct(_)
            | Self::ResidualRgb(_)
            | Self::ResidualDetail(_)
            | Self::Source(_)
            | Self::SourcePhaseCells(_)
            | Self::CodeCrop(_)
            | Self::TwoScaleNoise(_)
            | Self::PhaseExtraction(_)
            | Self::PhaseGain(_)
            | Self::BlueRefresh(_)
            | Self::HlpCalibration(_)
            | Self::DirectionalBlueRepair(_)
            | Self::DarkOffsetBlueRepair(_)
            | Self::GeneralBlueRepair(_)
            | Self::BlueMismatch(_)
            | Self::HighlightRestoration(_)
            | Self::BlueDespeckle(_)
            | Self::LumaClusters(_)
            | Self::SparseRepair(_)
            | Self::RgbDespeckle(_)
            | Self::ChromaClusters(_)
            | Self::ChromaRepair(_)
            | Self::RenderedInput(_)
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
            | Self::LinearCodeResponse(_)
            | Self::CodeResponse(_)
            | Self::Black(_)
            | Self::Calibrate(_)
            | Self::Repair(_)
            | Self::Despeckle(_)
            | Self::Highlights(_)
            | Self::HighlightDensity(_)
            | Self::ColorField(_)
            | Self::Banding(_)
            | Self::Monochrome(_)
            | Self::MonoTexture(_)
            | Self::MonoSharpen(_)
            | Self::NoiseContext(_)
            | Self::Ratio(_)
            | Self::Pattern(_)
            | Self::Texture(_)
            | Self::StitchLayers(_)
            | Self::StitchEdges(_)
            | Self::ColorDq(_)
            | Self::Saturation(_)
            | Self::SharpSignal(_)
            | Self::Sharpen(_)
            | Self::ImageAlias(_)
            | Self::PhotographicTone(_)
            | Self::LinearUniversalSharpen(_)
            | Self::ShadowNeutralGuide(_)
            | Self::ShadowNeutralize(_)
            | Self::LinearColorEditor(_)
            | Self::PerceptualGrade(_)
            | Self::PerceptualMask(_)
            | Self::AdvancedColor(_)
            | Self::DehazeEstimate(_)
            | Self::Dehaze(_)
            | Self::LinearBasis(_)
            | Self::LinearWhiteBalance(_)
            | Self::TransferLinearGain(_)
            | Self::LinearBrightness(_)
            | Self::LinearLocalContrast(_)
            | Self::AdaptiveToneGuide(_)
            | Self::AdaptiveToneFit(_)
            | Self::AdaptiveTone(_)
            | Self::ExpandBrightnessGuide(_)
            | Self::Tone(_) => {}
        }
        Ok(inherited)
    }

    pub(crate) fn key(&self, output: &str) -> crate::recipe::Key {
        crate::graph::on_nodes!(self, |p, _k| p.node_key(output))
    }

    pub(crate) fn kind(&self) -> &'static str {
        crate::graph::on_nodes!(self, |_p, k| k)
    }

    pub fn label(&self) -> &'static str {
        crate::graph::on_nodes!(self, |p, _k| p.node_label())
    }
}
