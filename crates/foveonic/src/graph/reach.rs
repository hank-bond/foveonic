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

/// Whether an operation can store only the demanded rectangle of its main
/// output, for consumers that read rectangles.
pub(crate) enum Storage<'a> {
    /// The main output covers its whole domain, or the rectangle the
    /// operation keeps from its inputs.
    Whole,
    /// The main output can cover a demanded rectangle. `stored` is the
    /// rectangle once it does. A session that kept the main output keeps
    /// the `restart` inputs instead while it is stored as a rectangle, since
    /// a rectangle cannot feed a later whole render or another rectangle. `on_rectangle` is the operation
    /// storing the main output on a demanded rectangle, or None when it
    /// would store what it already does. It changes numerical storage, not
    /// the requested semantic domain.
    Rectangle {
        stored: Option<[u32; 4]>,
        restart: &'static [usize],
        on_rectangle: Box<dyn Fn([u32; 4]) -> crate::source::Result<Option<Operation>> + 'a>,
    },
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Input {
    pub footprint: Footprint,
    pub window: Window,
}

/// One declaration per operation: the main output's footprint and window on
/// each input slot, each side output's footprint on the slots it reads, in
/// `Operation::side_outputs` order, and whether the main output can be stored
/// as a rectangle. Lengths are checked when a node is added.
pub(crate) struct Reach<'a> {
    pub inputs: Vec<Input>,
    pub sides: Vec<Vec<(usize, Footprint)>>,
    pub storage: Storage<'a>,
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
/// A main output only, stored whole.
fn main(inputs: Vec<Input>) -> Reach<'static> {
    sided(inputs, Vec::new())
}
/// A main output stored whole, and side outputs.
fn sided(inputs: Vec<Input>, sides: Vec<Vec<(usize, Footprint)>>) -> Reach<'static> {
    Reach {
        inputs,
        sides,
        storage: Storage::Whole,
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
    pub(crate) fn reach(&self) -> Reach<'_> {
        use crate::nodes::finish::{
            adaptive_tone, image_region::Window, photographic, tone_equalizer,
        };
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
            Self::FixedPointColor(_) => sided(vec![whole(Pointwise)], vec![vec![(0, Pointwise)]]),
            Self::FppdMono(_) => main(vec![whole(halo(crate::nodes::sensor::fppd::MONO_SUPPORT))]),
            Self::FppdColor(_) => main(vec![whole(Pointwise)]),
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
            Self::RootDetail(_) => sided(
                vec![whole(Pointwise)],
                vec![vec![(
                    0,
                    halo(crate::nodes::finish::root_detail::SIGNAL_SUPPORT),
                )]],
            ),
            Self::BlueRefresh(_) => main(vec![whole(Pointwise), whole(Global)]),
            Self::HlpCalibration(_) => sided(
                vec![whole(Pointwise), whole(Global)],
                vec![global_side(0..2), global_side(0..2)],
            ),
            Self::Dehaze { .. } => main(vec![whole(Pointwise), whole(Global)]),
            Self::LinearColorEditor { params, .. } => {
                main(vec![whole(Pointwise), whole(halo(params.guide_radius()))])
            }
            Self::CalibratedDefects(_) => main(vec![whole(halo(
                crate::nodes::sensor::calibrated_defects::SUPPORT,
            ))]),
            Self::RawColorBlend(p) => {
                let slots = if p.requires_highlight_mask() { 2 } else { 1 };
                let side: Vec<_> = (0..slots).map(|slot| (slot, Pointwise)).collect();
                sided(
                    vec![whole(halo(crate::nodes::color::raw_color_blend::CHROMA_SUPPORT)); slots],
                    vec![side.clone(), side],
                )
            }
            Self::PurpleFringe(_) => main(vec![whole(halo(
                crate::nodes::color::purple_fringe::SUPPORT,
            ))]),
            Self::ColorSharpen(_) => main(vec![whole(halo(
                crate::nodes::finish::color_sharpen::SUPPORT,
            ))]),
            Self::SharpSignal { scale, .. } => main(vec![whole(halo(
                crate::nodes::finish::sharpen::signal_margin(*scale),
            ))]),
            Self::ResidualDetail(p) => {
                let detail = whole(halo(crate::nodes::color::residual_finish::SUPPORT));
                let mask = whole(if p.half_size_mask() {
                    Global
                } else {
                    Pointwise
                });
                main(vec![detail, detail, mask])
            }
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
            Self::RgbDespeckle(p) => main(vec![whole(halo(p.radius()))]),
            Self::BlueMismatch(_) => main(vec![whole(aligned(
                crate::nodes::sensor::blue_mismatch::SUPPORT,
                crate::nodes::sensor::blue_mismatch::PHASE,
            ))]),
            Self::BlueDespeckle(p) => {
                use crate::nodes::sensor::blue_despeckle::{self as despeckle, Stage};
                main(vec![whole(match p.stage() {
                    Stage::DarkPairs => {
                        aligned(despeckle::DARK_PAIR_SUPPORT, despeckle::DARK_PAIR_PHASE)
                    }
                    Stage::General => halo(despeckle::GENERAL_SUPPORT),
                    Stage::NeighborRange => halo(despeckle::NEIGHBOR_RANGE_SUPPORT),
                })])
            }
            // Compact despeckle reads rings up to its maximum radius. Native
            // extrema repair runs in order and replays its repairs.
            Self::Despeckle(p) => main(match p.needs_sensor_codes() {
                true => vec![
                    whole(halo(p.max_radius())),
                    whole(halo(crate::nodes::sensor::despeckle::SENSOR_CODE_REACH)),
                ],
                false => global(1),
            }),
            Self::ChromaSmooth(p) | Self::CodeChromaSmooth(p) => {
                main(vec![whole(p.support().radius().map_or(Global, halo))])
            }
            Self::Monochrome {
                stage,
                prepared,
                space,
            } => {
                use crate::nodes::monochrome::Stage;
                main(match stage {
                    Stage::Mix | Stage::Expand => vec![whole(Pointwise)],
                    Stage::Directional => vec![whole(halo(prepared.directional_support()))],
                    // The frame is laid out on its own grid.
                    Stage::Border => vec![whole(Global)],
                    // Each column's histogram slides along its whole strip of
                    // rows, summing in order, so a sample's rounding depends on
                    // every row of its strip before it. A moved patch filters
                    // again from both whole inputs.
                    Stage::Histogram(stored) => {
                        return Reach {
                            storage: Storage::Rectangle {
                                stored: *stored,
                                restart: &[0, 1],
                                on_rectangle: Box::new(move |bounds| {
                                    let [w, h, ..] = prepared.params.source;
                                    Ok((bounds != [0, 0, w, h]).then(|| Self::Monochrome {
                                        stage: Stage::Histogram(Some(bounds)),
                                        prepared: prepared.clone(),
                                        space: *space,
                                    }))
                                }),
                            },
                            ..main(global(2))
                        }
                    }
                    Stage::Despeckle => {
                        vec![whole(halo(crate::nodes::monochrome::DESPECKLE_REACH)); 2]
                    }
                    Stage::Signal => vec![whole(halo(crate::nodes::monochrome::SIGNAL_REACH))],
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
            // An expanded guide repeats each of its cells.
            Self::ExpandBrightnessGuide { .. } => {
                main(vec![whole(aligned(0, tone_equalizer::GUIDE_SCALE))])
            }
            // The fit table reaches every sample. The application guide may lie
            // on another grid whose mapping is not declared yet.
            Self::AdaptiveTone {
                window,
                params,
                curve,
                space,
            } => Reach {
                storage: Storage::Rectangle {
                    stored: window.output,
                    restart: &[],
                    on_rectangle: Box::new(move |bounds| {
                        let bounds = params.aligned_output(bounds)?;
                        let [width, height] = params.extent();
                        Ok(
                            (bounds != [0, 0, width, height]).then(|| Self::AdaptiveTone {
                                params: *params,
                                curve: curve.clone(),
                                space: *space,
                                window: Window {
                                    output: Some(bounds),
                                    ..*window
                                },
                            }),
                        )
                    }),
                },
                ..main(vec![
                    whole(aligned(
                        adaptive_tone::REGIONAL_SUPPORT,
                        tone_equalizer::GUIDE_SCALE,
                    )),
                    whole(Global),
                    whole(Global),
                ])
            },
            // An unmapped guide shares the RGB's rectangle; a mapped one lies on
            // another grid whose mapping is not declared yet. Gains interpolate
            // between cells of at most a guide cell of samples.
            Self::TonalRanges {
                sampling,
                window,
                white,
                controls,
                pivot,
                space,
            } => {
                let cell = tone_equalizer::GUIDE_SCALE;
                Reach {
                    storage: Storage::Rectangle {
                        stored: window.output,
                        restart: &[],
                        on_rectangle: Box::new(move |bounds| {
                            Ok(Some(Self::TonalRanges {
                                sampling: *sampling,
                                white: *white,
                                controls: *controls,
                                pivot: *pivot,
                                space: *space,
                                window: Window {
                                    output: Some(bounds),
                                    ..*window
                                },
                            }))
                        }),
                    },
                    ..main(match sampling {
                        None => vec![kept(Pointwise), kept(halo(cell))],
                        Some(_) => vec![kept(aligned(cell, cell)), whole(Global)],
                    })
                }
            }
            // A row correction stored as a rectangle restarts from its input.
            Self::Banding(p) => Reach {
                storage: Storage::Rectangle {
                    stored: p.compact_bounds(),
                    restart: &[0],
                    on_rectangle: Box::new(move |bounds| {
                        if bounds == p.output_bounds() {
                            return Ok(None);
                        }
                        Ok(Some(Self::Banding(p.clone().for_region(bounds)?)))
                    }),
                },
                ..sided(
                    vec![whole(Footprint::Rows {
                        radius: p.patch_side(),
                    })],
                    vec![global_side(0..1)],
                )
            },
            Self::NoiseBase(p) if !p.uses_global_context() => sided(
                vec![read(Footprint::Fixed(p.required_sensor_bounds()))],
                vec![global_side(0..1); 3],
            ),
            Self::NoiseBase(_) => sided(global(2), vec![global_side(0..2); 3]),
            Self::Column { params, .. } => sided(
                vec![read(Footprint::Fixed(params.required_sensor_bounds()))],
                vec![global_side(0..1)],
            ),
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
                    Stage::Correct(Band::Coarse, Axis::Rows) => sided(
                        vec![whole(Pointwise), whole(Global)],
                        vec![global_side(0..2)],
                    ),
                    Stage::Correct(..) => main(vec![whole(Pointwise), whole(Global)]),
                }
            }
            Self::TwoScaleNoise(_) => sided(global(1), vec![vec![(0, Pointwise)]]),
            Self::ChannelNoise(_) => sided(global(1), vec![vec![(0, Pointwise)]]),
            Self::BlueGuidedReconstruct(_) => sided(global(4), vec![global_side(0..4)]),
            Self::HighlightRestoration(p) => {
                let slots = if p.requires_evidence() { 3 } else { 1 };
                let side = global_side(0..slots);
                sided(
                    global(slots),
                    if p.has_recovery_mask() {
                        vec![side.clone(), side]
                    } else {
                        vec![side]
                    },
                )
            }
            Self::GeneralBlueRepair(_) => main(global(2)),
            Self::DirectionalBlueRepair(_) => sided(global(1), vec![global_side(0..1)]),
            Self::DarkOffsetBlueRepair(_) => main(global(1)),
            Self::SparseRepair(_) => sided(global(2), vec![global_side(0..2)]),
            Self::PhaseExtraction(_) => sided(global(1), vec![global_side(0..1)]),
            Self::Black(_) => sided(global(1), vec![global_side(0..1)]),
            Self::NoiseContext(_) => sided(global(1), vec![global_side(0..1)]),
            Self::Ratio(_) => sided(global(2), vec![global_side(0..2)]),
            Self::Pattern { .. } => sided(global(2), vec![global_side(0..2); 2]),
            Self::Texture { prepared, .. } => {
                let slots =
                    1 + usize::from(prepared.needs_base()) + usize::from(prepared.needs_ratio());
                sided(global(slots), vec![global_side(0..slots)])
            }

            // Grid changes whose mapping is not declared yet, and tile atlases.
            Self::HighlightEvidence(_)
            | Self::PoolSignal(_)
            | Self::ReduceLayers { .. }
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
            | Self::ChromaClusters(_)
            | Self::ChromaRepair { .. }
            | Self::DehazeEstimate { .. } => main(global(1)),
            Self::LogReconstruct(_) | Self::Repair(_) | Self::AdaptiveToneFit { .. } => {
                main(global(2))
            }
            Self::ColorField(_) => main(global(5)),

            // Sources have no inputs.
            Self::Source
            | Self::SourcePhaseCells
            | Self::HighlightDensity(_)
            | Self::RenderedInput { .. } => main(Vec::new()),
        }
    }
}
