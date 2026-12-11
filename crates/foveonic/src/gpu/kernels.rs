//! Registers compute kernels and builds pipelines from the owning node shaders.

use super::Gpu;
use crate::source::Result;

const ROW_GUARD_SHADER: &str = concat!(
    include_str!("../nodes/sensor/calibration_common.wgsl"),
    "\n",
    include_str!("../nodes/sensor/row_guard.wgsl")
);

#[derive(Clone, Copy)]
pub enum Kernel {
    LinearBasis,
    TransferLinearGain,
    ColorEditorMap,
    ColorEditorFilter,
    ColorEditorApply,
    ColorEditorPick,
    WhiteBalancePick,
    PerceptualGrade,
    AdvancedColor,
    DehazePrepare,
    DehazeBrightnessHistogram,
    DehazeBrightnessEstimate,
    DehazeHorizontal,
    DehazeVertical,
    DehazeMinimumPrepare,
    DehazeMinimumExpand,
    #[cfg(test)]
    DehazeEstimate,
    DehazePartition,
    DehazeMerge,
    DehazeTailPartition,
    DehazeTailMerge,
    DehazeApply,
    MonoTextureExtract,
    MonoTextureBlur,
    MonoTextureApply,
    CodeChannelMap,
    ExtractBlue,
    ChannelNoiseReplace,
    NeighborhoodNoiseStats,
    NeighborhoodDecorrelate,
    ChromaticRatio,
    BoxContrastHorizontal,
    BoxContrastApply,
    ColumnGain,
    CapAccumulate,
    CapProfiles,
    CapDefects,
    CalibratedDefectRepair,
    MultiscalePrepare,
    MultiscalePrepareCalibrated,
    MultiscaleDownsample,
    MultiscaleMoments,
    MultiscaleCoefficients,
    MultiscaleAverage,
    MultiscaleApply,
    MultiscaleFinish,
    MultiscaleFinishCalibrated,
    ShieldHistogram,
    ShieldGuard,
    ShieldProfile,
    ShieldCenter,
    ShieldPredict,
    ShieldReduce,
    ShieldApply,
    RowGuardEvidence,
    RowGuardEvidenceReduced,
    RowGuardProfiles,
    RowGuardRobust,
    RowGuardReliability,
    RowGuardHighpass,
    RowGuardMean,
    RowGuardConfidence,
    RowGuardHorizontal,
    RowGuardApply,
    RowGuardApplyCalibrated,
    DirectionalBandingSmooth,
    DirectionalBandingDeltas,
    DirectionalBandingFit,
    DirectionalBandingApply,
    PurpleFringe,
    Fppd,
    ExpandDefects,
    BluePattern,
    PhaseExtraction,
    PhaseGain,
    BlueRefresh,
    SensorWiden,
    HlpCalibration,
    UvConvert,
    UvClassify,
    PoolSignal,
    PoolMask,
    PyramidResample,
    RgbPrefilterGain,
    RgbPrefilterBlend,
    RgbPrefilterRange,
    SparseRepair,
    NoiseEdgeGuide,
    NoiseRecursiveMean,
    NoiseResidualBlend,
    NoiseProtectionMap,
    NoiseProtectionBlend,
    ChromaSingle,
    ChromaGeneral,
    OrderedBlueRepair,
    RawColorNeutralize,
    RawColorResponse,
    RawColorChroma,
    BlueDespeckle,
    RgbDespeckle,
    ChromaClusters,
    LumaCluster,
    HighlightEvidence,
    HighlightEvidenceRows,
    HighlightEvidenceColumns,
    DynamicRangePrepare,
    DynamicRangeCells,
    DynamicRangeFit,
    DynamicRangeApply,
    HighlightPrepare,
    HighlightClassify,
    HighlightInterpolate,
    HighlightFinish,
    BlueMismatch,
    SectorColor,
    CodeResponse,
    HistogramBilateral,
    ScalarBilateral,
    BlueGuideVertical,
    BlueGuideHorizontal,
    BlueOutliers,
    BlueGuidedRestore,
    ReducedBlue,
    ReducedRestore,
    PackedLab,
    ResidualSharp,
    ResidualFinish,
    ResidualFinishInPlace,
    ColorSharpen,
    ProportionalSharpen,
    SpatialColorGain,
    DwtExtract,
    DwtForward,
    DwtGain,
    DwtInverse,
    DwtCopyback,
    MaskImage,
    CellGain,
    CodeCrop,
    Histogram,
    BlackMean,
    Calibration,
    Color,
    Tone,
    PhotographicTone,
    PhotographicBrightness,
    UniversalSharpExtract,
    UniversalSharpBlur,
    UniversalSharpen,
    LocalContrastExtract,
    LocalContrastBlur,
    LocalContrastApply,
    ToneMaskReduce,
    ToneMaskHorizontal,
    ToneMaskStatistics,
    ToneMaskCoefficients,
    ToneMaskVertical,
    ToneMaskUpdate,
    ToneMaskFinish,
    ToneMaskExpand,
    ToneEqualizerGain,
    ToneEqualizerApply,
    Encode,
    #[cfg(test)]
    Repair,
    Sharpen,
    ColorDq,
    View,
    ViewHalf,
    Scopes,
    NoiseTile,
    NoiseBlock,
    NoiseRadius,
    NoiseBilateral,
    NoiseEdge,
    NoiseMean,
    NoiseMeanTranspose,
    NoiseMeanRestore,
    NoiseLuminance,
    NoiseDiffuse,
    NoiseOsf,
    NoiseRatio,
    TextureExtract,
    TextureBlur,
    TextureMix,
    TextureInspect,
    NoiseStitch,
    SpeckleDetect,
    SpeckleCompact,
    ShadowNeutralAnalyze,
    ShadowNeutralFilter,
    ShadowNeutralApply,
    SpecklePrefix,
    SpeckleScatter,
    SpeckleClassifyReady,
    SpeckleRepairReady,
    SpeckleRemaining,
    SpeckleRepair,
    CameraRepair,
    ClusterRepair,
    HighlightFlags,
    HighlightMap,
    HighlightDensity,
    HighlightDonors,
    HighlightPrefix,
    HighlightScatter,
    HighlightTable,
    HighlightApply,
    BandingFit,
    BandingResidual,
    BandingQuality,
    BandingMeans,
    BandingReduce,
    BandingApply,
    ColumnHorizontal,
    ColumnDeltas,
    ColumnApply,
    PatternMask,
    PatternCounts,
    PatternPrefix,
    PatternHorizontal,
    PatternVertical,
    PatternBlend,
    PatternMaskImage,
    SharpSignal,
    Resample,
    NoiseGlobalTile,
    NoisePatternSeed,
    NoiseGlobalScalarTile,
    HighlightInterpolation,
    HighlightBinHistogram,
    HighlightBinPrefix,
    HighlightBinScatter,
    CameraDetect,
    CameraPrefix,
    CameraScatter,
    NoiseMedian,
    CameraDetected,
    CameraBlocks,
    DngConvert,
    DngQuantize,
    MonoMix,
    MonoDirectional,
    MonoColumn,
    MonoHistogram,
    MonoDespeckle,
    MonoSignal,
    MonoExpand,
    MonoSharpen,
    OutputResize,
    FixedPointScale,
    FixedPointStatistics,
    FixedPointSegments,
    FixedPointCorrection,
    FixedPointColor,
    RangePack,
    RangeReduce,
    RangeBlack,
    RangeBilateral,
    RangeGuide,
    RangeNeutral,
    RangeMeanHorizontal,
    RangeMeanVertical,
    RangeExpand,
    RangeLuminance,
    RangeDiffuseNoise,
    RangeDiffuseConstant,
    RangeExtrema,
    RangeFinish,

    ChromaHorizontal,
    ChromaApply,
    ChromaRecursiveInit,
    ChromaRecursiveHorizontal,
    ChromaRecursiveApply,
    SignedPhotographic,
    ReferenceSaturation,
    CodeRoot,
    CodeDetailVertical,
    CodeDetailHorizontal,
    SignedRepair,
    SignedDespeckle,
    RedDetailHorizontal,
    RedDetailApply,
    CodeGain,
    HighlightStream,
    LogPrepare,
    LogGradient,
    LogStats,
    LogReduce,
    LogGuide,
    LogForward,
    LogBackward,
    LogCombine,
    LogFinalize,
    WbBlack,
    WbReduce,
    WbSample,
    WbAutoHistogram,
    WbTone,
    WbScores,
    WbSelect,
    WbHistogram,
    WbAccumulate,
    WbMean,
    AdaptiveToneHistogram,
    AdaptiveToneGlobalFit,
    AdaptiveToneSelect,
    AdaptiveToneGain,
    AdaptiveToneGainSameGrid,
    AdaptiveToneSampleRegions,
    AdaptiveToneRegionSummary,
    AdaptiveToneRegionFit,
    AdaptiveToneRefine,
    FieldPrepare,
    FieldRepairs,
    FieldNative,
    FieldTone,
    FieldGrid,
    FieldConnect,
    FieldUnion,
    FieldPeaks,
    FieldPeakIndices,
    FieldCondition,
    FieldDistance,
    FieldColor,
    FieldCommit,
    FieldApply,
    FieldRank,
    FieldPrefix,
    FieldScatter,
    FieldSolveInit,
    FieldSolveState,
    FieldSolveMap,
    FieldSolveAlpha,
    FieldSolveStep,
    FieldSolveBeta,
    FieldSolveDirection,
    FieldRelaxForward,
    FieldRelaxBackward,
}

