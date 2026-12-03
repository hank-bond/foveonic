//! Declares, per operation, how far each output reads each input and which inputs may be rectangles.

use super::Operation;
use crate::nodes::sensor::calibration::EncodeParams;

/// How the samples of one input reach an output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Footprint {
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

/// Whether an operation can run on a rectangle of an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Window {
    /// The input must cover its whole domain.
    Whole,
    /// The operation reads the rectangle; its output starts its own domain.
    Reads,
    /// The output keeps the input's rectangle. Every kept input of one
    /// operation must share the same rectangle.
    Keeps,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Input {
    pub footprint: Footprint,
    pub window: Window,
}

/// One declaration per operation: the main output's footprint and window on
/// each input slot, then each side output's footprint on the slots it reads,
/// in `Operation::side_outputs` order. Lengths are checked when a node is added.
pub(crate) struct Reach {
    pub inputs: Vec<Input>,
    pub sides: Vec<Vec<(usize, Footprint)>>,
}

fn whole(footprint: Footprint) -> Input {
    Input {
        footprint,
        window: Window::Whole,
    }
}
fn kept(footprint: Footprint) -> Input {
    Input {
        footprint,
        window: Window::Keeps,
    }
}
fn read(footprint: Footprint) -> Input {
    Input {
        footprint,
        window: Window::Reads,
    }
}
fn halo(radius: u32) -> Footprint {
    Footprint::Halo {
        radius,
        alignment: 1,
    }
}
fn aligned(radius: u32, alignment: u32) -> Footprint {
    Footprint::Halo { radius, alignment }
}
fn main(inputs: Vec<Input>) -> Reach {
    Reach {
        inputs,
        sides: Vec::new(),
    }
}
/// Every slot read the same way by the main output.
fn global(slots: usize) -> Vec<Input> {
    vec![whole(Footprint::Global); slots]
}
/// A side output that reads `slots` globally.
fn global_side(slots: std::ops::Range<usize>) -> Vec<(usize, Footprint)> {
    slots.map(|slot| (slot, Footprint::Global)).collect()
}

use Footprint::{Global, Pointwise};

