//! Declares, per operation, how far each output reads each input and which inputs may be rectangles.

use super::Operation;
use crate::graph::contract::PreparedNode as _;
use crate::nodes::sensor::calibration::EncodeParams;
pub(crate) use foveonic_engine::Window;

/// How a render region on an output determines the support region on an input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SupportRule {
    /// Each output sample reads only the same input sample.
    Pointwise,
    /// Each output sample reads input samples up to `radius` away on the same
    /// grid, including any samples an image edge within that distance changes.
    /// The read rectangle widens outward to multiples of `alignment`, the
    /// grid phase the computation depends on.
    Halo { radius: u32, alignment: u32 },
    /// Whole rows within `radius` rows of each output row.
    Rows { radius: u32 },
    /// This rectangle of the input, whatever part of the output is read.
    Fixed([u32; 4]),
    /// The 4x4 photographic resample these parameters describe.
    Resample(EncodeParams),
    /// An output sample can depend on any input sample: whole-image
    /// statistics, ordered or recursive scans, fits and tables, and grid
    /// changes whose mapping is not declared yet.
    Global,
}

pub(crate) type Input = foveonic_engine::Input<SupportRule>;
pub(crate) type RegionRequirements = foveonic_engine::RegionRequirements<SupportRule>;

fn whole(support_rule: SupportRule) -> Input {
    Input {
        support_rule,
        window: Window::Whole,
    }
}
fn kept(support_rule: SupportRule) -> Input {
    Input {
        support_rule,
        window: Window::Keeps,
    }
}
fn read(support_rule: SupportRule) -> Input {
    Input {
        support_rule,
        window: Window::Reads,
    }
}
fn halo(radius: u32) -> SupportRule {
    SupportRule::Halo {
        radius,
        alignment: 1,
    }
}
fn aligned(radius: u32, alignment: u32) -> SupportRule {
    SupportRule::Halo { radius, alignment }
}
fn reads(inputs: Vec<Input>) -> RegionRequirements {
    RegionRequirements {
        inputs,
        overrides: Vec::new(),
    }
}
/// All inputs require the entire image.
fn global(slots: usize) -> Vec<Input> {
    vec![whole(SupportRule::Global); slots]
}
use SupportRule::{Global, Pointwise};