impl Kernel {
    pub fn label(self) -> &'static str {
        match self {
            Self::TransferLinearGain => "transfer linear brightness gain",
            Self::LinearBasis => "map linear RGB basis",
            Self::ColorEditorMap => "map Color Editor",
            Self::ColorEditorFilter => "stabilize Color Editor",
            Self::ColorEditorApply => "apply Color Editor",
            Self::WhiteBalancePick => "pick White Balance",
            Self::ColorEditorPick => "pick Color Range",
            Self::PerceptualGrade => "perceptual grading",
            Self::AdvancedColor => "Advanced Color Range",
            Self::DehazePrepare => "prepare haze analysis",
            Self::DehazeBrightnessHistogram => "count Dehaze brightness levels",
            Self::DehazeBrightnessEstimate => "estimate Dehaze brightness",
            Self::DehazeHorizontal => "horizontal haze minimum",
            Self::DehazeVertical => "vertical haze minimum",
            Self::DehazeMinimumPrepare => "prepare square haze minimum",
            Self::DehazeMinimumExpand => "expand square haze minimum",
            #[cfg(test)]
            Self::DehazeEstimate => "estimate haze color",
            Self::DehazePartition => "partition haze candidates",
            Self::DehazeMerge => "merge haze candidates",
            Self::DehazeTailPartition => "partition haze score bins",
            Self::DehazeTailMerge => "average haze score tail",
            Self::DehazeApply => "apply Dehaze",
            Self::MonoTextureExtract => "extract monochrome texture",
            Self::MonoTextureBlur => "filter monochrome texture",
            Self::MonoTextureApply => "apply monochrome texture",
            Self::CodeChannelMap => "map integral color channels",
            Self::ExtractBlue => "extract a noise guide channel",
            Self::ChannelNoiseReplace => "replace and clamp corrected channels",
            Self::NeighborhoodNoiseStats => "measure neighborhood noise",
            Self::NeighborhoodDecorrelate => "decorrelate neighborhood noise",
            Self::ChromaticRatio => "suppress chromatic ratio noise",
            Self::BoxContrastHorizontal => "average horizontal luma",
            Self::BoxContrastApply => "apply averaged local contrast",
            Self::ColumnGain => "correct packed sensor columns",
            Self::CapAccumulate => "accumulate cap moments",
            Self::CapProfiles => "measure active cap profiles",
            Self::CapDefects => "identify persistent cap defects",
            Self::CalibratedDefectRepair => "repair serial-matched sensor defects",
            Self::MultiscalePrepareCalibrated => "prepare resized calibrated layer filtering",
            Self::MultiscalePrepare => "prepare native layer color filtering",
            Self::MultiscaleDownsample => "average sensor layers for color filtering",
            Self::MultiscaleMoments => "measure sensor layer horizontal moments",
            Self::MultiscaleCoefficients => "fit joint sensor layer guidance",
            Self::MultiscaleAverage => "average sensor layer guidance horizontally",
            Self::MultiscaleApply => "apply sum-preserving sensor color correction",
            Self::MultiscaleFinishCalibrated => "apply resized calibrated layer correction",
            Self::MultiscaleFinish => "restore original native layer geometry",
            Self::ShieldHistogram => "count original shield samples",
            Self::ShieldGuard => "measure shield medians and robust guards",
            Self::ShieldProfile => "measure guarded native shield profiles",
            Self::ShieldCenter => "remove shield profile spatial means",
            Self::ShieldPredict => "predict native color bands from shields",
            Self::ShieldReduce => "remove predicted color spatial means",
            Self::ShieldApply => "correct shield-predicted native color errors",
            Self::RowGuardEvidenceReduced => "measure resized row evidence",
            Self::RowGuardEvidence => "measure native row pixel evidence",
            Self::RowGuardProfiles => "measure independent native row spans",
            Self::RowGuardRobust => "combine robust native row evidence",
            Self::RowGuardReliability => "estimate native row reliability",
            Self::RowGuardHighpass => "filter native row reliability field",
            Self::RowGuardMean => "center native row correction fields",
            Self::RowGuardConfidence => "bound native row correction confidence",
            Self::RowGuardHorizontal => "prepare native row signal guide",
            Self::RowGuardApplyCalibrated => "apply resized row correction in calibrated layers",
            Self::RowGuardApply => "apply guarded fine native row correction",
            Self::DirectionalBandingSmooth => "measure native directional neighborhoods",
            Self::DirectionalBandingDeltas => "estimate native directional band offsets",
            Self::DirectionalBandingFit => "fit axis-coherent Coarse offsets",
            Self::DirectionalBandingApply => "apply weighted native directional bands",
            Self::PurpleFringe => "correct spatial purple fringes",
            Self::Fppd => "correct sparse phase gains",
            Self::ExpandDefects => "expand defect sets into packed maps",
            Self::BluePattern => "correct directional blue patterns",
            Self::PhaseExtraction => "extract sensor phases",
            Self::PhaseGain => "apply phase gain maps",
            Self::BlueRefresh => "refresh RGB blue from spatial phases",
            Self::SensorWiden => "widen sensor codes",
            Self::HlpCalibration => "calibrate sparse highlight pixels",
            Self::UvConvert => "convert camera components",
            Self::UvClassify => "classify chroma neighborhoods",
            Self::PoolSignal => "pool working signal blocks",
            Self::PoolMask => "pool working byte masks",
            Self::PyramidResample => "resample RGB pyramid",
            Self::RgbPrefilterGain => "scale RGB prefilter components",
            Self::RgbPrefilterBlend => "blend repaired RGB components",
            Self::RgbPrefilterRange => "filter RGB range neighborhoods",
            Self::SparseRepair => "repair sparse highlight samples",
            Self::NoiseEdgeGuide => "measure RGB edge guidance",
            Self::NoiseRecursiveMean => "filter guided recursive means",
            Self::NoiseResidualBlend => "blend guided residual noise",
            Self::NoiseProtectionMap => "measure RGB filter protection",
            Self::NoiseProtectionBlend => "blend RGB filter scales",
            Self::ChromaSingle => "repair directional RGB defects",
            Self::ChromaGeneral => "repair masked RGB defects",
            Self::OrderedBlueRepair => "repair ordered blue defects",
            Self::RawColorNeutralize => "neutralize camera-code highlights",
            Self::RawColorResponse => "apply adaptive camera color response",
            Self::RawColorChroma => "limit chroma and convert to camera RGB",
            Self::BlueDespeckle => "filter blue speckles",
            Self::RgbDespeckle => "filter camera RGB speckles",
            Self::ChromaClusters => "repair ordered RGB defect clusters",
            Self::LumaCluster => "repair ordered mono defect clusters",
            Self::HighlightEvidence => "pool original highlight recovery controls",
            Self::HighlightEvidenceRows => "pool original highlight recovery rows",
            Self::HighlightEvidenceColumns => "combine original highlight recovery rows",
            Self::DynamicRangePrepare => "prepare channel highlight limits",
            Self::DynamicRangeCells => "measure highlight color cells",
            Self::DynamicRangeFit => "fit and propagate highlight colors",
            Self::DynamicRangeApply => "reconstruct highlight channel colors",
            Self::HighlightPrepare => "highlight prepare",
            Self::HighlightClassify => "highlight classify",
            Self::HighlightInterpolate => "highlight directional interpolation",
            Self::HighlightFinish => "highlight finish",

            Self::WbBlack => "weighted white balance black",
            Self::WbReduce => "weighted white balance reduce",
            Self::WbSample => "weighted white balance sample",
            Self::WbAutoHistogram => "weighted white balance autohistogram",
            Self::WbTone => "weighted white balance tone",
            Self::WbScores => "weighted white balance scores",
            Self::WbSelect => "weighted white balance select",
            Self::WbHistogram => "weighted white balance histogram",
            Self::WbMean => "camera-layer row means",
            Self::WbAccumulate => "weighted white balance accumulate",
            Self::BlueMismatch => "correct spatial blue highlight mismatch",
            Self::SectorColor => "apply chroma sector matrices",
            Self::CodeResponse => "apply unsigned code response",
            Self::HistogramBilateral => "filter and blend quantized scalar noise",
            Self::ScalarBilateral => "filter and blend continuous scalar noise",
            Self::BlueGuideVertical => "resize signed guide vertically",
            Self::BlueGuideHorizontal => "resize signed guide horizontally",
            Self::BlueOutliers => "repair isolated blue extrema",
            Self::BlueGuidedRestore => "reconstruct color from blue guidance",
            Self::ReducedBlue => "average calibrated blue to RGB cells",
            Self::ReducedRestore => "pack same-resolution RGB and residual",
            Self::PackedLab => "convert packed RGB and Lab codes",
            Self::ResidualSharp => "derive signed luma detail",
            Self::ResidualFinish => "apply reconstruction residual",
            Self::ResidualFinishInPlace => "apply reconstruction residual in place",
            Self::ColorSharpen => "sharpen individual RGB channels",
            Self::ProportionalSharpen => "sharpen RGB with proportional luma detail",
            Self::SpatialColorGain => "apply spatial red and blue color gains",
            Self::DwtExtract => "extract padded contrast lightness",
            Self::DwtForward => "decompose contrast wavelets",
            Self::DwtGain => "adjust contrast wavelet bands",
            Self::DwtInverse => "reconstruct contrast wavelets",
            Self::DwtCopyback => "restore bounded contrast lightness",
            Self::MaskImage => "display byte mask",
            Self::CellGain => "apply per-cell spatial gain",
            Self::CodeCrop => "crop and resample unsigned RGB codes",
            Self::Histogram => "black histogram",
            Self::BlackMean => "black mean",
            Self::Calibration => "calibration",
            Self::Color => "color matrix",
            Self::ReferenceSaturation => "protected reference saturation",
            Self::Tone => "tone",
            Self::PhotographicTone => "photographic tone",
            Self::PhotographicBrightness => "photographic brightness",
            Self::UniversalSharpExtract => "sharp extract",
            Self::UniversalSharpBlur => "sharp blur",
            Self::UniversalSharpen => "universal sharpen",
            Self::LocalContrastExtract => "local extract",
            Self::LocalContrastBlur => "local blur",
            Self::LocalContrastApply => "local apply",

            Self::ToneMaskReduce => "reduced tonal guide",
            Self::ToneMaskHorizontal => "tonal guide horizontal mean",
            Self::ToneMaskStatistics => "HDR local moments and residual",
            Self::ToneMaskCoefficients => "tonal guided coefficients",
            Self::ToneMaskVertical => "tonal coefficient vertical mean",
            Self::ToneMaskUpdate => "HDR multiscale base update",
            Self::ToneMaskFinish => "compact tonal brightness guide",
            Self::ToneMaskExpand => "expand tonal guide for inspection",
            Self::ToneEqualizerGain => "HDR coordinated gains",
            Self::ToneEqualizerApply => "apply tonal range exposure",
            Self::Encode => "encode",
            #[cfg(test)]
            Self::Repair => "repair",
            Self::Sharpen => "sharpen",
            Self::ColorDq => "ColorDQ",
            Self::View => "view texture",
            Self::ViewHalf => "half-float view texture",
            Self::Scopes => "current buffer scopes",
            Self::NoiseTile => "noise tile context",
            Self::NoiseBlock => "noise block means",
            Self::NoiseRadius => "adaptive noise radius",
            Self::NoiseBilateral => "noise bilateral base",
            Self::NoiseEdge => "noise edge weights",
            Self::NoiseMean => "directional local mean",
            Self::NoiseMeanTranspose => "transpose recursive filter input",
            Self::NoiseMeanRestore => "restore recursive filter layout",
            Self::NoiseLuminance => "reconstruction luminance",
            Self::NoiseDiffuse => "luminance diffusion",
            Self::NoiseOsf => "luminance extrema conditioning",
            Self::NoiseRatio => "detail ratio",
            Self::TextureExtract => "texture luminance cleanup",
            Self::TextureBlur => "texture spatial scale",
            Self::TextureMix => "texture restoration",
            Self::TextureInspect => "texture band inspection",
            Self::NoiseStitch => "processing tile projection",
            Self::SpeckleDetect => "speckle detection",
            Self::SpeckleCompact => "compact bright speckle correction",
            Self::ShadowNeutralAnalyze => "measure shadow color",
            Self::ShadowNeutralFilter => "measure regional shadow color",
            Self::ShadowNeutralApply => "neutralize shadow color",
            Self::SpecklePrefix => "speckle bank prefixes",
            Self::SpeckleScatter => "speckle record compaction",
            Self::SpeckleClassifyReady => "classify independent speckle repairs",
            Self::SpeckleRepairReady => "parallel speckle correction",
            Self::SpeckleRemaining => "remaining speckle ranks",
            Self::SpeckleRepair => "ordered speckle correction",
            Self::CameraRepair => "complete camera record repair",
            Self::ClusterRepair => "masked camera cluster matching",
            Self::HighlightFlags => "connected original saturation flags",
            Self::HighlightMap => "clipped highlight neighborhood map",
            Self::HighlightDensity => "highlight neighborhood density",
            Self::HighlightDonors => "highlight donor selection",
            Self::HighlightPrefix => "highlight donor prefixes",
            Self::HighlightScatter => "ordered highlight donor compaction",
            Self::HighlightTable => "highlight blue correction table",
            Self::HighlightApply => "highlight restoration",
            Self::BandingFit => "row smooth-surface fits",
            Self::BandingResidual => "row patch residuals",
            Self::BandingQuality => "row patch correlation rejection",
            Self::BandingMeans => "row patch mean contributions",
            Self::BandingReduce => "ordered row bias reduction",
            Self::BandingApply => "row bias correction",
            Self::ColumnHorizontal => "column horizontal bilateral",
            Self::ColumnDeltas => "column block means",
            Self::ColumnApply => "column conditioning",
            Self::PatternMask => "pattern minmax mask",
            Self::PatternCounts => "pattern line counts",
            Self::PatternPrefix => "ordered pattern prefixes",
            Self::PatternHorizontal => "pattern horizontal swaps",
            Self::PatternVertical => "pattern vertical swaps",
            Self::PatternBlend => "pattern ratio blend",
            Self::PatternMaskImage => "pattern mask image",
            Self::SharpSignal => "native mono high-pass",
            Self::Resample => "native polyphase resampling",
            Self::NoiseGlobalTile => "global reduced tile context",
            Self::NoisePatternSeed => "native transposed pattern seed",
            Self::NoiseGlobalScalarTile => "global reduced edge context",
            Self::HighlightInterpolation => "highlight table interpolation",
            Self::HighlightBinHistogram => "highlight donor bin counts",
            Self::HighlightBinPrefix => "highlight donor bin offsets",
            Self::HighlightBinScatter => "stable highlight donor bin grouping",
            Self::CameraDetect => "parallel original-signal bad-red detection",
            Self::CameraPrefix => "stable capped bad-red prefixes",
            Self::CameraScatter => "ordered bad-red records and mask overrides",
            Self::NoiseMedian => "reusable noise cross medians",
            Self::CameraDetected => "ordered detected camera corrections",
            Self::CameraBlocks => "stable capped bad-red block prefixes",
            Self::DngConvert => "DNG camera basis and range",
            Self::DngQuantize => "DNG linear uint16 encoding",
            Self::MonoMix => "monochrome layer mixing",
            Self::MonoDirectional => "monochrome directional filtering",
            Self::MonoColumn => "monochrome column correction",
            Self::MonoHistogram => "monochrome histogram filtering",
            Self::MonoDespeckle => "monochrome speckle correction",
            Self::MonoSignal => "monochrome signed detail",
            Self::MonoExpand => "monochrome gain replication",
            Self::MonoSharpen => "monochrome final sharpening",
            Self::OutputResize => "photographic output resize",
            Self::FixedPointScale => "signed layer scaling",
            Self::FixedPointStatistics => "signed layer flare statistics",
            Self::FixedPointSegments => "fixed-point gain segments",
            Self::FixedPointCorrection => "fixed-point layer correction",
            Self::FixedPointColor => "fixed-point nonlinear color",
            Self::RangePack => "floating RGB packing",
            Self::RangeReduce => "range reconstruction reduction",
            Self::RangeBlack => "range reconstruction black estimate",
            Self::RangeBilateral => "RGB range filtering",
            Self::RangeGuide => "range reconstruction edge guide",
            Self::RangeNeutral => "range reconstruction dark neutralization",
            Self::RangeMeanHorizontal => "guided horizontal means",
            Self::RangeMeanVertical => "guided vertical means",
            Self::RangeExpand => "range reconstruction expansion",
            Self::RangeLuminance => "range reconstruction luminance",
            Self::RangeDiffuseNoise => "signal-dependent residual diffusion",
            Self::RangeDiffuseConstant => "constant-scale residual diffusion",
            Self::RangeExtrema => "residual high-extremum cap",
            Self::RangeFinish => "floating color and residual recovery",

            Self::ChromaHorizontal => "signed chroma horizontal",
            Self::ChromaApply => "signed chroma correction",
            Self::ChromaRecursiveInit => "recursive chroma coarse initialization",
            Self::ChromaRecursiveHorizontal => "recursive chroma horizontal",
            Self::ChromaRecursiveApply => "recursive chroma vertical correction",
            Self::SignedPhotographic => "signed photographic response",
            Self::CodeRoot => "signed root-space RGB",
            Self::CodeDetailVertical => "signed detail vertical",
            Self::CodeDetailHorizontal => "signed detail horizontal",
            Self::SignedRepair => "ordered signed pixel repair",
            Self::SignedDespeckle => "ordered signed despeckle",
            Self::RedDetailHorizontal => "red-layer horizontal detail",
            Self::RedDetailApply => "red-layer detail",
            Self::CodeGain => "signed code gain",
            Self::HighlightStream => "streaming signed highlight neutralization",
            Self::LogPrepare => "log reconstruction prepare",
            Self::LogGradient => "log reconstruction gradient",
            Self::LogStats => "log reconstruction row statistics",
            Self::LogReduce => "log reconstruction reduce statistics",
            Self::LogGuide => "log reconstruction edge guide",
            Self::LogForward => "log reconstruction forward",
            Self::LogBackward => "log reconstruction backward",
            Self::LogCombine => "log reconstruction combine",
            Self::LogFinalize => "log reconstruction finalize",
            Self::AdaptiveToneHistogram => "adaptive tone joint histogram",
            Self::AdaptiveToneGlobalFit => "adaptive tone candidate fit",
            Self::AdaptiveToneSelect => "adaptive tone response selection",
            Self::AdaptiveToneGain => "adaptive tone adaptive gains",
            Self::AdaptiveToneGainSameGrid => "adaptive tone same-grid gains",
            Self::AdaptiveToneSampleRegions => "adaptive tone regional samples",
            Self::AdaptiveToneRegionSummary => "adaptive tone regional summaries",
            Self::AdaptiveToneRegionFit => "adaptive tone regional candidate fit",
            Self::AdaptiveToneRefine => "adaptive tone refinement",
            Self::FieldPrepare => "color-field original reliability and anchors",
            Self::FieldRepairs => "color-field repaired donor exclusion",
            Self::FieldNative => "color-field native gradient equations",
            Self::FieldTone => "color-field gradient application",
            Self::FieldGrid => "color-field coarse evidence",
            Self::FieldConnect => "color-field local graph",
            Self::FieldUnion => "color-field region connectivity",
            Self::FieldPeaks => "color-field region peaks",
            Self::FieldPeakIndices => "color-field peak identities",
            Self::FieldCondition => "color-field boundary conditioning",
            Self::FieldDistance => "color-field donor distance",
            Self::FieldColor => "color-field color equations",
            Self::FieldCommit => "color-field color storage",
            Self::FieldApply => "color-field native color application",
            Self::FieldRank => "color-field stable row ranks",
            Self::FieldPrefix => "color-field stable row prefixes",
            Self::FieldScatter => "color-field stable row scatter",
            Self::FieldSolveInit => "color-field true residual check",
            Self::FieldSolveState => "color-field initial reduction",
            Self::FieldSolveMap => "color-field solver matrix product",
            Self::FieldSolveAlpha => "color-field solver alpha reduction",
            Self::FieldSolveStep => "color-field solver update",
            Self::FieldSolveBeta => "color-field solver beta reduction",
            Self::FieldSolveDirection => "color-field solver direction",
            Self::FieldRelaxForward => "local gradient damped Jacobi forward",
            Self::FieldRelaxBackward => "local gradient damped Jacobi backward",
        }
    }
}

