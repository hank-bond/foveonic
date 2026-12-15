//! Describes each prepared operation's typed inputs and named output grids.

use super::{DataType, Operation};
use crate::{color_space::ColorSpace, nodes::monochrome::Stage as MonoStage};
use foveonic_engine::Geometry::{Fixed, Inherited};

pub(crate) type Ports = foveonic_engine::Ports<DataType>;

pub(crate) trait RenderNode {
    fn ports(&self) -> Ports;
}

impl RenderNode for Operation {
    fn ports(&self) -> Ports {
        use DataType::*;
        match self {
            Self::HighlightEvidence(p) => Ports::new(
                vec![CorrectedSensorRgb],
                "highlight-restoration.evidence",
                HighlightEvidence,
                Fixed(p.grid().output_extent()),
            ),
            Self::PoolSignal(p) => p.ports(),
            Self::ReduceLayers { prepared, data } => Ports::new(
                vec![*data],
                "preview.layers",
                *data,
                Fixed(prepared.output_extent()),
            ),
            Self::ResampleRgb { params, space } => Ports::new(
                vec![LinearRgb(*space)],
                "preview.framed-linear",
                LinearRgb(*space),
                Fixed([params.output[0], params.output[1]]),
            ),
            Self::ImageRegion {
                prepared,
                data,
                output,
            } => Ports::new(vec![*data], output, *data, Fixed(prepared.extent())),
            Self::PackedLab(p) => {
                use crate::nodes::color::packed_lab::Direction;
                match p.direction() {
                    Direction::Forward => Ports::new(
                        vec![UnsignedCodeRgb],
                        "local-contrast.lab",
                        PackedLabCodes,
                        Fixed(p.extent()),
                    ),
                    Direction::Inverse => Ports::new(
                        vec![PackedLabCodes],
                        "local-contrast.rgb",
                        UnsignedCodeRgb,
                        Fixed(p.extent()),
                    ),
                }
            }
            Self::BoxContrast(_) => Ports::new(
                vec![UnsignedCodeRgb],
                "local-contrast.rgb",
                UnsignedCodeRgb,
                Inherited,
            ),
            Self::WaveletContrast(p) => Ports::new(
                vec![PackedLabCodes],
                "local-contrast.filtered-lab",
                PackedLabCodes,
                Fixed(p.extent()),
            ),
            Self::ChannelNoise(p) => {
                let geometry = Fixed(p.extent());
                Ports::new(
                    vec![CorrectedSensorRgb],
                    "noise.rgb",
                    CorrectedSensorRgb,
                    geometry,
                )
                .with_side("noise.source-after", CorrectedSensorRgb, geometry)
            }
            Self::ExtractBlue(_) => Ports::new(
                vec![CorrectedSensorRgb],
                "blue-channel.codes",
                CorrectedSensorBlue,
                Inherited,
            ),
            Self::CodeChannelMap(p) => Ports::new(
                vec![UnsignedCodeRgb],
                "channel-map.rgb",
                UnsignedCodeRgb,
                Fixed(p.extent()),
            ),
            Self::ColorSharpen(p) => Ports::new(
                vec![UnsignedCodeRgb],
                "color-sharpen.rgb",
                UnsignedCodeRgb,
                Fixed(p.extent()),
            ),
            Self::ProportionalSharpen(p) => Ports::new(
                vec![UnsignedCodeRgb, SignedDetail],
                "sharpen.rgb",
                UnsignedCodeRgb,
                Fixed(p.extent()),
            ),
            Self::FppdMono(_) => Ports::new(
                vec![CorrectedSensorBlue],
                "phase-detection.blue",
                CorrectedSensorBlue,
                Inherited,
            ),
            Self::BluePattern(_) => Ports::new(
                vec![CorrectedSensorBlue],
                "blue-pattern.blue",
                CorrectedSensorBlue,
                Inherited,
            ),
            Self::CellGain(_) => Ports::new(
                vec![CorrectedSensorBlue],
                "shading.blue",
                CorrectedSensorBlue,
                Inherited,
            ),
            Self::FppdColor(_) => Ports::new(
                vec![CorrectedSensorRgb],
                "phase-detection.rgb",
                CorrectedSensorRgb,
                Inherited,
            ),
            Self::PurpleFringe(_) => Ports::new(
                vec![CorrectedSensorRgb],
                "purple-fringe.rgb",
                CorrectedSensorRgb,
                Inherited,
            ),
            Self::SpatialColorGain { output, .. } => Ports::new(
                vec![CorrectedSensorRgb],
                output,
                CorrectedSensorRgb,
                Inherited,
            ),
            Self::SectorColor(_) => Ports::new(
                vec![CorrectedSensorRgb],
                "sector-color.rgb",
                CorrectedSensorRgb,
                Inherited,
            ),
            Self::RawColorBlend(p) => {
                let inputs = if p.requires_highlight_mask() {
                    vec![CorrectedSensorRgb, HighlightMask]
                } else {
                    vec![CorrectedSensorRgb]
                };
                Ports::new(inputs, "raw-color.rgb", CorrectedSensorRgb, Inherited)
                    .with_side("raw-color.neutralized", CorrectedSensorRgb, Inherited)
                    .with_side("raw-color.response", CorrectedSensorRgb, Inherited)
            }
            Self::MaskImage { output, .. } => {
                Ports::new(vec![HighlightMask], output, SensorMask, Inherited)
            }
            Self::BlueGuidedReconstruct(p) => {
                let geometry = Fixed(p.output_extent());
                Ports::new(
                    vec![
                        CorrectedSensorRgb,
                        CorrectedSensorRgb,
                        CorrectedSensorRgb,
                        CorrectedSensorBlue,
                    ],
                    "reconstruction.rgb",
                    UnsignedCodeRgb,
                    geometry,
                )
                .with_side("reconstruction.residual", LuminanceRatio, geometry)
            }
            Self::ResidualRgb { .. } => Ports::new(
                vec![UnsignedCodeRgb, LuminanceRatio],
                "residual.rgb",
                UnsignedCodeRgb,
                Inherited,
            ),
            Self::ResidualDetail(_) => Ports::new(
                vec![UnsignedCodeRgb, LuminanceRatio, HighlightMask],
                "reconstruction.detail",
                SignedDetail,
                Inherited,
            ),
            Self::Source => Ports::new(vec![], "sensor.layers", SensorLayers, Inherited),
            Self::CalibratedDefects(p) => {
                Ports::new(vec![SensorLayers], p.output(), SensorLayers, Inherited)
            }
            Self::Multiscale(p) => {
                let (inputs, data) = if p.grid().is_some() {
                    (vec![CalibratedLayers], CalibratedLayers)
                } else {
                    (vec![SensorLayers, SensorLayers, BlackLevels], SensorLayers)
                };
                Ports::new(inputs, "multiscale.layers", data, Fixed(p.extent()))
            }
            Self::ShieldNoise(p) => Ports::new(
                vec![SensorLayers, SensorLayers, BlackLevels],
                "shield-noise.layers",
                SensorLayers,
                Fixed(p.extent()),
            ),
            Self::RowGuard(p) => {
                let (inputs, data) = if p.grid().is_some() {
                    (
                        vec![CalibratedLayers, SensorLayers, SensorLayers, BlackLevels],
                        CalibratedLayers,
                    )
                } else {
                    (vec![SensorLayers, SensorLayers, BlackLevels], SensorLayers)
                };
                Ports::new(inputs, "row-guard.layers", data, Fixed(p.extent()))
            }
            Self::ColumnGain(p) => {
                let (name, data) = if p.is_triplets() {
                    ("column-gain.layers", SensorLayers)
                } else {
                    ("column-gain.phase-cells", PhaseCells)
                };
                Ports::new(vec![data], name, data, Inherited)
            }
            Self::SourcePhaseCells { extent } => {
                Ports::new(vec![], "sensor.phase-cells", PhaseCells, Fixed(*extent))
            }
            Self::CodeCrop(p) => Ports::new(
                vec![UnsignedCodeRgb],
                "crop.rgb",
                UnsignedCodeRgb,
                Fixed(p.extent()),
            ),
            Self::LinearCodeBase => Ports::new(
                vec![UnsignedCodeRgb],
                "base.linear-codes",
                LinearCodeRgb,
                Inherited,
            ),
            Self::BlueMismatch(_) => Ports::new(
                vec![CorrectedSensorBlue],
                "blue-mismatch.blue",
                CorrectedSensorBlue,
                Inherited,
            ),
            Self::BlueDespeckle(p) => Ports::new(
                vec![CorrectedSensorBlue],
                match p.stage() {
                    crate::nodes::sensor::blue_despeckle::Stage::DarkPairs => {
                        "luma-despeckle.dark-pairs"
                    }
                    crate::nodes::sensor::blue_despeckle::Stage::General => "luma-despeckle.blue",
                    crate::nodes::sensor::blue_despeckle::Stage::NeighborRange => {
                        "neighbor-range-despeckle.blue"
                    }
                },
                CorrectedSensorBlue,
                Inherited,
            ),
            Self::LumaClusters(_) => Ports::new(
                vec![CorrectedSensorBlue],
                "luma-clusters.blue",
                CorrectedSensorBlue,
                Inherited,
            ),
            Self::PhaseGain(_) => Ports::new(
                vec![CorrectedSensorBlue],
                "phase-gain.blue",
                CorrectedSensorBlue,
                Inherited,
            ),
            Self::DirectionalBlueRepair(_) => Ports::new(
                vec![CorrectedSensorBlue],
                "luma-repair.directional",
                CorrectedSensorBlue,
                Inherited,
            )
            .with_side("luma-repair.defects", DefectMap, Inherited),
            Self::DarkOffsetBlueRepair(_) => Ports::new(
                vec![CorrectedSensorBlue],
                "luma-repair.dark-offsets",
                CorrectedSensorBlue,
                Inherited,
            ),
            Self::GeneralBlueRepair(_) => Ports::new(
                vec![CorrectedSensorBlue, DefectMap],
                "luma-repair.blue",
                CorrectedSensorBlue,
                Inherited,
            ),
            Self::HighlightRestoration(p) => {
                let inputs = if p.requires_evidence() {
                    vec![CorrectedSensorRgb, HighlightEvidence, CorrectedSensorRgb]
                } else {
                    vec![CorrectedSensorRgb]
                };
                let ports = Ports::new(
                    inputs,
                    "highlight-restoration.rgb",
                    CorrectedSensorRgb,
                    Inherited,
                )
                .with_side("highlight-restoration.mask", HighlightMask, Inherited);
                if p.has_recovery_mask() {
                    ports.with_side(
                        "highlight-restoration.recovery-flags",
                        HighlightMask,
                        Inherited,
                    )
                } else {
                    ports
                }
            }
            Self::TwoScaleNoise(_) => Ports::new(
                vec![CorrectedSensorRgb],
                "noise.rgb",
                CorrectedSensorRgb,
                Inherited,
            )
            .with_side("noise.source-after", CorrectedSensorRgb, Inherited),
            Self::RgbDespeckle(_) => Ports::new(
                vec![CorrectedSensorRgb],
                "chroma-despeckle.rgb",
                CorrectedSensorRgb,
                Inherited,
            ),
            Self::ChromaClusters(_) => Ports::new(
                vec![CorrectedSensorRgb],
                "chroma-clusters.rgb",
                CorrectedSensorRgb,
                Inherited,
            ),
            Self::ChromaRepair { stage, .. } => Ports::new(
                vec![CorrectedSensorRgb],
                match stage {
                    crate::nodes::sensor::chroma_repair::Stage::Single => "chroma-repair.single",
                    crate::nodes::sensor::chroma_repair::Stage::General => "chroma-repair.rgb",
                },
                CorrectedSensorRgb,
                Inherited,
            ),
            Self::BlueRefresh(_) => Ports::new(
                vec![CorrectedSensorRgb, CorrectedSensorBlue],
                "blue-refresh.rgb",
                CorrectedSensorRgb,
                Inherited,
            ),
            Self::HlpCalibration(p) => Ports::new(
                vec![CorrectedSensorRgb, CorrectedSensorBlue],
                "hlp.rgb",
                CorrectedSensorRgb,
                Inherited,
            )
            .with_side("hlp.blue", CorrectedSensorBlue, Fixed(p.blue_extent()))
            .with_side("hlp.scratch", CorrectedSensorRgb, Fixed(p.scratch_extent())),
            Self::SparseRepair(p) => Ports::new(
                vec![CorrectedSensorRgb, CorrectedSensorBlue],
                "hlp-repair.rgb",
                CorrectedSensorRgb,
                Inherited,
            )
            .with_side(
                "hlp-repair.blue",
                CorrectedSensorBlue,
                Fixed(p.blue_extent()),
            ),
            Self::PhaseExtraction(p) => p.ports(),
            Self::RenderedInput { data } => Ports::new(vec![], "import.image", *data, Inherited),
            Self::FixedPointCalibration(_) => Ports::new(
                vec![SensorLayers],
                "calibration.layers",
                CalibratedLayers,
                Inherited,
            ),
            Self::FixedPointColor(p) => Ports::new(
                vec![CalibratedLayers],
                "color.codes",
                match p.output_scale {
                    crate::nodes::sensor::fixed_point::CodeScale::Normalized => NormalizedCodeRgb,
                    crate::nodes::sensor::fixed_point::CodeScale::Ready => LinearCodeRgb,
                },
                Inherited,
            )
            .with_side("color.corrected-layers", CalibratedLayers, Inherited),
            Self::RangeReconstruct(_) => Ports::new(
                vec![CalibratedLayers],
                "reconstruction.codes",
                LinearCodeRgb,
                Inherited,
            ),
            Self::RootDetail(_) => {
                Ports::new(vec![LinearCodeRgb], "root.rgb", SignedCodeRgb, Inherited).with_side(
                    "detail.signal",
                    SignedDetail,
                    Inherited,
                )
            }
            Self::CodeGain(_) => Ports::new(
                vec![NormalizedCodeRgb],
                "color.gained-codes",
                LinearCodeRgb,
                Inherited,
            ),
            Self::LogReconstruct(_) => Ports::new(
                vec![NormalizedCodeRgb, CalibratedLayers],
                "reconstruction.codes",
                LinearCodeRgb,
                Inherited,
            ),
            Self::HighlightStream(_) => Ports::new(
                vec![CalibratedLayers],
                "highlight.layers",
                CalibratedLayers,
                Inherited,
            ),
            Self::SignedRepair(_) => Ports::new(
                vec![CalibratedLayers],
                "repair.layers",
                CalibratedLayers,
                Inherited,
            ),
            Self::SignedDespeckle(_) => Ports::new(
                vec![CalibratedLayers],
                "despeckle.layers",
                CalibratedLayers,
                Inherited,
            ),
            Self::RedDetail(_) => Ports::new(
                vec![CalibratedLayers],
                "red-detail.layers",
                CalibratedLayers,
                Inherited,
            ),
            Self::ChromaSmooth(p) => Ports::new(
                vec![CalibratedLayers],
                {
                    if p.params.shape[2] == 0 {
                        "chroma.small-layers"
                    } else {
                        "chroma.layers"
                    }
                },
                CalibratedLayers,
                Inherited,
            ),
            Self::CodeChromaSmooth(_) => Ports::new(
                vec![LinearCodeRgb],
                "chroma.rgb-codes",
                LinearCodeRgb,
                Inherited,
            ),
            Self::SignedLinearDetail(_) => Ports::new(
                vec![SignedCodeRgb, SignedDetail],
                "detail.linear-codes",
                LinearCodeRgb,
                Inherited,
            ),
            Self::CodeResponse { space, .. } => Ports::new(
                vec![UnsignedCodeRgb],
                "tone.rgb",
                ToneMappedRgb(*space),
                Inherited,
            ),
            Self::SignedPhotographic(_) => Ports::new(
                vec![SignedCodeRgb, SignedDetail],
                "tone.rgb",
                ToneMappedRgb(ColorSpace::ProPhotoRgb),
                Inherited,
            ),
            Self::Black(_) => {
                Ports::new(vec![SensorLayers], "black.levels", BlackLevels, Inherited).with_side(
                    "black.histogram",
                    Histogram,
                    Inherited,
                )
            }
            Self::Calibrate(_) => Ports::new(
                vec![SensorLayers, BlackLevels],
                "calibration.layers",
                CalibratedLayers,
                Inherited,
            ),
            Self::Color {
                rectangle, space, ..
            } => Ports::new(
                vec![CalibratedLayers],
                "color.rgb",
                LinearRgb(*space),
                rectangle.map_or(Inherited, |[l, t, r, b]| {
                    Fixed([r.saturating_sub(l), b.saturating_sub(t)])
                }),
            ),
            Self::Repair(_) => Ports::new(
                vec![CalibratedLayers, SensorLayers],
                "repair.layers",
                CalibratedLayers,
                Inherited,
            ),
            Self::Despeckle(p) => {
                let inputs = if p.needs_sensor_codes() {
                    vec![CalibratedLayers, SensorLayers]
                } else {
                    vec![CalibratedLayers]
                };
                Ports::new(inputs, "despeckle.layers", CalibratedLayers, Inherited)
            }
            Self::Highlights(_) => Ports::new(
                vec![CalibratedLayers],
                "highlight.layers",
                CalibratedLayers,
                Inherited,
            ),
            Self::Banding(p) => {
                let [l, t, r, b] = p.output_bounds();
                let geometry = Fixed([r - l, b - t]);
                Ports::new(
                    vec![CalibratedLayers],
                    "banding.layers",
                    CalibratedLayers,
                    geometry,
                )
                .with_side("banding.rows", RowTable, geometry)
            }
            Self::HighlightDensity(_) => {
                Ports::new(vec![], "highlight.density", ScalarField, Inherited)
            }
            Self::ColorField(_) => Ports::new(
                vec![
                    CalibratedLayers,
                    SensorLayers,
                    BlackLevels,
                    CalibratedLayers,
                    CalibratedLayers,
                ],
                "highlight.layers",
                CalibratedLayers,
                Inherited,
            ),
            Self::Monochrome { stage, space, .. } => {
                let (inputs, data) = match stage {
                    MonoStage::Mix => (vec![CalibratedLayers], Monochrome),
                    MonoStage::Directional => (vec![Monochrome], Monochrome),
                    MonoStage::Column | MonoStage::Histogram(_) | MonoStage::Despeckle => {
                        (vec![Monochrome, Monochrome], Monochrome)
                    }
                    MonoStage::Signal => (vec![Monochrome], SignedDetail),
                    MonoStage::Expand => (vec![Monochrome], LinearRgb(*space)),
                };
                Ports::new(inputs, stage.output_name(), data, stage.geometry())
            }
            Self::MonoSharpen { space, .. } => Ports::new(
                vec![LinearRgb(*space), SignedDetail],
                "sharpen.rgb",
                LinearRgb(*space),
                Inherited,
            ),
            Self::NoiseContext(p) => {
                let geometry = Fixed(crate::nodes::color::reconstruction::context_extent(*p));
                Ports::new(
                    vec![CalibratedLayers],
                    "noise.global-context",
                    CalibratedLayers,
                    geometry,
                )
                .with_side("noise.global-edges", ScalarField, geometry)
            }
            Self::NoiseBase(p) => {
                let inputs = if p.uses_global_context() {
                    vec![CalibratedLayers, ScalarField]
                } else {
                    vec![CalibratedLayers]
                };
                let projected = Fixed(p.output_extent());
                Ports::new(inputs, "noise.tiles", FilteredTiles, Inherited)
                    .with_side("noise.layers", CalibratedLayers, projected)
                    .with_side("noise.edges", ScalarField, projected)
                    .with_side("noise.pattern-seed-tiles", PatternSeedTiles, Inherited)
            }
            Self::Column { params, .. } => Ports::new(
                vec![CalibratedLayers],
                "column.tiles",
                ConditionedTiles,
                Inherited,
            )
            .with_side(
                "column.layers",
                CalibratedLayers,
                Fixed(params.output_extent()),
            ),
            Self::DirectionalBanding { prepared, stage } => {
                use crate::nodes::color::directional_banding::{Axis, Band, Stage};
                let (inputs, data) = match stage {
                    Stage::Tiles => (vec![CalibratedLayers], ConditionedTiles),
                    Stage::Window => (vec![ConditionedTiles], ConditionedTiles),
                    Stage::Measure(..) => (vec![ConditionedTiles], BandEstimates),
                    Stage::Correct(..) => (vec![ConditionedTiles, BandEstimates], ConditionedTiles),
                };
                let ports = Ports::new(inputs, stage.output(), data, Inherited);
                if matches!(stage, Stage::Correct(Band::Coarse, Axis::Rows)) {
                    ports.with_side(
                        "column.layers",
                        CalibratedLayers,
                        Fixed(prepared.params().output_extent()),
                    )
                } else {
                    ports
                }
            }
            Self::Ratio(p) => Ports::new(
                vec![ConditionedTiles, FilteredTiles],
                "detail.raw-ratio-tiles",
                RatioTiles,
                Inherited,
            )
            .with_side("detail.raw-ratio", LuminanceRatio, Fixed(p.output_extent())),
            Self::Pattern { params, .. } => {
                let geometry = Fixed(params.output_extent());
                Ports::new(
                    vec![RatioTiles, PatternSeedTiles],
                    "detail.ratio-tiles",
                    RatioTiles,
                    Inherited,
                )
                .with_side("detail.ratio", LuminanceRatio, geometry)
                .with_side("pattern.mask", ScalarField, geometry)
            }
            Self::Texture { params, prepared } => {
                let mut inputs = vec![ConditionedTiles];
                if prepared.needs_base() {
                    inputs.push(FilteredTiles);
                }
                if prepared.needs_ratio() {
                    inputs.push(RatioTiles);
                }
                Ports::new(inputs, "texture.layers-tiles", FilteredTiles, Inherited).with_side(
                    "texture.change",
                    LuminanceRatio,
                    Fixed(params.output_extent()),
                )
            }
            Self::StitchLayers { params } => Ports::new(
                vec![FilteredTiles],
                "reconstruction.layers",
                CalibratedLayers,
                Fixed(params.output_extent()),
            ),
            Self::ColorDq { space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "color-dq.rgb",
                LinearRgb(*space),
                Inherited,
            ),
            Self::Saturation { space, .. } => Ports::new(
                vec![ToneMappedRgb(*space)],
                "saturation.rgb",
                ToneMappedRgb(*space),
                Inherited,
            ),
            Self::SharpSignal { space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "detail.signal",
                SignedDetail,
                Inherited,
            ),
            Self::Sharpen { space, .. } => Ports::new(
                vec![LinearRgb(*space), SignedDetail],
                "sharpen.rgb",
                LinearRgb(*space),
                Inherited,
            ),
            Self::ShadowNeutralGuide { space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "shadow-neutralize.guide",
                ShadowColorGuide,
                Inherited,
            ),
            Self::ShadowNeutralize { space, .. } => Ports::new(
                vec![LinearRgb(*space), ShadowColorGuide],
                "shadow-neutralize.rgb",
                LinearRgb(*space),
                Inherited,
            ),
            Self::LinearColorEditor { space, .. } => Ports::new(
                vec![LinearRgb(*space); 2],
                "color-editor.rgb",
                LinearRgb(*space),
                Inherited,
            ),
            Self::PerceptualGrade { params, space } => Ports::new(
                vec![LinearRgb(*space)],
                params.name(),
                if params.is_mask() {
                    ScalarField
                } else {
                    LinearRgb(*space)
                },
                Inherited,
            ),
            Self::MonoTexture { .. } => {
                Ports::new(vec![Monochrome], "mono.texture", Monochrome, Inherited)
            }
            Self::LinearBasis { data, space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "dng.linear-color-edits",
                *data,
                Inherited,
            ),
            Self::LinearWhiteBalance { space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "white-balance.rgb",
                LinearRgb(*space),
                Inherited,
            ),
            Self::AdvancedColor { space, .. } => Ports::new(
                vec![LinearRgb(*space); 2],
                "advanced-color.rgb",
                LinearRgb(*space),
                Inherited,
            ),
            Self::DehazeEstimate { space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "dehaze.analysis",
                DehazeAnalysis,
                Inherited,
            ),
            Self::Dehaze { space, .. } => Ports::new(
                vec![LinearRgb(*space), DehazeAnalysis],
                "dehaze.rgb",
                LinearRgb(*space),
                Inherited,
            ),
            Self::TransferLinearGain { data, space } => Ports::new(
                vec![*data, LinearRgb(*space), LinearRgb(*space)],
                "dng.linear-edits",
                *data,
                Inherited,
            ),
            Self::LinearCodeRgb { space, .. } => Ports::new(
                vec![LinearCodeRgb],
                "linear.codes",
                LinearRgb(*space),
                Inherited,
            ),
            Self::LinearSignedResponse(_) => Ports::new(
                vec![LinearRgb(ColorSpace::ProPhotoRgb)],
                "tone.rgb",
                ToneMappedRgb(ColorSpace::ProPhotoRgb),
                Inherited,
            ),
            Self::LinearCodeResponse { space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "tone.rgb",
                ToneMappedRgb(*space),
                Inherited,
            ),
            Self::LinearUniversalSharpen { space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "linear.sharpen",
                LinearRgb(*space),
                Inherited,
            ),
            Self::LinearBrightness { space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "linear.brightness",
                LinearRgb(*space),
                Inherited,
            ),
            Self::LinearLocalContrast { space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "linear.local-contrast",
                LinearRgb(*space),
                Inherited,
            ),
            Self::ImageAlias { data, output, .. } => {
                Ports::new(vec![*data], output, *data, Inherited)
            }
            Self::PhotographicTone { space, .. } => Ports::new(
                vec![ToneMappedRgb(*space)],
                "finish.tone",
                ToneMappedRgb(*space),
                Inherited,
            ),
            Self::AdaptiveToneGuide { guide, space } => Ports::new(
                vec![LinearRgb(*space)],
                "base-response.guide",
                BrightnessGuide,
                Fixed(guide.extent()),
            ),
            Self::ToneMask { guide, space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "tonal-ranges.guide",
                BrightnessGuide,
                Fixed(guide.extent()),
            ),
            Self::ExpandBrightnessGuide { guide, output } => Ports::new(
                vec![BrightnessGuide],
                output,
                ScalarField,
                Fixed(guide.extent()),
            ),
            Self::AdaptiveToneFit { space, .. } => Ports::new(
                vec![LinearRgb(*space), BrightnessGuide],
                "base-response.fit",
                AdaptiveToneFit,
                Inherited,
            ),
            Self::AdaptiveTone { window, space, .. } => Ports::new(
                vec![LinearRgb(*space), BrightnessGuide, AdaptiveToneFit],
                "base-response.rgb",
                LinearRgb(*space),
                window
                    .output
                    .map_or(Inherited, |[l, t, r, b]| Fixed([r - l, b - t])),
            ),
            Self::TonalRanges { window, space, .. } => Ports::new(
                vec![LinearRgb(*space), BrightnessGuide],
                "tonal-ranges.rgb",
                LinearRgb(*space),
                window
                    .output
                    .map_or(Inherited, |[l, t, r, b]| Fixed([r - l, b - t])),
            ),
            Self::Tone { space, .. } => Ports::new(
                vec![LinearRgb(*space)],
                "tone.rgb",
                ToneMappedRgb(*space),
                Inherited,
            ),
            Self::Encode {
                params,
                space,
                destination,
                ..
            } => Ports::new(
                vec![ToneMappedRgb(*space)],
                "export.rgb16",
                EncodedRgb16(*destination),
                Fixed([params.output[0], params.output[1]]),
            ),
        }
    }
}