impl Operation {
    /// The single declaration of each operation's spatial reach. There is no
    /// default: a new operation states how far it reads every input. Several
    /// pointwise and local operations depend on absolute position (phase
    /// grids, sensor tables, repair sites); their windows will need a shader
    /// origin as well as a rectangle.
    pub(crate) fn reach(&self) -> Reach {
        use crate::nodes::finish::{adaptive_tone, photographic, tone_equalizer};
        match self {
            // Pointwise on one input, with no window yet.
            Self::LinearCodeBase
            | Self::LinearCodeRgb { .. }
            | Self::CodeChannelMap(_)
            | Self::ExtractBlue(_)
            | Self::ColumnGain(_)
            | Self::PackedLab(_)
            | Self::CellGain(_)
            | Self::SpatialColorGain { .. }
            | Self::SectorColor(_)
            | Self::MaskImage { .. }
            | Self::PhaseGain(_)
            | Self::CodeGain(_)
            | Self::LinearSignedResponse(_)
            | Self::LinearCodeResponse { .. }
            | Self::CodeResponse { .. }
            | Self::ColorDq { .. }
            | Self::LinearBasis { .. } => main(vec![whole(Pointwise)]),
            Self::Color {
                rectangle: None, ..
            } => main(vec![whole(Pointwise)]),
            // Pointwise and run on whatever rectangle they are given.
            Self::ImageAlias { .. }
            | Self::Tone { .. }
            | Self::Saturation { .. }
            | Self::PhotographicTone { .. }
            | Self::LinearBrightness { .. }
            | Self::LinearWhiteBalance { .. }
            | Self::PerceptualGrade { .. } => main(vec![kept(Pointwise)]),
            Self::ProportionalSharpen(_)
            | Self::ResidualRgb { .. }
            | Self::SignedLinearDetail(_)
            | Self::SignedPhotographic(_)
            | Self::MonoSharpen { .. }
            | Self::Sharpen { .. }
            | Self::ShadowNeutralize { .. }
            | Self::AdvancedColor { .. } => main(vec![whole(Pointwise); 2]),
            Self::TransferLinearGain { .. } => main(vec![whole(Pointwise); 3]),
            Self::FixedPointColor(_) => Reach {
                inputs: vec![whole(Pointwise)],
                sides: vec![vec![(0, Pointwise)]],
            },
            Self::Fppd(p) => main(vec![whole(if p.mono() {
                halo(crate::nodes::sensor::fppd::MONO_SUPPORT)
            } else {
                Pointwise
            })]),
            // The black-level table reaches every sample.
            Self::Calibrate(_) => main(vec![whole(Pointwise), whole(Global)]),
            Self::ShieldNoise(_) => main(vec![whole(Pointwise), whole(Global), whole(Global)]),
            Self::RowGuard(p) => main(match p.grid() {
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
                main(match p.grid() {
                    Some(_) => vec![filter],
                    None => vec![filter, whole(Pointwise), whole(Global)],
                })
            }
            Self::RootDetail(_) => Reach {
                inputs: vec![whole(Pointwise)],
                sides: vec![vec![(
                    0,
                    halo(crate::nodes::finish::root_detail::SIGNAL_SUPPORT),
                )]],
            },
            Self::BlueRefresh(_) => main(vec![whole(Pointwise), whole(Global)]),
            Self::HlpCalibration(_) => Reach {
                inputs: vec![whole(Pointwise), whole(Global)],
                sides: vec![global_side(0..2), global_side(0..2)],
            },
            Self::Dehaze { .. } => main(vec![whole(Pointwise), whole(Global)]),
            Self::LinearColorEditor { params, .. } => {
                main(vec![whole(Pointwise), whole(halo(params.guide_radius()))])
            }
            Self::CalibratedDefects(_) => main(vec![whole(halo(2))]),
            Self::RawColorBlend(p) => {
                let slots = if p.requires_highlight_mask() { 2 } else { 1 };
                let side: Vec<_> = (0..slots).map(|slot| (slot, Pointwise)).collect();
                Reach {
                    inputs: vec![
                        whole(halo(crate::nodes::color::raw_color_blend::CHROMA_SUPPORT));
                        slots
                    ],
                    sides: vec![side.clone(), side],
                }
            }
            Self::PurpleFringe(_) | Self::ColorSharpen(_) => main(vec![whole(halo(1))]),
            Self::SharpSignal { scale, .. } => main(vec![whole(halo(
                crate::nodes::finish::sharpen::signal_margin(*scale),
            ))]),
            Self::ResidualDetail(_) => main(vec![whole(halo(1)), whole(halo(1)), whole(Pointwise)]),
            Self::BoxContrast(p) => main(vec![whole(halo(p.support()))]),
            Self::WaveletContrast(p) => main(vec![whole(aligned(p.support(), p.alignment()))]),
            Self::LinearUniversalSharpen { params, .. } => {
                main(vec![whole(halo(photographic::sharpen::support(params)))])
            }
            Self::ShadowNeutralGuide { params, .. } => {
                main(vec![whole(halo(params.guide_radius()))])
            }
            Self::LinearLocalContrast { params, .. } => main(vec![whole(halo(
                photographic::local_contrast::support(params),
            ))]),
            Self::RedDetail(_) => {
                main(vec![whole(halo(crate::nodes::sensor::red_detail::SUPPORT))])
            }
            Self::RgbDespeckle(p) => main(vec![whole(halo(p.radius())); 2]),
            Self::BlueMismatch(_) => main(vec![whole(aligned(
                crate::nodes::sensor::blue_mismatch::SUPPORT,
                2,
            ))]),
            Self::BlueDespeckle(p) => {
                use crate::nodes::sensor::blue_despeckle::Stage;
                main(vec![whole(match p.stage() {
                    Stage::DarkPairs => {
                        aligned(crate::nodes::sensor::blue_despeckle::DARK_PAIR_SUPPORT, 2)
                    }
                    Stage::General => halo(2),
                    Stage::NeighborRange => halo(1),
                })])
            }
            // Compact despeckle reads rings up to its maximum radius. Native
            // extrema repair runs in order and replays its repairs.
            Self::Despeckle(p) => main(match p.needs_sensor_codes() {
                true => vec![whole(halo(p.params.detector[1])), whole(halo(1))],
                false => global(1),
            }),
            Self::ChromaSmooth(p) | Self::CodeChromaSmooth(p) => {
                main(vec![whole(match p.support() {
                    crate::nodes::color::chroma::Support::Binomial3 => halo(1),
                    crate::nodes::color::chroma::Support::Box5 => halo(2),
                    crate::nodes::color::chroma::Support::Recursive => Global,
                })])
            }
            Self::Monochrome {
                stage, prepared, ..
            } => {
                use crate::nodes::monochrome::Stage;
                main(match stage {
                    Stage::Mix | Stage::Expand => vec![whole(Pointwise)],
                    Stage::Directional => vec![whole(halo(prepared.directional_support()))],
                    Stage::Histogram => {
                        vec![whole(halo(prepared.histogram_support())), whole(Pointwise)]
                    }
                    // Neighbours two columns away, with special cases in the
                    // first four columns of the image.
                    Stage::Despeckle => vec![whole(halo(4)), whole(halo(4))],
                    Stage::Signal => vec![whole(halo(1))],
                    // Column means over blocks whose phase follows the image height.
                    Stage::Column => global(2),
                })
            }
            Self::MonoTexture { controls, scale } => main(vec![whole(halo(
                crate::nodes::monochrome::texture::support(*controls, *scale),
            ))]),
            Self::AdaptiveToneGuide { .. } => main(vec![whole(aligned(
                tone_equalizer::support(),
                tone_equalizer::GUIDE_ALIGNMENT,
            ))]),
            Self::ToneMask { .. } => main(vec![kept(aligned(
                tone_equalizer::support(),
                tone_equalizer::GUIDE_ALIGNMENT,
            ))]),
            // A doubled guide repeats each cell of two samples.
            Self::ExpandBrightnessGuide { .. } => main(vec![whole(aligned(0, 2))]),
            // The fit table reaches every sample. The application guide may lie
            // on another grid whose mapping is not declared yet.
            Self::AdaptiveTone { .. } => main(vec![
                whole(aligned(adaptive_tone::REGIONAL_SUPPORT, 2)),
                whole(Global),
                whole(Global),
            ]),
            // An unmapped guide shares the RGB's rectangle; a mapped one lies on
            // another grid whose mapping is not declared yet.
            Self::TonalRanges { sampling, .. } => main(match sampling {
                None => vec![kept(Pointwise), kept(halo(2))],
                Some(_) => vec![kept(aligned(2, 2)), whole(Global)],
            }),
            Self::Banding(p) => Reach {
                inputs: vec![whole(Footprint::Rows {
                    radius: p.patch_side(),
                })],
                sides: vec![global_side(0..1)],
            },
            Self::NoiseBase(p) if !p.uses_global_context() => Reach {
                inputs: vec![read(Footprint::Fixed(p.required_sensor_bounds()))],
                sides: vec![global_side(0..1); 3],
            },
            Self::NoiseBase(_) => Reach {
                inputs: global(2),
                sides: vec![global_side(0..2); 3],
            },
            Self::Column { params, .. } => Reach {
                inputs: vec![read(Footprint::Fixed(params.required_sensor_bounds()))],
                sides: vec![global_side(0..1)],
            },
            Self::Encode { params, .. } if super::operation::native_encoding(params) => {
                main(vec![read(Footprint::Fixed(params.crop))])
            }
            Self::Encode { params, .. } | Self::ResampleRgb { params, .. } => {
                main(vec![whole(Footprint::Resample(*params))])
            }
            Self::Color {
                rectangle: Some(rectangle),
                ..
            } => main(vec![read(Footprint::Fixed(*rectangle))]),
            // Extraction materializes its complete authored rectangle.
            Self::ImageRegion { prepared, .. } => main(vec![read(Footprint::Fixed(
                prepared
                    .input_bounds(None)
                    .expect("validated extraction rectangle"),
            ))]),
            Self::DirectionalBanding { stage, .. } => {
                use crate::nodes::color::directional_banding::{Axis, Band, Stage};
                match stage {
                    Stage::Tiles | Stage::Window | Stage::Measure(..) => main(global(1)),
                    Stage::Correct(Band::Coarse, Axis::Rows) => Reach {
                        inputs: vec![whole(Pointwise), whole(Global)],
                        sides: vec![global_side(0..2)],
                    },
                    Stage::Correct(..) => main(vec![whole(Pointwise), whole(Global)]),
                }
            }
            Self::TwoScaleNoise(_) => Reach {
                inputs: global(1),
                sides: vec![vec![(0, Pointwise)]],
            },
            Self::ChannelNoise(_) => Reach {
                inputs: global(1),
                sides: vec![vec![(0, Pointwise)]],
            },
            Self::BlueGuidedReconstruct(_) => Reach {
                inputs: global(4),
                sides: vec![global_side(0..4)],
            },
            Self::HighlightRestoration(p) => {
                let slots = if p.requires_evidence() { 3 } else { 1 };
                let side = global_side(0..slots);
                Reach {
                    inputs: global(slots),
                    sides: if p.has_recovery_mask() {
                        vec![side.clone(), side]
                    } else {
                        vec![side]
                    },
                }
            }
            Self::OrderedBlueRepair(p) => {
                use crate::nodes::sensor::ordered_blue_repair::Stage;
                match p.stage() {
                    Stage::General => main(global(2)),
                    Stage::Directional => Reach {
                        inputs: global(1),
                        sides: vec![global_side(0..1)],
                    },
                    Stage::DarkOffsets => main(global(1)),
                }
            }
            Self::SparseRepair(_) => Reach {
                inputs: global(2),
                sides: vec![global_side(0..2); 2],
            },
            Self::PhaseExtraction(_) => Reach {
                inputs: global(1),
                sides: vec![global_side(0..1)],
            },
            Self::Black(_) => Reach {
                inputs: global(1),
                sides: vec![global_side(0..1)],
            },
            Self::NoiseContext(_) => Reach {
                inputs: global(1),
                sides: vec![global_side(0..1)],
            },
            Self::Ratio(_) => Reach {
                inputs: global(2),
                sides: vec![global_side(0..2)],
            },
            Self::Pattern { .. } => Reach {
                inputs: global(2),
                sides: vec![global_side(0..2); 2],
            },
            Self::Texture { prepared, .. } => {
                let slots =
                    1 + usize::from(prepared.needs_base()) + usize::from(prepared.needs_ratio());
                Reach {
                    inputs: global(slots),
                    sides: vec![global_side(0..slots)],
                }
            }

            // Grid changes whose mapping is not declared yet, and tile atlases.
            Self::HighlightEvidence(_)
            | Self::PoolSignal(_)
            | Self::ReduceLayers { .. }
            | Self::ByteMaskDouble(_)
            | Self::CodeCrop(_)
            | Self::StitchLayers { .. } => main(global(1)),

            // Whole-image statistics, ordered or recursive scans, fits and tables.
            Self::BluePattern(_)
            | Self::LumaClusters(_)
            | Self::FixedPointCalibration(_)
            | Self::SignedRepair(_)
            | Self::SignedDespeckle(_)
            | Self::HighlightStream(_)
            | Self::RangeReconstruct(_)
            | Self::Highlights(_)
            | Self::DehazeEstimate { .. } => main(global(1)),
            Self::LogReconstruct(_)
            | Self::Repair(_)
            | Self::ChromaClusters(_)
            | Self::ChromaRepair { .. }
            | Self::AdaptiveToneFit { .. } => main(global(2)),
            Self::ColorField(_) => main(global(5)),

            // Sources have no inputs.
            Self::Source
            | Self::SourcePhaseCells
            | Self::EmptyDefectFlags(_)
            | Self::HighlightDensity(_)
            | Self::RenderedInput { .. } => main(Vec::new()),
        }
    }
}