impl Gpu {
    /// Pipelines are built on first use. `from_device_progress` builds them all now.
    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue, adapter_name: String) -> Self {
        let sources = kernel_sources();
        #[cfg(test)]
        let shader_writes = sources
            .iter()
            .enumerate()
            .map(|(index, source)| shader_writes(&kernel_code(index, &source.module), source.entry))
            .collect();
        let gate = std::sync::Arc::new(crate::priority::Gate::default());
        let ledger = std::sync::Arc::new(super::ledger::Ledger::new(
            device.clone(),
            queue.clone(),
            gate.clone(),
        ));
        let attribution = std::sync::Arc::new(super::attribution::Attribution::new(
            ledger.clone(),
            device.clone(),
        ));
        let pool = super::device_memory::pool(&device);
        Self {
            recycler: std::sync::Arc::new(super::storage::Recycler::new(pool)),
            pool,
            device,
            queue,
            pipelines: (0..sources.len()).map(|_| Default::default()).collect(),
            sources: sources.into(),
            field: Default::default(),
            #[cfg(test)]
            shader_writes,
            adapter_name,
            activity: Default::default(),
            ledger,
            last: Default::default(),
            tier: std::sync::Arc::new(crate::platform::sync::Mutex::new(
                crate::priority::Priority::Viewport,
            )),
            diagnostics: Default::default(),
            uploads: Default::default(),
            attribution,
            gate,
            #[cfg(test)]
            observed: Default::default(),
            #[cfg(test)]
            failing_allocations: Default::default(),
            #[cfg(test)]
            reported_memory: Default::default(),
            #[cfg(test)]
            capacity: Default::default(),
            #[cfg(test)]
            stalling_submission: Default::default(),
        }
    }

    /// Build every pipeline now, as the app does behind its startup screen,
    /// so no later render waits for one.
    pub(crate) fn from_device_progress(
        device: wgpu::Device,
        queue: wgpu::Queue,
        adapter_name: String,
        profile: &mut crate::profile::Profile,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Self> {
        let gpu = Self::from_device(device, queue, adapter_name);
        let began = profile.mode.enabled().then(web_time::Instant::now);
        let _scope =
            crate::diagnostics::scope(crate::diagnostics::Category::Gpu, "gpu.pipelines.create");
        let count = gpu.pipelines.len();
        progress(0, count);
        gpu.build_all_kernels(&mut |built| progress(built, count))?;
        if let Some(began) = began {
            profile.record("gpu pipelines and validation", began);
        }
        Ok(gpu)
    }

    pub(super) fn kernel_pipeline(&self, index: usize) -> &wgpu::ComputePipeline {
        self.pipelines[index].get_or_init(|| {
            self.build_kernel(index).unwrap_or_else(|error| {
                panic!(
                    "kernel {} failed to build: {error}",
                    self.sources[index].entry
                )
            })
        })
    }

    /// Builds every pipeline across the CPU's threads, reporting each one built.
    /// The caller builds too and reports between its own builds, so progress
    /// advances where spawned work runs inline, as in a browser.
    fn build_all_kernels(&self, progress: &mut dyn FnMut(usize)) -> Result<()> {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let build_next = || {
            let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let pipeline = self.pipelines.get(index)?;
            Some(self.build_kernel(index).map(|built| {
                let _ = pipeline.set(built);
            }))
        };
        let helpers = crate::platform::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(self.pipelines.len())
            .saturating_sub(1);
        let (built, finished) = crate::platform::sync::mpsc::channel();
        crate::platform::thread::scope(|scope| {
            for _ in 0..helpers {
                let built = built.clone();
                let build_next = &build_next;
                scope.spawn(move || {
                    while let Some(result) = build_next() {
                        let _ = built.send(result);
                    }
                });
            }
            let mut count = 0;
            let mut report = |result: Result<()>| -> Result<()> {
                result?;
                count += 1;
                progress(count);
                Ok(())
            };
            while let Some(result) = build_next() {
                let _ = built.send(result);
                finished.try_iter().try_for_each(&mut report)?;
            }
            drop(built);
            finished.iter().try_for_each(report)
        })
    }

    fn build_kernel(&self, index: usize) -> Result<wgpu::ComputePipeline> {
        let errors = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let KernelSource { module, entry } = &self.sources[index];
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Gpu,
            "gpu.shader.compile",
            |fields| {
                fields.str("entry", entry).u64("kernel", index as u64);
            },
        );
        let shader = shader_module(&self.device, entry, &kernel_code(index, module));
        let same_grid_constants = [("SAME_GRID_APPLICATION", 1.)];
        let compilation_options = if index == Kernel::AdaptiveToneGainSameGrid as usize {
            wgpu::PipelineCompilationOptions {
                constants: &same_grid_constants,
                ..Default::default()
            }
        } else {
            Default::default()
        };
        let pipeline = self
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &shader,
                entry_point: Some(entry),
                compilation_options,
                cache: None,
            });
        match crate::platform::block_on(errors.pop()) {
            None => Ok(pipeline),
            Some(error) => Err(super::failure(
                "compile-pipelines",
                error.into(),
                serde_json::json!({"adapter":self.adapter_name,"kernel":index,"entry":entry}),
            )),
        }
    }
}

