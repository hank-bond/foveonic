//! Composes blue-speckle repair, channel-ratio correction and neighborhood filtering without changing its source.

use super::{chromatic_ratio, neighborhood_decorrelate, rgb_prefilter};
use crate::gpu::shader::color::channel_noise_replace as shader;
use crate::{
    gpu::Binding::{Read, Write},
    graph::{
        contract::{Builder, Image, NodeIdentity, Out, PreparedNode, Rewrite, Run, Sensor},
        SupportRule::{Global, Pointwise},
        Window::Whole,
    },
    nodes::sensor::blue_despeckle,
    recipe::{Key, RetainedBytes},
    source::Result,
};
use foveonic_engine::Geometry::Fixed;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
}

mod layout {
    use super::Params;
    crate::gpu::bindings!(color::channel_noise_replace);
}

pub(crate) struct Prepared {
    extent: [u32; 2],
    despeckle: blue_despeckle::NeighborRange,
    ratio: chromatic_ratio::Prepared,
    decorrelate: neighborhood_decorrelate::Prepared,
    filter: rgb_prefilter::RangePrepared,
}

impl Prepared {
    pub(crate) fn new(
        extent: [u32; 2],
        despeckle: blue_despeckle::NeighborRange,
        ratio: chromatic_ratio::Prepared,
        decorrelate: neighborhood_decorrelate::Prepared,
        filter: rgb_prefilter::RangePrepared,
    ) -> Result<Self> {
        if extent.contains(&0)
            || [
                despeckle.extent(),
                ratio.extent(),
                decorrelate.extent(),
                filter.extent(),
            ]
            .iter()
            .any(|v| *v != extent)
        {
            return Err("channel noise stages require matching extents".into());
        }
        Ok(Self {
            extent,
            despeckle,
            ratio,
            decorrelate,
            filter,
        })
    }
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&self.extent)
            .join(self.despeckle.key())
            .join(self.ratio.key())
            .join(self.decorrelate.key())
            .join(self.filter.key())
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |p, bytes| {
            p.ratio.account(bytes);
            p.decorrelate.account(bytes);
            p.filter.account(bytes);
        });
        Some(())
    }
}

pub(crate) struct Ports {
    pub rgb: Out<Self, Sensor>,
    pub source: Rewrite<Self, Sensor>,
}

impl PreparedNode for Arc<Prepared> {
    type Ports = Ports;
    type Output = (Option<Image<Sensor>>, Image<Sensor>);

    fn node_label(&self) -> &'static str {
        "filter channel noise"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        Ports {
            rgb: b.output_with_support_rule("noise.rgb", Sensor, Fixed(self.extent), Global),
            source: b.rewrite(
                "noise.source-after",
                Sensor,
                Fixed(self.extent),
                Pointwise,
                Whole,
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        if ctx.extent != self.extent {
            return Err("channel noise filter extent mismatch".into());
        }
        let source = ctx.forward(ports.source)?;
        if !ctx.needed(&ports.rgb) {
            return Ok((None, source));
        }
        let input = source.buffer();
        let gpu = ctx.gpu;
        let [w, h] = self.extent;
        let mut channels = {
            let uniform = gpu.uniform(&Params {
                shape: [w, h, 0, 0],
            })?;
            let mut blue = gpu.storage("Extracted blue channel", input.size() / 3)?;
            super::extract_blue::dispatch(gpu, input, &uniform, blue.write(), [w, h], ctx.profile)?;
            let blue = self.despeckle.apply(gpu, blue, ctx.profile)?;
            let mut replaced = gpu.storage("Nonnegative repaired channels", input.size())?;
            gpu.dispatch_profiled(
                shader::CHANNEL_NOISE_REPLACE,
                &mut [
                    (0, Read(input)),
                    (1, Read(&blue)),
                    (2, Read(&uniform)),
                    (3, Write(replaced.write())),
                ],
                [w.div_ceil(8), h.div_ceil(8)],
                ctx.profile,
            )?;
            replaced
        };
        // Each filter reads its neighbors. Alternate the two planes so those reads stay stable.
        let mut rgb = ctx.output(ports.rgb)?;
        chromatic_ratio::apply(gpu, &channels, &self.ratio, rgb.write(), ctx.profile)?;
        neighborhood_decorrelate::apply(
            gpu,
            rgb.buffer(),
            &self.decorrelate,
            channels.write(),
            ctx.profile,
        )?;
        rgb_prefilter::apply_range(gpu, &channels, &self.filter, rgb.write(), ctx.profile)?;
        Ok((Some(rgb), source))
    }
}
