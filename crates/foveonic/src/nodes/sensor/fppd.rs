//! Corrects sparse RGB gains and paired mono defects with explicit numerical grids.

use super::defect_set::{map_extent, DefectSet, Expansion};
use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, InitialContents::Zeroed, PreparedNode, Rewrite,
            Run, Sensor, Slot, TableSlot, UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};
use std::sync::Arc;

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::fppd);
}

pub type Mono = Prepared<true>;
pub type Color = Prepared<false>;

/// Mono repair searches ten samples around a site, then compares a -1..+2 patch (fppd.wgsl).
const MONO_SUPPORT: u32 = 12;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    // Physical width/height, paired-mono flag, preserve-blue flag.
    shape: [u32; 4],
    // First corrected x/y, then spacing between corrected x/y sites.
    grid: [u32; 4],
    // Corrected columns/rows, reserved.
    count: [u32; 4],
}

#[derive(Clone, Debug)]
pub struct Prepared<const MONO: bool> {
    params: Params,
    gains: Shared<f32>,
    defects: DefectSet,
}
impl<const MONO: bool> Prepared<MONO> {
    /// Grid contains origin x/y and spacing x/y. Gains are channel-major.
    /// Mono pairs need eleven readable pixels on each side and twelve below.
    /// Their minimum grid spacing keeps every search neighborhood independent.
    pub(crate) fn new(
        extent: [u32; 2],
        grid: [u32; 4],
        count: [u32; 2],
        gains: Vec<f32>,
    ) -> Result<Self> {
        let channels = if MONO { 2 } else { 3 };
        let valid = extent.iter().all(|v| *v > 0)
            && count.iter().all(|v| *v > 0)
            && grid[2] >= if MONO { 16 } else { 1 }
            && grid[3] >= if MONO { 32 } else { 1 }
            && gains.len() == channels * count[0] as usize
            && gains.iter().all(|v| v.is_finite());
        let last = [
            u64::from(grid[0]) + u64::from(count[0].saturating_sub(1)) * u64::from(grid[2]),
            u64::from(grid[1]) + u64::from(count[1].saturating_sub(1)) * u64::from(grid[3]),
        ];
        let border = if MONO { 11 } else { 0 };
        if !valid
            || grid[0] < border
            || grid[1] < border
            || last[0] + u64::from(border) >= u64::from(extent[0])
            || last[1] + u64::from(border) + u64::from(MONO) >= u64::from(extent[1])
        {
            return Err("invalid sparse phase-correction geometry or gains".into());
        }
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], u32::from(MONO), 0],
                grid,
                count: [count[0], count[1], 0, 0],
            },
            gains: gains.into(),
            defects: DefectSet::new(extent, [])?,
        })
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .join(self.gains.key())
            .join(self.defects.key())
    }
    pub(crate) fn account(&self, retained: &mut RetainedBytes) {
        self.gains.account(retained);
        self.defects.account(retained);
    }
}

impl Mono {
    pub(crate) fn with_defects(mut self, positions: Vec<u32>) -> Result<Self> {
        self.defects = DefectSet::new(self.extent(), positions.into_iter().map(|i| (i, 1)))?;
        Ok(self)
    }
}

impl Color {
    /// Correct R/G at the supplied sites while retaining the original blue channel.
    pub(crate) fn without_blue(mut self) -> Self {
        self.params.shape[3] = 1;
        self
    }
}

impl<const MONO: bool> crate::graph::contract::NodeIdentity for Arc<Prepared<MONO>> {
    fn node_key(&self, _: &str) -> Key {
        self.key()
    }
    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, Prepared::account);
        Some(())
    }
}

pub(crate) struct MonoPorts {
    pub blue: Rewrite<Self, CorrectedSensorBlue>,
    params: UniformSlot<Self, Params>,
    gains: TableSlot<Self, f32>,
    map: Slot<Self, u32>,
    expansion: Option<Expansion<Self>>,
}

impl PreparedNode for Arc<Mono> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = MonoPorts;
    type Output = Image<CorrectedSensorBlue>;
    fn node_label(&self) -> &'static str {
        "repair paired mono phase-detection pixels"
    }
    fn describe_ports(&self, b: &mut Builder<MonoPorts>) -> MonoPorts {
        b.require_extent(self.extent());
        MonoPorts {
            params: b.uniform(),
            gains: b.table_slot("Sparse phase gains", self.gains.len()),
            map: b.plane(
                "Packed defect map",
                Zeroed,
                Fixed(map_extent(self.extent())),
            ),
            expansion: self.defects.expansion(b),
            blue: b.rewrite(
                "phase-detection.blue",
                CorrectedSensorBlue,
                Inherited,
                SupportRule::Halo {
                    radius: MONO_SUPPORT,
                    alignment: 1,
                },
                Window::Whole,
            ),
        }
    }
    fn execute(&self, ctx: &mut Run<MonoPorts>, ports: MonoPorts) -> Result<Self::Output> {
        // Even the widest patch cannot reach another pair on the validated grid.
        let mut blue = ctx.rewrite(ports.blue)?;
        let mut defects = ctx.acquire(ports.map)?;
        self.defects
            .expand_into(ctx, ports.expansion, defects.write())?;
        shader::Mono {
            p: &ctx.upload_uniform(ports.params, &self.params)?,
            gains: ctx.upload_declared(ports.gains, &self.gains)?.binding(),
            defects: defects.read(),
            output: blue.binding(),
        }
        .dispatch_over(ctx.gpu, [self.params.count[0], self.params.count[1]]);
        Ok(blue)
    }
}

pub(crate) struct ColorPorts {
    pub rgb: Rewrite<Self, Sensor>,
    params: UniformSlot<Self, Params>,
    gains: TableSlot<Self, f32>,
}

impl PreparedNode for Arc<Color> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = ColorPorts;
    type Output = Image<Sensor>;
    fn node_label(&self) -> &'static str {
        "correct sparse phase gains"
    }
    fn describe_ports(&self, b: &mut Builder<ColorPorts>) -> ColorPorts {
        b.require_extent(self.extent());
        ColorPorts {
            params: b.uniform(),
            gains: b.table_slot("Sparse phase gains", self.gains.len()),
            rgb: b.rewrite(
                "phase-detection.rgb",
                Sensor,
                Inherited,
                SupportRule::Pointwise,
                Window::Whole,
            ),
        }
    }
    fn execute(&self, ctx: &mut Run<ColorPorts>, ports: ColorPorts) -> Result<Self::Output> {
        let mut rgb = ctx.rewrite(ports.rgb)?;
        shader::Color {
            p: &ctx.upload_uniform(ports.params, &self.params)?,
            gains: ctx.upload_declared(ports.gains, &self.gains)?.binding(),
            output: rgb.binding(),
        }
        .dispatch_over(ctx.gpu, [self.params.count[0], self.params.count[1]]);
        Ok(rgb)
    }
}

#[cfg(test)]
#[path = "fppd_test.rs"]
mod tests;
