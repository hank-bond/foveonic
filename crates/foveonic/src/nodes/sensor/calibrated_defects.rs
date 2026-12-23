//! Repairs serial-matched persistent sensor locations before noise filtering and restores clipped defects afterward.

use super::defect_set::DefectSet;
use crate::{
    graph::{
        contract::{
            Builder, Image, NodeIdentity, PreparedNode, Rewrite, Run, SensorLayers, TableSlot,
            UniformSlot,
        },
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

struct Repair {
    params: UniformSlot<Ports, Params>,
    entries: TableSlot<Ports, [u32; 2]>,
}

pub(crate) struct Ports {
    pub layers: Rewrite<Self, SensorLayers>,
    repair: Option<Repair>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<SensorLayers>;
    fn node_label(&self) -> &'static str {
        "repair calibrated sensor defects"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.defects.extent());
        Ports {
            repair: (!self.is_identity()).then(|| Repair {
                params: b.uniform(),
                entries: b.table_slot("Defect set", self.defects.upload_entries().len()),
            }),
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
        let Some(repair) = ports.repair else {
            return ctx.forward(ports.layers);
        };
        // Each pixel has one writer. Neighbourhood reads skip every channel
        // marked by the same immutable defect set before loading its value.
        let mut layers = ctx.rewrite(ports.layers)?;
        let [width, height] = self.defects.extent();
        let count = self.defects.len();
        shader::CalibratedDefectRepair {
            p: &ctx.upload_uniform(
                repair.params,
                &Params {
                    source: [width, height, count, u32::from(self.clipped_only)],
                },
            )?,
            defect_entries: ctx
                .upload_declared(repair.entries, self.defects.upload_entries())?
                .binding(),
            repaired: layers.binding(),
        }
        .dispatch_over(ctx.gpu, [count, 1]);
        Ok(layers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::contract::{run_for_test, test_outputs};

    #[test]
    #[ignore = "gpu"]
    fn empty_defects_forward_layers_without_allocating() {
        let gpu = crate::gpu::Context::test();
        let extent = [9, 7];
        let input = gpu.upload("Sensor layers", &[[42f32; 3]; 9 * 7]).unwrap();
        let node = Prepared::new(DefectSet::new(extent, []).unwrap(), false);
        let outputs = test_outputs(&node, extent);
        assert_eq!(
            node.declared_scratch_bytes(extent, &[true], &outputs),
            Some(0)
        );
        let before = gpu.executor().activity();
        let output = run_for_test(
            gpu.executor(),
            "CalibratedDefects",
            &node,
            extent,
            &[&input],
            &mut Default::default(),
        )
        .unwrap();
        let work = gpu.executor().activity().since(before);
        assert_eq!(output.buffer().identity(), input.identity());
        assert_eq!(
            work.storage_bytes + work.upload_bytes + work.uniform_bytes,
            0
        );
        assert_eq!(work.dispatches, 0);
    }
}
