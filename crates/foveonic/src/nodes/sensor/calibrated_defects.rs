//! Repairs serial-matched persistent sensor locations before noise filtering and restores clipped defects afterward.

use super::defect_set::DefectSet;
use crate::{
    graph::{
        contract::{Builder, Image, NodeIdentity, PreparedNode, Rewrite, Run, SensorLayers},
        SupportRule, Window,
    },
    noise_calibration::SensorDefects,
    recipe::{Key, RetainedBytes},
    source::Result,
};

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::calibrated_defects);
}

/// A repaired sample reads its 5x5 neighbourhood.
const SUPPORT: u32 = 2;
#[derive(Clone, Debug)]
pub struct Prepared {
    defects: DefectSet,
    clipped_only: bool,
}
impl Prepared {
    pub(crate) fn new(defects: DefectSet, clipped_only: bool) -> Self {
        Self {
            defects,
            clipped_only,
        }
    }
    pub(crate) fn is_identity(&self) -> bool {
        self.defects.len() == 0
    }
    pub(crate) fn output(&self) -> &'static str {
        if self.clipped_only {
            "sensor.clipped-defects"
        } else {
            "sensor.calibrated-defects"
        }
    }
}
/// A body's calibrated defects, each with the channels it affects as its state.
pub(crate) fn defects(map: &SensorDefects) -> Result<DefectSet> {
    DefectSet::new(map.extent, map.points.iter().map(|p| (p.pixel, p.channels)))
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    source: [u32; 4],
}

impl NodeIdentity for Prepared {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&u32::from(self.clipped_only)).join(self.defects.key())
    }
    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        self.defects.account(bytes);
        Some(())
    }
}
pub(crate) struct Ports {
    pub layers: Rewrite<Self, SensorLayers>,
}
impl PreparedNode for Prepared {
    type Ports = Ports;
    type Output = Image<SensorLayers>;
    fn node_label(&self) -> &'static str {
        "repair calibrated sensor defects"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.defects.extent());
        Ports {
            layers: b.rewrite(
                self.output(),
                SensorLayers,
                foveonic_engine::Geometry::Fixed(self.defects.extent()),
                SupportRule::Halo {
                    radius: SUPPORT,
                    alignment: 1,
                },
                Window::Whole,
            ),
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        if self.is_identity() {
            return ctx.forward(ports.layers);
        }
        // Each pixel has one writer. Neighbourhood reads skip every channel
        // marked by the same immutable defect set before loading its value.
        let mut layers = ctx.rewrite(ports.layers)?;
        let [width, height] = self.defects.extent();
        let count = self.defects.len();
        shader::CalibratedDefectRepair {
            p: &ctx.uniform(&Params {
                source: [width, height, count, u32::from(self.clipped_only)],
            })?,
            defect_entries: ctx
                .upload_table("Defect set", self.defects.upload_entries())?
                .binding(),
            repaired: layers.binding(),
        }
        .dispatch_over(ctx.gpu, [count, 1]);
        Ok(layers)
    }
}