impl Operation {
    /// The single declaration of each operation's spatial reach. There is no
    /// default: a new operation states how far it reads every input. Several
    /// pointwise and local operations depend on absolute position (phase
    /// grids, sensor tables, repair sites); their windows will need a shader
    /// origin as well as a rectangle.
    pub(crate) fn region_requirements(&self) -> RegionRequirements {
        use crate::nodes::finish::{adaptive_tone, photographic, tone_equalizer};
        crate::graph::on_nodes!(
            |p, _k| p.regions(),
            match (self) {
                // Pointwise on one input, with no window yet.
                Self::LinearCodeBase
                | Self::LinearCodeRgb { .. }
                | Self::CodeChannelMap(_)
                | Self::ColumnGain(_)
                | Self::PackedLab(_)
                | Self::CellGain(_)
                | Self::SpatialColorGain { .. }
                | Self::SectorColor(_)
                | Self::MaskImage { .. }
                | Self::LinearCodeResponse { .. }
                | Self::CodeResponse { .. }
                | Self::ColorDq { .. }
                | Self::LinearBasis { .. } => reads(vec![whole(Pointwise)]),
                Self::Color {
                    rectangle: None, ..
                } => reads(vec![whole(Pointwise)]),
                // Pointwise and run on whatever rectangle they are given.
                Self::ImageAlias { .. }
                | Self::Saturation { .. }
                | Self::PhotographicTone { .. }
                | Self::LinearBrightness { .. }
                | Self::LinearWhiteBalance { .. }
                | Self::PerceptualGrade { .. } => reads(vec![kept(Pointwise)]),
                Self::ProportionalSharpen(_)
                | Self::ResidualRgb { .. }
                | Self::MonoSharpen { .. }
                | Self::Sharpen { .. }
                | Self::ShadowNeutralize { .. }
                | Self::AdvancedColor { .. } => reads(vec![whole(Pointwise); 2]),
                Self::TransferLinearGain { .. } => reads(vec![whole(Pointwise); 3]),
                Self::FixedPointColor(_) => reads(vec![whole(Pointwise)]),
                Self::FppdMono(_) =>
                    reads(vec![whole(halo(crate::nodes::sensor::fppd::MONO_SUPPORT))]),
                Self::FppdColor(_) => reads(vec![whole(Pointwise)]),
                // The black-level table reaches every sample.
                Self::Calibrate(_) => reads(vec![whole(Pointwise), whole(Global)]),
                Self::ShieldNoise(_) => reads(vec![whole(Pointwise), whole(Global), whole(Global)]),
                Self::RowGuard(p) => reads(match p.grid() {
                    Some(_) => vec![
                        whole(Pointwise),
                        whole(Global),
                        whole(Global),
                        whole(Global),
                    ],
                    None => global(3),
                }),
                Self::Multiscale(p) => {
                    let filter = whole(aligned(p.support(), p.alignment()));
                    reads(match p.grid() {
                        Some(_) => vec![filter],
                        None => vec![filter, whole(Pointwise), whole(Global)],
                    })
                }
                Self::BlueRefresh(_) => reads(vec![whole(Pointwise), whole(Global)]),
                Self::HlpCalibration(_) => RegionRequirements {
                    inputs: vec![whole(Pointwise), whole(Global)],
                    overrides: vec![(1, Global), (2, Global)],
                },
                Self::Dehaze { .. } => reads(vec![whole(Pointwise), whole(Global)]),
                Self::LinearColorEditor { params, .. } => {
                    reads(vec![whole(Pointwise), whole(halo(params.guide_radius()))])
                }
                Self::CalibratedDefects(_) => reads(vec![whole(halo(
                    crate::nodes::sensor::calibrated_defects::SUPPORT,
                ))]),
                Self::RawColorBlend(p) => {
                    let slots = if p.requires_highlight_mask() { 2 } else { 1 };
                    let support = crate::nodes::color::raw_color_blend::CHROMA_SUPPORT;
                    reads(vec![whole(halo(support)); slots])
                }
                Self::PurpleFringe(_) => reads(vec![whole(halo(
                    crate::nodes::color::purple_fringe::SUPPORT,
                ))]),
                Self::ColorSharpen(_) => reads(vec![whole(halo(
                    crate::nodes::finish::color_sharpen::SUPPORT,
                ))]),
                Self::ResidualDetail(p) => {
                    let detail = whole(halo(crate::nodes::color::residual_finish::SUPPORT));
                    let mask = whole(if p.half_size_mask() {
                        Global
                    } else {
                        Pointwise
                    });
                    reads(vec![detail, detail, mask])
                }
                Self::BoxContrast(p) => reads(vec![whole(halo(p.support()))]),
                Self::WaveletContrast(p) => reads(vec![whole(aligned(p.support(), p.alignment()))]),
                Self::LinearUniversalSharpen { params, .. } => {
                    reads(vec![whole(halo(photographic::sharpen::support(params)))])
                }
                Self::ShadowNeutralGuide { params, .. } => {
                    reads(vec![whole(halo(params.guide_radius()))])
                }
                Self::LinearLocalContrast { params, .. } => reads(vec![whole(halo(
                    photographic::local_contrast::support(params),
                ))]),
                Self::RedDetail(_) => {
                    reads(vec![whole(halo(crate::nodes::sensor::red_detail::SUPPORT))])
                }
                Self::RgbDespeckle(p) => reads(vec![whole(halo(p.radius()))]),
                Self::BlueMismatch(_) => reads(vec![whole(aligned(
                    crate::nodes::sensor::blue_mismatch::SUPPORT,
                    crate::nodes::sensor::blue_mismatch::PHASE,
                ))]),
                Self::BlueDespeckle(p) => {
                    use crate::nodes::sensor::blue_despeckle::{self as despeckle, Stage};
                    reads(vec![whole(match p.stage() {
                        Stage::DarkPairs => {
                            aligned(despeckle::DARK_PAIR_SUPPORT, despeckle::DARK_PAIR_PHASE)
                        }
                        Stage::General => halo(despeckle::GENERAL_SUPPORT),
                        Stage::NeighborRange => halo(despeckle::NEIGHBOR_RANGE_SUPPORT),
                    })])
                }
                // Compact despeckle reads rings up to its maximum radius. Native
                // extrema repair runs in order and replays its repairs.
                Self::Despeckle(p) => reads(match p.needs_sensor_codes() {
                    true => vec![
                        whole(halo(p.max_radius())),
                        whole(halo(crate::nodes::sensor::despeckle::SENSOR_CODE_REACH)),
                    ],
                    false => global(1),
                }),
                Self::ChromaSmooth(p) | Self::CodeChromaSmooth(p) => {
                    reads(vec![whole(p.support().radius().map_or(Global, halo))])
                }
                Self::Monochrome {
                    stage, prepared, ..
                } => {
                    use crate::nodes::monochrome::Stage;

                    reads(match stage {
                        Stage::Mix | Stage::Expand => vec![whole(Pointwise)],
                        Stage::Directional => vec![whole(halo(prepared.directional_support()))],
                        // Each column's histogram slides along its whole strip of
                        // rows, summing in order, so a sample's rounding depends on
                        // every row of its strip before it. A moved patch filters
                        // again from both whole inputs.
                        Stage::Histogram(_) => vec![whole(Global), whole(Pointwise)],
                        Stage::Despeckle => {
                            vec![whole(halo(crate::nodes::monochrome::DESPECKLE_REACH)); 2]
                        }
                        Stage::Signal => vec![whole(halo(crate::nodes::monochrome::SIGNAL_REACH))],
                        // Column means over blocks whose phase follows the image height.
                        Stage::Column => global(2),
                    })
                }
                Self::MonoTexture { controls, scale } => reads(vec![whole(halo(
                    crate::nodes::monochrome::texture::support(*controls, *scale),
                ))]),
                Self::AdaptiveToneGuide { .. } => reads(vec![whole(aligned(
                    tone_equalizer::support(),
                    tone_equalizer::GUIDE_ALIGNMENT,
                ))]),
                Self::ToneMask { .. } => reads(vec![kept(aligned(
                    tone_equalizer::support(),
                    tone_equalizer::GUIDE_ALIGNMENT,
                ))]),
                // An expanded guide repeats each of its cells.
                Self::ExpandBrightnessGuide { .. } => {
                    reads(vec![whole(aligned(0, tone_equalizer::GUIDE_SCALE))])
                }
                // The fit table reaches every sample. The application guide may lie
                // on another grid whose mapping is not declared yet.
                Self::AdaptiveTone { .. } => reads(vec![
                    whole(aligned(
                        adaptive_tone::REGIONAL_SUPPORT,
                        tone_equalizer::GUIDE_SCALE,
                    )),
                    whole(Global),
                    whole(Global),
                ]),
                // An unmapped guide shares the RGB's rectangle; a mapped one lies on
                // another grid whose mapping is not declared yet. Gains interpolate
                // between cells of at most a guide cell of samples.
                Self::TonalRanges { sampling, .. } => {
                    let cell = tone_equalizer::GUIDE_SCALE;
                    reads(match sampling {
                        None => vec![kept(Pointwise), kept(halo(cell))],
                        Some(_) => vec![kept(aligned(cell, cell)), whole(Global)],
                    })
                }
                Self::NoiseBase(p) if !p.uses_global_context() => RegionRequirements {
                    inputs: vec![read(SupportRule::Fixed(p.required_sensor_bounds()))],
                    overrides: vec![(1, Global), (2, Global), (3, Global)],
                },
                Self::NoiseBase(_) => reads(global(2)),
                Self::Column { params, .. } => RegionRequirements {
                    inputs: vec![read(SupportRule::Fixed(params.required_sensor_bounds()))],
                    overrides: vec![(1, Global)],
                },
                Self::Encode { params, .. } if super::operation::native_encoding(params) => {
                    reads(vec![read(SupportRule::Fixed(params.crop))])
                }
                Self::Encode { params, .. } | Self::ResampleRgb { params, .. } => {
                    reads(vec![whole(SupportRule::Resample(*params))])
                }
                Self::Color {
                    rectangle: Some(rectangle),
                    ..
                } => reads(vec![read(SupportRule::Fixed(*rectangle))]),
                // Extraction materializes its complete authored rectangle.
                Self::ImageRegion { prepared, .. } => reads(vec![read(SupportRule::Fixed(
                    prepared
                        .input_bounds(None)
                        .expect("validated extraction rectangle"),
                ))]),
                Self::DirectionalBanding { stage, .. } => {
                    use crate::nodes::color::directional_banding::{Axis, Band, Stage};
                    match stage {
                        Stage::Tiles | Stage::Window | Stage::Measure(..) => reads(global(1)),
                        Stage::Correct(Band::Coarse, Axis::Rows) => RegionRequirements {
                            inputs: vec![whole(Pointwise), whole(Global)],
                            overrides: vec![(1, Global)],
                        },
                        Stage::Correct(..) => reads(vec![whole(Pointwise), whole(Global)]),
                    }
                }
                Self::TwoScaleNoise(_) | Self::ChannelNoise(_) => RegionRequirements {
                    inputs: global(1),
                    overrides: vec![(1, Pointwise)],
                },
                Self::BlueGuidedReconstruct(_) => reads(global(4)),
                Self::GeneralBlueRepair(_) => reads(global(2)),
                Self::DirectionalBlueRepair(_) => reads(global(1)),
                Self::DarkOffsetBlueRepair(_) => reads(global(1)),
                Self::SparseRepair(_) => reads(global(2)),
                Self::Black(_) => reads(global(1)),
                Self::NoiseContext(_) => reads(global(1)),
                Self::Ratio(_) => reads(global(2)),
                Self::Pattern { .. } => reads(global(2)),
                Self::Texture { prepared, .. } => {
                    let slots = 1
                        + usize::from(prepared.needs_base())
                        + usize::from(prepared.needs_ratio());
                    reads(global(slots))
                }

                // Grid changes whose mapping is not declared yet, and tile atlases.
                Self::HighlightEvidence(_) | Self::CodeCrop(_) | Self::StitchLayers { .. } => {
                    reads(global(1))
                }

                // Whole-image statistics, ordered or recursive scans, fits and tables.
                Self::BluePattern(_)
                | Self::FixedPointCalibration(_)
                | Self::SignedRepair(_)
                | Self::SignedDespeckle(_)
                | Self::HighlightStream(_)
                | Self::RangeReconstruct(_)
                | Self::Highlights(_)
                | Self::ChromaClusters(_)
                | Self::ChromaRepair { .. }
                | Self::DehazeEstimate { .. } => reads(global(1)),
                Self::LogReconstruct(_) | Self::AdaptiveToneFit { .. } => reads(global(2)),
                Self::ColorField(_) => reads(global(5)),

                // Sources have no inputs.
                Self::Source
                | Self::SourcePhaseCells { .. }
                | Self::HighlightDensity(_)
                | Self::RenderedInput { .. } => reads(Vec::new()),
            }
        )
    }
}
