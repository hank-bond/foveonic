//! Composes blue-speckle repair, channel-ratio correction and neighborhood filtering without changing its source.

use super::extract_blue::{ExtractBlue, Params};
use super::{chromatic_ratio, neighborhood_decorrelate, rgb_prefilter};
use crate::{
    graph::contract::InitialContents::Zeroed,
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

crate::gpu::bindings!(color::channel_noise_replace);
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
        b.require_extent(self.extent);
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
        let source = ctx.forward(ports.source)?;
        if !ctx.needed(&ports.rgb) {
            return Ok((None, source));
        }
        let [w, h] = ctx.extent;
        let mut channels = {
            let p = &ctx.uniform(&Params {
                shape: [w, h, 0, 0],
            })?;
            let mut blue = ctx.scratch_plane("Extracted blue channel", Zeroed)?;
            ExtractBlue {
                source: source.read(),
                extract_params: p,
                blue: blue.write(),
            }
            .dispatch(ctx);
            let blue = self.despeckle.apply(ctx, blue)?;
            let mut replaced = ctx
                .scratch_plane::<[f32; 3]>("Nonnegative repaired channels", Zeroed)?
                .flatten();
            ChannelNoiseReplace {
                source: source.read(),
                blue: blue.read(),
                p,
                output: replaced.write(),
            }
            .dispatch(ctx);
            replaced
        };
        let mut rgb = ctx.output(ports.rgb)?;
        chromatic_ratio::apply(ctx, channels.read(), &self.ratio, rgb.binding())?;
        neighborhood_decorrelate::apply(ctx, rgb.read(), &self.decorrelate, channels.write())?;
        rgb_prefilter::apply_range(ctx, channels.read(), &self.filter, rgb.binding())?;
        Ok((Some(rgb), source))
    }
}