/// Compiles WGSL without the countdown wgpu adds to every loop so that none can
/// run forever. The countdown cost 2–13% of render time. Bounds checks stay on.
pub(super) fn shader_module(device: &wgpu::Device, label: &str, code: &str) -> wgpu::ShaderModule {
    let checks = wgpu::ShaderRuntimeChecks {
        bounds_checks: true,
        force_loop_bounding: false,
        ..wgpu::ShaderRuntimeChecks::checked()
    };
    // SAFETY: wgpu requires that no loop in the module can run forever. Every
    // `loop` and `while` moves a counter toward a fixed limit or follows a chain
    // the shader keeps decreasing, and every `for` bound is a constant, a clamped
    // setting or an image dimension the decoder limits. New shader loops must
    // keep that property for any buffer contents.
    unsafe {
        device.create_shader_module_trusted(
            wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(code.into()),
            },
            checks,
        )
    }
}

/// A kernel's shader module and entry point. Kernels share modules.
pub(super) struct KernelSource {
    module: std::sync::Arc<str>,
    entry: &'static str,
}

fn kernel_sources() -> Vec<KernelSource> {
    let black = include_str!("../nodes/sensor/black.wgsl");
    let noise = include_str!("../nodes/color/noise_base.wgsl");
    let luminance = include_str!("../nodes/color/noise_luminance.wgsl");
    let despeckle = include_str!("../nodes/sensor/despeckle.wgsl");
    let camera = include_str!("../nodes/sensor/camera_repair.wgsl");
    let highlight = include_str!("../nodes/sensor/highlight.wgsl");
    let banding = include_str!("../nodes/sensor/banding.wgsl");
    let column = include_str!("../nodes/color/noise_column.wgsl");
    let pattern = include_str!("../nodes/color/pattern.wgsl");
    let sharpen = include_str!("../nodes/finish/sharpen.wgsl");
    let dng = include_str!("../dng/dng.wgsl");
    let mono = include_str!("../nodes/monochrome/mono.wgsl");
    // WGSL cannot choose a storage format with an override, so the half-float
    // view (see `Engine::display_texture`) substitutes it in the same shader.
    let view_half = include_str!("shaders/view.wgsl").replace(
        "texture_storage_2d<rgba32float",
        "texture_storage_2d<rgba16float",
    );
    assert_ne!(
        view_half,
        include_str!("shaders/view.wgsl"),
        "view shader declares its storage format"
    );
    let chroma_repair = include_str!("../nodes/sensor/chroma_repair.wgsl");
    let byte_mask = include_str!("../nodes/sensor/byte_mask.wgsl");
    let pool_cell = include_str!("../nodes/sensor/pool_cell.wgsl");
    let pool = format!("{pool_cell}\n{}", include_str!("../nodes/sensor/pool.wgsl"));
    let pool_mask = format!(
        "{byte_mask}\n{pool_cell}\n{}",
        include_str!("../nodes/sensor/pool_mask.wgsl")
    );
    let raw_color_neutralize = format!(
        "{byte_mask}\n{}",
        include_str!("../nodes/color/raw_color_blend_neutralize.wgsl")
    );
    let residual_finish = format!(
        "{byte_mask}\n{}",
        include_str!("../nodes/color/residual_finish.wgsl")
    );
    let mask_image = format!(
        "{byte_mask}\n{}",
        include_str!("../nodes/finish/mask_image.wgsl")
    );
    let defect_map = include_str!("../nodes/sensor/defect_map.wgsl");
    let fppd = format!(
        "{defect_map}\n{}",
        include_str!("../nodes/sensor/fppd.wgsl")
    );
    let defect_set = format!(
        "{defect_map}\n{}",
        include_str!("../nodes/sensor/defect_set.wgsl")
    );
    let defect_search = include_str!("../nodes/sensor/defect_search.wgsl");
    let ordered_blue_repair = format!(
        "{defect_map}\n{defect_search}\n{}",
        include_str!("../nodes/sensor/ordered_blue_repair.wgsl")
    );
    let calibrated_defects = format!(
        "{defect_search}\n{}",
        include_str!("../nodes/sensor/calibrated_defects.wgsl")
    );
    let photographic_tone = format!(
        "{}\n{}",
        include_str!("../nodes/finish/photographic/common.wgsl"),
        include_str!("../nodes/finish/photographic/tone.wgsl")
    );
    let boundary = include_str!("../nodes/boundary.wgsl");
    let photographic_sharpen = format!(
        "{boundary}\n{}\n{}",
        include_str!("../nodes/finish/photographic/common.wgsl"),
        include_str!("../nodes/finish/photographic/sharpen.wgsl")
    );
    let photographic_local_contrast = format!(
        "{boundary}\n{}\n{}",
        include_str!("../nodes/finish/photographic/common.wgsl"),
        include_str!("../nodes/finish/photographic/local_contrast.wgsl")
    );
    let resize = format!(
        "{boundary}\n{}",
        include_str!("../nodes/finish/resize.wgsl")
    );
    let oklab = include_str!("../nodes/finish/oklab.wgsl");
    let shadow_neutralize = format!(
        "{boundary}\n{oklab}\n{}",
        include_str!("../nodes/finish/shadow_neutralize.wgsl")
    );
    let saturation_guard = include_str!("../nodes/finish/saturation_guard.wgsl");
    let reference_saturation = format!(
        "{saturation_guard}\n{}",
        include_str!("../nodes/finish/reference_saturation.wgsl")
    );
    let signed_photographic = format!(
        "{saturation_guard}\n{}",
        include_str!("../nodes/finish/signed_response.wgsl")
    );
    let color_selection = include_str!("../nodes/finish/color_editor_selection.wgsl");
    let saturation = include_str!("../nodes/finish/perceptual_saturation.wgsl");
    let color_editor = format!(
        "{boundary}\n{color_selection}\n{}\n{saturation}\n{}\n{}",
        include_str!("../nodes/finish/perceptual_color.wgsl"),
        include_str!("../nodes/finish/color_editor.wgsl"),
        include_str!("../nodes/finish/color_editor_response.wgsl")
    );
    let color_pick = format!(
        "{color_selection}\n{}",
        include_str!("../nodes/finish/color_editor_pick.wgsl")
    );
    let perceptual = format!(
        "{}\n{saturation}\n{}",
        include_str!("../nodes/finish/perceptual_color.wgsl"),
        include_str!("../nodes/finish/perceptual_grade.wgsl")
    );
    let texture = include_str!("../nodes/monochrome/texture.wgsl");
    let advanced = format!(
        "{color_selection}\n{}\n{saturation}\n{}",
        include_str!("../nodes/finish/perceptual_color.wgsl"),
        include_str!("../nodes/finish/advanced_color.wgsl")
    );
    let brightness_guide = include_str!("../nodes/finish/brightness_guide.wgsl");
    let tonal = format!(
        "{boundary}\n{brightness_guide}\n{}\n{}",
        include_str!("../nodes/finish/hdr_response.wgsl"),
        include_str!("../nodes/finish/tone_equalizer.wgsl")
    );
    let visibility = format!(
        "{brightness_guide}\n{}\n{}\n{}",
        include_str!("../nodes/finish/hdr_response.wgsl"),
        include_str!("../nodes/finish/adaptive_tone.wgsl"),
        include_str!("../nodes/finish/adaptive_tone_regions.wgsl")
    );
    let kernels: [(&str, &str); Kernel::FieldPrepare as usize] = [
        (
            include_str!("../nodes/finish/linear_basis.wgsl"),
            "linear_basis",
        ),
        (
            include_str!("../nodes/finish/linear_gain.wgsl"),
            "transfer_linear_gain",
        ),
        (color_editor.as_str(), "color_editor_map"),
        (color_editor.as_str(), "color_editor_filter"),
        (color_editor.as_str(), "color_editor_apply"),
        (color_pick.as_str(), "color_editor_pick"),
        (
            include_str!("../nodes/finish/white_balance_pick.wgsl"),
            "white_balance_pick",
        ),
        (perceptual.as_str(), "perceptual_grade"),
        (advanced.as_str(), "advanced_color"),
        (
            include_str!("../nodes/finish/dehaze_estimate.wgsl"),
            "dehaze_prepare",
        ),
        (
            include_str!("../nodes/finish/dehaze_estimate.wgsl"),
            "dehaze_brightness_histogram",
        ),
        (
            include_str!("../nodes/finish/dehaze_estimate.wgsl"),
            "dehaze_brightness_estimate",
        ),
        (
            include_str!("../nodes/finish/dehaze_estimate.wgsl"),
            "dehaze_horizontal",
        ),
        (
            include_str!("../nodes/finish/dehaze_estimate.wgsl"),
            "dehaze_vertical",
        ),
        (
            include_str!("../nodes/finish/dehaze_minimum.wgsl"),
            "dehaze_minimum_prepare",
        ),
        (
            include_str!("../nodes/finish/dehaze_minimum.wgsl"),
            "dehaze_minimum_expand",
        ),
        #[cfg(test)]
        (
            include_str!("../nodes/finish/dehaze_estimate.wgsl"),
            "dehaze_estimate",
        ),
        (
            include_str!("../nodes/finish/dehaze_estimate.wgsl"),
            "dehaze_partition",
        ),
        (
            include_str!("../nodes/finish/dehaze_estimate.wgsl"),
            "dehaze_merge",
        ),
        (
            include_str!("../nodes/finish/dehaze_estimate.wgsl"),
            "dehaze_tail_partition",
        ),
        (
            include_str!("../nodes/finish/dehaze_estimate.wgsl"),
            "dehaze_tail_merge",
        ),
        (include_str!("../nodes/finish/dehaze.wgsl"), "dehaze_apply"),
        (texture, "mono_texture_extract"),
        (texture, "mono_texture_blur"),
        (texture, "mono_texture_apply"),
        (
            include_str!("../nodes/finish/code_channel_map.wgsl"),
            "code_channel_map",
        ),
        (
            include_str!("../nodes/color/extract_blue.wgsl"),
            "extract_blue",
        ),
        (
            include_str!("../nodes/color/channel_noise_replace.wgsl"),
            "channel_noise_replace",
        ),
        (
            include_str!("../nodes/color/neighborhood_decorrelate_stats.wgsl"),
            "neighborhood_noise_stats",
        ),
        (
            include_str!("../nodes/color/neighborhood_decorrelate.wgsl"),
            "neighborhood_decorrelate",
        ),
        (
            include_str!("../nodes/color/chromatic_ratio.wgsl"),
            "chromatic_ratio",
        ),
        (
            include_str!("../nodes/finish/box_contrast_horizontal.wgsl"),
            "box_contrast_horizontal",
        ),
        (
            include_str!("../nodes/finish/box_contrast_apply.wgsl"),
            "box_contrast_apply",
        ),
        (
            include_str!("../nodes/sensor/column_gain.wgsl"),
            "column_gain",
        ),
        (
            include_str!("../noise_calibration/training.wgsl"),
            "cap_accumulate",
        ),
        (
            include_str!("../noise_calibration/training.wgsl"),
            "cap_profiles",
        ),
        (
            include_str!("../noise_calibration/training.wgsl"),
            "cap_defects",
        ),
        (calibrated_defects.as_str(), "calibrated_defect_repair"),
        (
            concat!(
                include_str!("../nodes/boundary.wgsl"),
                "\n",
                include_str!("../nodes/sensor/calibration_common.wgsl"),
                "\n",
                include_str!("../nodes/sensor/multiscale.wgsl")
            ),
            "multiscale_prepare",
        ),
        (
            concat!(
                include_str!("../nodes/boundary.wgsl"),
                "\n",
                include_str!("../nodes/sensor/calibration_common.wgsl"),
                "\n",
                include_str!("../nodes/sensor/multiscale.wgsl")
            ),
            "multiscale_prepare_calibrated",
        ),
        (
            concat!(
                include_str!("../nodes/boundary.wgsl"),
                "\n",
                include_str!("../nodes/sensor/calibration_common.wgsl"),
                "\n",
                include_str!("../nodes/sensor/multiscale.wgsl")
            ),
            "multiscale_downsample",
        ),
        (
            concat!(
                include_str!("../nodes/boundary.wgsl"),
                "\n",
                include_str!("../nodes/sensor/calibration_common.wgsl"),
                "\n",
                include_str!("../nodes/sensor/multiscale.wgsl")
            ),
            "multiscale_moments",
        ),
        (
            concat!(
                include_str!("../nodes/boundary.wgsl"),
                "\n",
                include_str!("../nodes/sensor/calibration_common.wgsl"),
                "\n",
                include_str!("../nodes/sensor/multiscale.wgsl")
            ),
            "multiscale_coefficients",
        ),
        (
            concat!(
                include_str!("../nodes/boundary.wgsl"),
                "\n",
                include_str!("../nodes/sensor/calibration_common.wgsl"),
                "\n",
                include_str!("../nodes/sensor/multiscale.wgsl")
            ),
            "multiscale_average",
        ),
        (
            concat!(
                include_str!("../nodes/boundary.wgsl"),
                "\n",
                include_str!("../nodes/sensor/calibration_common.wgsl"),
                "\n",
                include_str!("../nodes/sensor/multiscale.wgsl")
            ),
            "multiscale_apply",
        ),
        (
            concat!(
                include_str!("../nodes/boundary.wgsl"),
                "\n",
                include_str!("../nodes/sensor/calibration_common.wgsl"),
                "\n",
                include_str!("../nodes/sensor/multiscale.wgsl")
            ),
            "multiscale_finish",
        ),
        (
            concat!(
                include_str!("../nodes/boundary.wgsl"),
                "\n",
                include_str!("../nodes/sensor/calibration_common.wgsl"),
                "\n",
                include_str!("../nodes/sensor/multiscale.wgsl")
            ),
            "multiscale_finish_calibrated",
        ),
        (
            include_str!("../nodes/sensor/shield_noise.wgsl"),
            "shield_histogram",
        ),
        (
            include_str!("../nodes/sensor/shield_noise.wgsl"),
            "shield_guard",
        ),
        (
            include_str!("../nodes/sensor/shield_noise.wgsl"),
            "shield_profile",
        ),
        (
            include_str!("../nodes/sensor/shield_noise.wgsl"),
            "shield_center",
        ),
        (
            include_str!("../nodes/sensor/shield_noise.wgsl"),
            "shield_predict",
        ),
        (
            include_str!("../nodes/sensor/shield_noise.wgsl"),
            "shield_reduce",
        ),
        (
            include_str!("../nodes/sensor/shield_noise.wgsl"),
            "shield_apply",
        ),
        (ROW_GUARD_SHADER, "row_guard_evidence"),
        (ROW_GUARD_SHADER, "row_guard_evidence_reduced"),
        (ROW_GUARD_SHADER, "row_guard_profiles"),
        (ROW_GUARD_SHADER, "row_guard_robust"),
        (ROW_GUARD_SHADER, "row_guard_reliability"),
        (ROW_GUARD_SHADER, "row_guard_highpass"),
        (ROW_GUARD_SHADER, "row_guard_mean"),
        (ROW_GUARD_SHADER, "row_guard_confidence"),
        (ROW_GUARD_SHADER, "row_guard_horizontal"),
        (ROW_GUARD_SHADER, "row_guard_apply"),
        (ROW_GUARD_SHADER, "row_guard_apply_calibrated"),
        (
            include_str!("../nodes/color/directional_banding.wgsl"),
            "neighborhoods",
        ),
        (
            include_str!("../nodes/color/directional_banding.wgsl"),
            "block_deltas",
        ),
        (
            include_str!("../nodes/color/directional_banding.wgsl"),
            "fit_offsets",
        ),
        (
            include_str!("../nodes/color/directional_banding.wgsl"),
            "correct",
        ),
        (
            include_str!("../nodes/color/purple_fringe.wgsl"),
            "purple_fringe",
        ),
        (fppd.as_str(), "fppd"),
        (defect_set.as_str(), "expand_defects"),
        (
            include_str!("../nodes/sensor/blue_pattern.wgsl"),
            "blue_pattern",
        ),
        (
            include_str!("../nodes/sensor/phase_extraction.wgsl"),
            "phase_extraction",
        ),
        (
            include_str!("../nodes/sensor/phase_gain.wgsl"),
            "phase_gain",
        ),
        (
            include_str!("../nodes/sensor/blue_refresh.wgsl"),
            "blue_refresh",
        ),
        (
            include_str!("../nodes/sensor/sensor_widen.wgsl"),
            "sensor_widen",
        ),
        (
            include_str!("../nodes/sensor/hlp_calibration.wgsl"),
            "hlp_calibration",
        ),
        (
            include_str!("../nodes/color/uv_repair_convert.wgsl"),
            "uv_convert",
        ),
        (
            include_str!("../nodes/color/uv_repair_classify.wgsl"),
            "uv_classify",
        ),
        (pool.as_str(), "pool_signal"),
        (pool_mask.as_str(), "pool_mask"),
        (
            include_str!("../nodes/color/pyramid_resample.wgsl"),
            "pyramid_resample",
        ),
        (
            include_str!("../nodes/color/rgb_prefilter_gain.wgsl"),
            "rgb_prefilter_gain",
        ),
        (
            include_str!("../nodes/color/rgb_prefilter_blend.wgsl"),
            "rgb_prefilter_blend",
        ),
        (
            include_str!("../nodes/color/rgb_prefilter_range.wgsl"),
            "rgb_prefilter_range",
        ),
        (
            include_str!("../nodes/sensor/sparse_repair.wgsl"),
            "sparse_repair",
        ),
        (
            include_str!("../nodes/color/two_scale_noise_guide.wgsl"),
            "noise_edge_guide",
        ),
        (
            include_str!("../nodes/color/two_scale_noise_recursive.wgsl"),
            "noise_recursive_mean",
        ),
        (
            include_str!("../nodes/color/two_scale_noise_residual.wgsl"),
            "noise_residual_blend",
        ),
        (
            include_str!("../nodes/color/two_scale_noise_map.wgsl"),
            "noise_protection_map",
        ),
        (
            include_str!("../nodes/color/two_scale_noise_blend.wgsl"),
            "noise_protection_blend",
        ),
        (chroma_repair, "chroma_single"),
        (chroma_repair, "chroma_general"),
        (ordered_blue_repair.as_str(), "ordered_blue_repair"),
        (raw_color_neutralize.as_str(), "raw_color_neutralize"),
        (
            include_str!("../nodes/color/raw_color_blend_response.wgsl"),
            "raw_color_response",
        ),
        (
            concat!(
                include_str!("../nodes/color/uv_repair_convert.wgsl"),
                include_str!("../nodes/color/raw_color_blend_chroma.wgsl"),
            ),
            "raw_color_chroma",
        ),
        (
            include_str!("../nodes/sensor/blue_despeckle.wgsl"),
            "blue_despeckle",
        ),
        (
            include_str!("../nodes/sensor/rgb_despeckle.wgsl"),
            "rgb_despeckle",
        ),
        (
            include_str!("../nodes/sensor/chroma_clusters.wgsl"),
            "chroma_clusters",
        ),
        (
            include_str!("../nodes/sensor/luma_cluster.wgsl"),
            "luma_cluster",
        ),
        (
            include_str!("../nodes/sensor/highlight_evidence.wgsl"),
            "highlight_evidence",
        ),
        (
            include_str!("../nodes/sensor/highlight_evidence.wgsl"),
            "highlight_evidence_rows",
        ),
        (
            include_str!("../nodes/sensor/highlight_evidence.wgsl"),
            "highlight_evidence_columns",
        ),
        (
            include_str!("../nodes/sensor/dynamic_range.wgsl"),
            "dynamic_range_prepare",
        ),
        (
            include_str!("../nodes/sensor/dynamic_range.wgsl"),
            "dynamic_range_cells",
        ),
        (
            include_str!("../nodes/sensor/dynamic_range.wgsl"),
            "dynamic_range_fit",
        ),
        (
            include_str!("../nodes/sensor/dynamic_range.wgsl"),
            "dynamic_range_apply",
        ),
        (
            include_str!("../nodes/sensor/highlight_restoration.wgsl"),
            "highlight_prepare",
        ),
        (
            include_str!("../nodes/sensor/highlight_restoration.wgsl"),
            "highlight_classify",
        ),
        (
            include_str!("../nodes/sensor/highlight_restoration.wgsl"),
            "highlight_interpolate",
        ),
        (
            include_str!("../nodes/sensor/highlight_restoration.wgsl"),
            "highlight_finish",
        ),
        (
            include_str!("../nodes/sensor/blue_mismatch.wgsl"),
            "blue_mismatch",
        ),
        (
            include_str!("../nodes/color/sector_color.wgsl"),
            "sector_color",
        ),
        (
            include_str!("../nodes/finish/code_response.wgsl"),
            "code_response",
        ),
        (
            include_str!("../nodes/color/histogram_bilateral.wgsl"),
            "histogram_bilateral",
        ),
        (
            include_str!("../nodes/color/scalar_bilateral.wgsl"),
            "scalar_bilateral",
        ),
        (
            include_str!("../nodes/color/blue_guided_reconstruct.wgsl"),
            "blue_guide_vertical",
        ),
        (
            include_str!("../nodes/color/blue_guided_reconstruct.wgsl"),
            "blue_guide_horizontal",
        ),
        (
            include_str!("../nodes/color/blue_guided_reconstruct.wgsl"),
            "blue_outliers",
        ),
        (
            include_str!("../nodes/color/blue_guided_reconstruct.wgsl"),
            "blue_guided_restore",
        ),
        (
            include_str!("../nodes/color/blue_guided_reconstruct.wgsl"),
            "reduced_blue",
        ),
        (
            include_str!("../nodes/color/blue_guided_reconstruct.wgsl"),
            "reduced_restore",
        ),
        (include_str!("../nodes/color/packed_lab.wgsl"), "packed_lab"),
        (residual_finish.as_str(), "residual_sharp"),
        (residual_finish.as_str(), "residual_finish"),
        (residual_finish.as_str(), "residual_finish_in_place"),
        (
            include_str!("../nodes/finish/color_sharpen.wgsl"),
            "color_sharpen",
        ),
        (
            include_str!("../nodes/finish/proportional_sharpen.wgsl"),
            "proportional_sharpen",
        ),
        (
            include_str!("../nodes/color/spatial_color_gain.wgsl"),
            "spatial_color_gain",
        ),
        (
            include_str!("../nodes/finish/wavelet_contrast.wgsl"),
            "dwt_extract",
        ),
        (
            include_str!("../nodes/finish/wavelet_contrast.wgsl"),
            "dwt_forward",
        ),
        (
            include_str!("../nodes/finish/wavelet_contrast.wgsl"),
            "dwt_gain",
        ),
        (
            include_str!("../nodes/finish/wavelet_contrast.wgsl"),
            "dwt_inverse",
        ),
        (
            include_str!("../nodes/finish/wavelet_contrast.wgsl"),
            "dwt_copyback",
        ),
        (mask_image.as_str(), "mask_image"),
        (include_str!("../nodes/color/cell_gain.wgsl"), "cell_gain"),
        (include_str!("../nodes/finish/code_crop.wgsl"), "code_crop"),
        (black, "histogram_pass"),
        (black, "mean_pass"),
        (
            concat!(
                include_str!("../nodes/sensor/calibration_common.wgsl"),
                "\n",
                include_str!("../nodes/sensor/calibrate.wgsl")
            ),
            "main",
        ),
        (include_str!("../nodes/color/color.wgsl"), "main"),
        (include_str!("../nodes/finish/tone.wgsl"), "main"),
        (photographic_tone.as_str(), "photographic_tone"),
        (photographic_tone.as_str(), "photographic_brightness"),
        (photographic_sharpen.as_str(), "sharp_extract"),
        (photographic_sharpen.as_str(), "sharp_blur"),
        (photographic_sharpen.as_str(), "universal_sharpen"),
        (photographic_local_contrast.as_str(), "local_extract"),
        (photographic_local_contrast.as_str(), "local_blur"),
        (photographic_local_contrast.as_str(), "local_apply"),
        (tonal.as_str(), "reduce_guide"),
        (tonal.as_str(), "mean_horizontal"),
        (tonal.as_str(), "statistics"),
        (tonal.as_str(), "coefficients"),
        (tonal.as_str(), "mean_vertical"),
        (tonal.as_str(), "update_base"),
        (tonal.as_str(), "finish_mask"),
        (tonal.as_str(), "expand_mask"),
        (tonal.as_str(), "calculate_gain"),
        (tonal.as_str(), "apply_ranges"),
        (include_str!("../nodes/finish/encode.wgsl"), "main"),
        #[cfg(test)]
        (include_str!("../nodes/sensor/repair.wgsl"), "main"),
        (sharpen, "main"),
        (include_str!("../nodes/color/color_dq.wgsl"), "main"),
        (include_str!("shaders/view.wgsl"), "main"),
        (&view_half, "main"),
        (include_str!("shaders/scopes.wgsl"), "main"),
        (noise, "tile_input"),
        (noise, "block_mean"),
        (noise, "radius_map"),
        (noise, "bilateral"),
        (noise, "edge_map"),
        (noise, "local_mean"),
        (noise, "transpose_mean_input"),
        (noise, "transpose_mean_output"),
        (luminance, "luminance"),
        (luminance, "diffuse"),
        (luminance, "osf"),
        (luminance, "ratio"),
        (include_str!("../nodes/color/texture.wgsl"), "extract"),
        (include_str!("../nodes/color/texture.wgsl"), "blur"),
        (include_str!("../nodes/color/texture.wgsl"), "mix_texture"),
        (
            include_str!("../nodes/color/texture.wgsl"),
            "inspect_texture",
        ),
        (include_str!("../nodes/color/noise_stitch.wgsl"), "stitch"),
        (despeckle, "detect"),
        (despeckle, "compact"),
        (shadow_neutralize.as_str(), "analyze"),
        (shadow_neutralize.as_str(), "regional_filter"),
        (shadow_neutralize.as_str(), "neutralize"),
        (despeckle, "prefix"),
        (despeckle, "scatter"),
        (despeckle, "classify_ready"),
        (despeckle, "repair_ready"),
        (despeckle, "remaining"),
        (despeckle, "repair"),
        (camera, "main"),
        (include_str!("../nodes/sensor/cluster_repair.wgsl"), "main"),
        (highlight, "connected_flags"),
        (highlight, "neighborhood_map"),
        (highlight, "density_field"),
        (highlight, "donor_marks"),
        (highlight, "donor_prefix"),
        (highlight, "donor_scatter"),
        (highlight, "correction_table"),
        (highlight, "restore"),
        (banding, "fit"),
        (banding, "residual_field"),
        (banding, "quality"),
        (banding, "row_means"),
        (banding, "reduce_rows"),
        (banding, "apply"),
        (column, "horizontal"),
        (column, "block_deltas"),
        (column, "correct"),
        (pattern, "mask"),
        (pattern, "line_counts"),
        (pattern, "line_prefix"),
        (pattern, "horizontal"),
        (pattern, "vertical"),
        (pattern, "blend"),
        (pattern, "mask_image"),
        (sharpen, "signal"),
        (include_str!("../nodes/finish/resample.wgsl"), "main"),
        (noise, "global_tile"),
        (noise, "pattern_seed"),
        (noise, "global_tile_scalar"),
        (highlight, "table_interpolation"),
        (highlight, "bin_histogram"),
        (highlight, "bin_prefix"),
        (highlight, "bin_scatter"),
        (camera, "detect_records"),
        (camera, "detection_prefix"),
        (camera, "scatter_detections"),
        (noise, "cross_medians"),
        (camera, "detected_correct"),
        (camera, "detection_block_prefix"),
        (dng, "convert"),
        (dng, "quantize"),
        (mono, "mixing"),
        (mono, "directional"),
        (mono, "column"),
        (mono, "histogram"),
        (mono, "despeckle"),
        (mono, "signal"),
        (mono, "expand"),
        (sharpen, "monochrome"),
        (resize.as_str(), "main"),
        (
            include_str!("../nodes/sensor/fixed_point_correction.wgsl"),
            "scale",
        ),
        (
            include_str!("../nodes/sensor/fixed_point_correction.wgsl"),
            "statistics",
        ),
        (
            include_str!("../nodes/sensor/fixed_point_correction.wgsl"),
            "segments",
        ),
        (
            include_str!("../nodes/sensor/fixed_point_correction.wgsl"),
            "correct",
        ),
        (
            include_str!("../nodes/sensor/fixed_point_color.wgsl"),
            "main",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "pack",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "reduce",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "estimate_black",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "bilateral",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "edge_guide",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "neutralize",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "mean_horizontal",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "mean_vertical",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "expand",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "luminance",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "diffuse_noise",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "diffuse_constant",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "extrema",
        ),
        (
            include_str!("../nodes/color/range_reconstruction.wgsl"),
            "finish",
        ),
        (include_str!("../nodes/color/chroma.wgsl"), "horizontal"),
        (include_str!("../nodes/color/chroma.wgsl"), "apply"),
        (include_str!("../nodes/color/chroma.wgsl"), "recursive_init"),
        (
            include_str!("../nodes/color/chroma.wgsl"),
            "recursive_horizontal_pass",
        ),
        (
            include_str!("../nodes/color/chroma.wgsl"),
            "recursive_apply",
        ),
        (&signed_photographic, "main"),
        (&reference_saturation, "main"),
        (include_str!("../nodes/finish/root_detail.wgsl"), "root_map"),
        (
            include_str!("../nodes/finish/root_detail.wgsl"),
            "detail_vertical",
        ),
        (
            include_str!("../nodes/finish/root_detail.wgsl"),
            "detail_horizontal",
        ),
        (include_str!("../nodes/sensor/signed_repair.wgsl"), "repair"),
        (
            include_str!("../nodes/sensor/signed_repair.wgsl"),
            "despeckle",
        ),
        (
            include_str!("../nodes/sensor/red_detail.wgsl"),
            "horizontal",
        ),
        (include_str!("../nodes/sensor/red_detail.wgsl"), "apply"),
        (include_str!("../nodes/color/code_gain.wgsl"), "main"),
        (include_str!("../nodes/color/highlight_stream.wgsl"), "main"),
        (
            include_str!("../nodes/color/log_reconstruction.wgsl"),
            "prepare",
        ),
        (
            include_str!("../nodes/color/log_reconstruction.wgsl"),
            "gradient",
        ),
        (
            include_str!("../nodes/color/log_reconstruction.wgsl"),
            "row_statistics",
        ),
        (
            include_str!("../nodes/color/log_reconstruction.wgsl"),
            "reduce_statistics",
        ),
        (
            include_str!("../nodes/color/log_reconstruction.wgsl"),
            "edge_guide",
        ),
        (
            include_str!("../nodes/color/log_reconstruction.wgsl"),
            "forward",
        ),
        (
            include_str!("../nodes/color/log_reconstruction.wgsl"),
            "backward",
        ),
        (
            include_str!("../nodes/color/log_reconstruction.wgsl"),
            "combine",
        ),
        (
            include_str!("../nodes/color/log_reconstruction.wgsl"),
            "finalize",
        ),
        (
            include_str!("../nodes/color/weighted_white_balance.wgsl"),
            "black_statistics",
        ),
        (
            include_str!("../nodes/color/weighted_white_balance.wgsl"),
            "reduce",
        ),
        (
            include_str!("../nodes/color/weighted_white_balance.wgsl"),
            "sample_tone",
        ),
        (
            include_str!("../nodes/color/weighted_white_balance.wgsl"),
            "auto_histogram",
        ),
        (
            include_str!("../nodes/color/weighted_white_balance.wgsl"),
            "tone_image",
        ),
        (
            include_str!("../nodes/color/weighted_white_balance.wgsl"),
            "scores",
        ),
        (
            include_str!("../nodes/color/weighted_white_balance.wgsl"),
            "select_neutral",
        ),
        (
            include_str!("../nodes/color/weighted_white_balance.wgsl"),
            "neutral_histogram",
        ),
        (
            include_str!("../nodes/color/weighted_white_balance.wgsl"),
            "accumulate",
        ),
        (
            include_str!("../nodes/color/weighted_white_balance.wgsl"),
            "row_means",
        ),
        (visibility.as_str(), "histogram"),
        (visibility.as_str(), "fit"),
        (visibility.as_str(), "select_fit"),
        (visibility.as_str(), "adaptive_gain"),
        (visibility.as_str(), "adaptive_gain"),
        (visibility.as_str(), "sample_regions"),
        (visibility.as_str(), "summarize_regions"),
        (visibility.as_str(), "fit_regions"),
        (visibility.as_str(), "refine"),
    ];
    let mut modules = std::collections::HashMap::<*const u8, std::sync::Arc<str>>::new();
    kernels
        .into_iter()
        .map(|(code, entry)| KernelSource {
            module: modules
                .entry(code.as_ptr())
                .or_insert_with(|| code.into())
                .clone(),
            entry,
        })
        .collect()
}

