//! Reduces factory-repaired Quattro RGB before image-wide speckle and highlight processing.

use super::{defects, stage2};
use crate::{
    graph::{Graph, Operation},
    nodes::{
        color::purple_fringe,
        sensor::{chroma_clusters, highlight_restoration, pool},
    },
    render::Scale,
    source::{Metadata, Result},
};
use std::sync::Arc;

pub(super) struct NativeRepairs {
    pub rgb: usize,
    pub restoration: highlight_restoration::Prepared,
    pub clusters: Arc<chroma_clusters::Prepared>,
    pub optical: Option<Arc<purple_fringe::Prepared>>,
}

pub(super) struct WorkingInputs {
    pub rgb: usize,
    pub blue: usize,
    pub highlight_mask: usize,
    pub recovery_mask: Option<usize>,
}

/// Catalogue repairs keep native coordinates. Neighborhood detection and
/// recovery consume means and original recovery controls on the working grid.
pub(super) fn build(
    graph: &mut Graph,
    metadata: &Metadata,
    scale: Scale,
    native: NativeRepairs,
    white_balance: &str,
) -> Result<WorkingInputs> {
    let geometry = super::color_grid(metadata, scale)?;
    let mut repaired = graph.add_scoped(
        Operation::ChromaClusters(native.clusters),
        &[native.rgb],
        "preview-native-repairs",
    )?;
    if let Some(prepared) = native.optical {
        repaired = graph.add_scoped(
            Operation::PurpleFringe(prepared),
            &[repaired],
            "preview-native-repairs",
        )?;
    }
    let pool = |signal| {
        pool::Prepared::new(geometry.native, geometry.scale.divisor(), scale, signal)?
            .with_extent(geometry.extent)
            .map(|p| p.with_origin(geometry.origin))
    };
    let pooled = graph.connect(
        pool(pool::Signal::Rgb)?.corrected(),
        "sensor-rgb-grid",
        |p| Ok([p.input().from(repaired)]),
    )?;
    let rgb = pooled.id(pooled.ports.output())?.index();
    let restoration = native.restoration;
    let evidence = graph.add_scoped(
        Operation::HighlightEvidence(restoration.evidence(pool(pool::Signal::Rgb)?)?),
        &[repaired],
        "sensor-clipping-grid",
    )?;
    for input in [rgb, evidence] {
        graph.retain_for_session(input);
        graph.retain_as_sensor_data(input);
    }
    let unfiltered = rgb;
    let energy = super::pool_noise_energy(geometry.native, geometry.scale);
    let rgb = graph.add_scoped(
        Operation::RgbDespeckle(Arc::new(
            defects::prepare_despeckle(metadata)?.on_grid(geometry, energy)?,
        )),
        &[rgb],
        "working-grid",
    )?;
    let node = graph.connect(restoration.on_grid(geometry)?, "working-grid", |p| {
        let clipping = p
            .clipping
            .as_ref()
            .ok_or("preview requires clipping inputs")?;
        Ok([
            p.input.from(rgb),
            clipping.controls.from(evidence),
            clipping.unfiltered.from(unfiltered),
        ])
    })?;
    let restored = node.id(&node.ports.rgb)?.index();
    let highlight_mask = node.id(&node.ports.mask)?.index();
    let recovery_mask = node
        .ports
        .flags
        .as_ref()
        .map(|h| node.id(h))
        .transpose()?
        .map(|id| id.index());
    let rgb = if let Some(prepared) = stage2::prepare_shading(metadata, white_balance)? {
        graph.add_scoped(
            Operation::SpatialColorGain {
                prepared: Arc::new(prepared.on_grid(geometry)?),
                output: "preview.shaded-rgb",
            },
            &[restored],
            "working-grid",
        )?
    } else {
        restored
    };
    let node = graph.connect(
        crate::nodes::color::extract_blue::Prepared(geometry.extent),
        "",
        |p| Ok([p.input.from(rgb)]),
    )?;
    let blue = node.id(&node.ports.output)?.index();
    for input in [rgb, blue, highlight_mask].into_iter().chain(recovery_mask) {
        graph.retain_for_session(input);
        graph.retain_as_sensor_data(input);
    }
    Ok(WorkingInputs {
        rgb,
        blue,
        highlight_mask,
        recovery_mask,
    })
}
