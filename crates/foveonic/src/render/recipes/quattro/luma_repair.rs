//! Prepares bounded luma defect catalogues and full-size Quattro blue-plane repair controls.

use crate::{
    nodes::sensor::{blue_despeckle, luma_cluster, ordered_blue_repair},
    profile::Profile,
    recipe::Key,
    render::{Engine, Keep},
    source::{MatrixEncoding, Metadata, Result},
};
use std::sync::Arc;

fn extent(metadata: &Metadata) -> Result<[u32; 2]> {
    if !super::defects::supported(metadata) {
        return Err("luma repair requires the ordinary DP Auto-calibration route".into());
    }
    Ok([
        u32::try_from(metadata.width())?,
        u32::try_from(metadata.height())?,
    ])
}

pub(super) fn prepare_records<const STAGE: u32>(
    engine: &Engine,
    metadata: &Arc<Metadata>,
    profile: &mut Profile,
) -> Result<Arc<ordered_blue_repair::Prepared<STAGE>>> {
    engine.prepared(metadata, Key::default(), Keep::ForPhoto, || {
        profile.measure("prepare ordered blue repair", || records(metadata))
    })
}

fn records<const STAGE: u32>(metadata: &Metadata) -> Result<ordered_blue_repair::Prepared<STAGE>> {
    let extent = extent(metadata)?;
    let gain = if STAGE == ordered_blue_repair::DARK_OFFSETS {
        let name = if super::tiger::supported(metadata) {
            "SensorAdjustmentGainFact_BR_3COL_HI_RGBave"
        } else if super::calibration::is_ordinary_sd(metadata) {
            "SensorAdjustmentGainFact_HI"
        } else {
            "SensorAdjustmentGainFact"
        };
        if let Some(gain) = metadata.matrix(name) {
            *gain.values.get(2).ok_or("short sensor adjustment gains")? as f32
        } else {
            1.
        }
    } else {
        1.
    };
    ordered_blue_repair::Prepared::new(
        extent,
        super::defects::expand_records(metadata, "BadPixelsLumaF23")?,
        super::defects::severity(metadata)?.pixels,
        gain,
    )
}

const DESPECKLE_THRESHOLD: f32 = 1.;
const DARK_PAIR_MINIMUM_DIFFERENCE: f32 = 10.;

pub(super) fn dark_pairs(metadata: &Metadata) -> Result<blue_despeckle::Prepared> {
    blue_despeckle::Prepared::dark_pairs(
        extent(metadata)?,
        super::repair::BLUE_NOISE,
        DESPECKLE_THRESHOLD,
        DARK_PAIR_MINIMUM_DIFFERENCE,
    )
}

pub(super) fn general_despeckle(metadata: &Metadata) -> Result<blue_despeckle::Prepared> {
    let extent = extent(metadata)?;
    let area = super::calibration::recorded_window(metadata)?;
    // The caller rounds the inclusive rectangle into half-resolution cells.
    // The high-plane worker doubles those cell coordinates again.
    let bounds = [
        (area[0] / 2) * 2,
        (area[1] / 2) * 2,
        area[2].div_ceil(2) * 2,
        area[3].div_ceil(2) * 2,
    ];
    blue_despeckle::Prepared::general(
        extent,
        super::repair::BLUE_NOISE,
        DESPECKLE_THRESHOLD,
        bounds,
    )
}

pub(super) fn prepare_clusters(metadata: &Metadata) -> Result<luma_cluster::Prepared> {
    let extent = extent(metadata)?;
    let severity = super::defects::severity(metadata)?;
    let mut clusters = vec![];
    if let Some(matrix) = metadata.matrix("BadClustersLumaF23") {
        if matrix.encoding != MatrixEncoding::Uint16 {
            return Err("invalid luma cluster catalogue type".into());
        }
        let words = &matrix.values;
        let mut cursor = 0;
        while cursor < words.len() {
            if words.len() - cursor < 4 {
                return Err("truncated luma cluster header".into());
            }
            let header = words[cursor] as u32;
            let row = words[cursor + 1] as u32;
            let column = words[cursor + 2] as u32;
            let properties = words[cursor + 3] as u32;
            let count = (properties & 255) as usize;
            cursor += 4;
            if words.len() - cursor < count {
                return Err("truncated luma cluster points".into());
            }
            if header >> 14 == severity.pixels {
                clusters.push(luma_cluster::Cluster {
                    origin: [row & 32767, column],
                    extent: [(header >> 7) & 127, header & 127],
                    margin: properties >> 8,
                    points: words[cursor..cursor + count]
                        .iter()
                        .map(|v| {
                            let v = *v as u32;
                            [v >> 8, v & 255]
                        })
                        .collect(),
                });
            }
            cursor += count;
        }
    }
    luma_cluster::Prepared::new(extent, clusters, severity.cluster_margin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "gpu originals"]
    fn fixed_catalogue_preparation_reuses_shared_payloads_without_source_samples() {
        let source = Arc::new(
            crate::source::Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap(),
        );
        let weak = Arc::downgrade(&source);
        let metadata = source.metadata.clone();
        drop(source);
        assert!(weak.upgrade().is_none());
        let engine = Engine::test_executor();
        let mut profile = Profile::new(crate::profile::Mode::Wall);
        fn check<const STAGE: u32>(
            engine: &Engine,
            metadata: &Arc<Metadata>,
            profile: &mut Profile,
        ) {
            let first = prepare_records::<STAGE>(engine, metadata, profile).unwrap();
            let spans = profile.host.len();
            for _ in 0..10 {
                let repeated = prepare_records::<STAGE>(engine, metadata, profile).unwrap();
                assert!(Arc::ptr_eq(&first, &repeated));
                assert_eq!(first.key(), repeated.key());
            }
            assert_eq!(
                profile.host.len(),
                spans,
                "warm graph authoring must not rebuild a catalogue"
            );
        }
        use ordered_blue_repair::{DARK_OFFSETS, DIRECTIONAL, GENERAL};
        check::<DIRECTIONAL>(&engine, &metadata, &mut profile);
        check::<DARK_OFFSETS>(&engine, &metadata, &mut profile);
        check::<GENERAL>(&engine, &metadata, &mut profile);
        let first = super::super::defects::prepare(&engine, &metadata, &mut profile).unwrap();
        let spans = profile.host.len();
        let repeated = super::super::defects::prepare(&engine, &metadata, &mut profile).unwrap();
        assert!(Arc::ptr_eq(&first, &repeated));
        assert_eq!(profile.host.len(), spans);
        assert_eq!(
            profile
                .host
                .iter()
                .filter(|s| s.stage == "prepare ordered blue repair")
                .count(),
            3
        );
        assert_eq!(
            profile
                .host
                .iter()
                .filter(|s| s.stage == "prepare ordered chroma repair")
                .count(),
            1
        );
        let bytes = engine.cached_preparation_bytes();
        assert!(bytes > 0 && bytes < 64 * 1024 * 1024);
        eprintln!("fixed Quattro repair preparation retained bytes: {bytes}");
        engine.clear_preparation();
        assert_eq!(engine.cached_preparation_bytes(), 0);
        assert!(weak.upgrade().is_none());
    }
}