/// The module's code with the shared helpers this kernel's group needs.
fn kernel_code(index: usize, code: &str) -> String {
    with_precise_arithmetic(with_clipping_layout(grouped_code(index, code)))
}

/// A module that calls precise arithmetic is compiled with it.
fn with_precise_arithmetic(code: String) -> String {
    if code.contains("precise_") {
        format!("{}\n{code}", include_str!("shaders/precise.wgsl"))
    } else {
        code
    }
}

/// A module that reads a packed clipping map is compiled with its layout.
pub(super) fn with_clipping_layout(code: String) -> String {
    if code.contains("clipping_flags(") {
        format!("{}{code}", crate::nodes::sensor::highlight::clipping_wgsl())
    } else {
        code
    }
}

fn grouped_code(index: usize, code: &str) -> String {
    let camera_repair = [
        Kernel::CameraRepair as usize,
        Kernel::CameraDetect as usize,
        Kernel::CameraPrefix as usize,
        Kernel::CameraScatter as usize,
        Kernel::CameraDetected as usize,
        Kernel::CameraBlocks as usize,
    ]
    .contains(&index);
    #[cfg(test)]
    let camera_repair = camera_repair || index == Kernel::Repair as usize;
    if [
        Kernel::Encode as usize,
        Kernel::View as usize,
        Kernel::ViewHalf as usize,
        Kernel::Scopes as usize,
        Kernel::DngConvert as usize,
        Kernel::DngQuantize as usize,
        Kernel::OutputResize as usize,
    ]
    .contains(&index)
    {
        format!("{}\n{code}", include_str!("shaders/sample.wgsl"))
    } else if (Kernel::NoiseTile as usize..=Kernel::NoiseStitch as usize).contains(&index)
        || (Kernel::ColumnHorizontal as usize..=Kernel::ColumnApply as usize).contains(&index)
        || (Kernel::NoiseGlobalTile as usize..=Kernel::NoiseGlobalScalarTile as usize)
            .contains(&index)
        || index == Kernel::NoiseMedian as usize
        || (Kernel::DirectionalBandingSmooth as usize..=Kernel::DirectionalBandingApply as usize)
            .contains(&index)
    {
        format!(
            "{}\n{code}",
            include_str!("../nodes/color/noise_common.wgsl")
        )
    } else if (Kernel::HighlightEvidence as usize..=Kernel::HighlightFinish as usize)
        .contains(&index)
    {
        format!(
            "{}\n{}\n{code}",
            include_str!("../nodes/sensor/byte_mask.wgsl"),
            include_str!("../nodes/sensor/highlight_common.wgsl")
        )
    } else if camera_repair {
        format!(
            "{}\n{code}",
            include_str!("../nodes/sensor/camera_common.wgsl")
        )
    } else {
        code.to_owned()
    }
}

