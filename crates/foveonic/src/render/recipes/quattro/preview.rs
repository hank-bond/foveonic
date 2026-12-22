//! Reduces factory-repaired Quattro RGB before image-wide speckle and highlight processing.

use super::{defects, stage2};
use crate::{
    graph::{
        contract::{CorrectedSensorBlue, Mask, OutputId, Sensor},
        Graph,
    },
    nodes::{
        color::purple_fringe,
        sensor::{chroma_clusters, highlight_restoration, pool},
    },
    render::Scale,
    source::{Metadata, Result},
};
use std::sync::Arc;

pub(super) struct NativeRepairs {
    pub rgb: OutputId<Sensor>,
    pub restoration: highlight_restoration::Prepared,
    pub clusters: Arc<chroma_clusters::Prepared>,
    pub optical: Option<Arc<purple_fringe::Prepared>>,
}

pub(super) struct WorkingInputs {
    pub rgb: OutputId<Sensor>,
    pub blue: OutputId<CorrectedSensorBlue>,
    pub highlight_mask: OutputId<Mask>,
    pub recovery_mask: Option<OutputId<Mask>>,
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
    let node = graph.connect(native.clusters, "preview-native-repairs", |p| {
        Ok([p.rgb.input().bind(native.rgb)])
    })?;
    let mut repaired = node.id(node.ports.rgb.output())?;
    if let Some(prepared) = native.optical {
        let node = graph.connect(prepared, "preview-native-repairs", |p| {
            Ok([p.input.bind(repaired)])
        })?;
        repaired = node.id(&node.ports.output)?;
    }
    let pool = |signal| {
        pool::Prepared::new(geometry.native, geometry.scale.divisor(), scale, signal)?
            .with_extent(geometry.extent)
            .map(|p| p.with_origin(geometry.origin))
    };
    let pooled = graph.connect(
        pool(pool::Signal::Rgb)?.corrected(),
        "sensor-rgb-grid",
        |p| Ok([p.image.input().from(repaired.index())]),
    )?;
    let unfiltered = pooled.id(pooled.ports.image.output())?;
    let unfiltered = graph.output_id(unfiltered.index(), Sensor)?;
    let restoration = native.restoration;
    let node = graph.connect(
        restoration.evidence(pool(pool::Signal::Rgb)?)?,
        "sensor-clipping-grid",
        |p| Ok([p.input.bind(repaired)]),
    )?;
    let evidence = node.id(&node.ports.output)?;
    for input in [unfiltered.index(), evidence.index()] {
        graph.retain_for_session(input);
        graph.retain_as_sensor_data(input);
    }
    let energy = super::pool_noise_energy(geometry.native, geometry.scale);
    let node = graph.connect(
        Arc::new(defects::prepare_despeckle(metadata)?.on_grid(geometry, energy)?),
        "working-grid",
        |p| Ok([p.input.bind(unfiltered)]),
    )?;
    let rgb = node.id(&node.ports.output)?;
    let node = graph.connect(restoration.on_grid(geometry)?, "working-grid", |p| {
        let clipping = p
            .clipping
            .as_ref()
            .ok_or("preview requires clipping inputs")?;
        Ok([
            p.input.bind(rgb),
            clipping.controls.bind(evidence),
            clipping.unfiltered.bind(unfiltered),
        ])
    })?;
    let restored = node.id(&node.ports.rgb)?;
    let highlight_mask = node.id(&node.ports.mask)?;
    let recovery_mask = node.ports.flags().map(|h| node.id(h)).transpose()?;
    let rgb = if let Some(prepared) = stage2::prepare_shading(metadata, white_balance)? {
        stage2::shade_rgb(
            graph,
            prepared.on_grid(geometry)?.named("preview.shaded-rgb"),
            restored,
            "working-grid",
        )?
    } else {
        restored
    };
    let node = graph.connect(
        crate::nodes::color::extract_blue::Prepared(geometry.extent),
        "",
        |p| Ok([p.input.bind(rgb)]),
    )?;
    let blue = node.id(&node.ports.output)?;
    for input in [rgb.index(), blue.index(), highlight_mask.index()]
        .into_iter()
        .chain(recovery_mask.map(|id| id.index()))
    {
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