/// Invocations per workgroup, as the kernel's shader declares.
#[cfg(test)]
pub(super) fn group_size(source: &KernelSource, index: usize) -> u64 {
    let module = wgpu::naga::front::wgsl::parse_str(&kernel_code(index, &source.module))
        .expect("valid kernel");
    module
        .entry_points
        .iter()
        .find(|entry| entry.name == source.entry)
        .expect("kernel entry point")
        .workgroup_size
        .iter()
        .map(|&side| u64::from(side))
        .product()
}

/// A second handwritten write list could repeat the same mistake.
/// Tests check shader writes, including writes in called functions.
#[cfg(test)]
fn shader_writes(code: &str, entry: &str) -> u32 {
    use wgpu::naga::{
        front::wgsl,
        valid::{Capabilities, GlobalUse, ValidationFlags, Validator},
    };
    let module = wgsl::parse_str(code).expect("valid shader for guard audit");
    let info = Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(&module)
        .expect("validated guard audit");
    let ep = module
        .entry_points
        .iter()
        .position(|p| p.name == entry)
        .unwrap();
    let function = info.get_entry_point(ep);
    let mut writes = 0;
    for (handle, variable) in module.global_variables.iter() {
        if let Some(binding) = &variable.binding {
            if function[handle].intersects(GlobalUse::WRITE | GlobalUse::ATOMIC) {
                assert_eq!(binding.group, 0);
                writes |= 1 << binding.binding;
            }
        }
    }
    writes
}

#[cfg(test)]
#[path = "kernels_test.rs"]
mod tests;
