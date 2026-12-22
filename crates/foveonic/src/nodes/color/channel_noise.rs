//! Composes blue-speckle repair, channel-ratio correction and neighborhood filtering without changing its source.

use super::extract_blue::{ExtractBlue, Params};
use super::{chromatic_ratio, neighborhood_decorrelate, rgb_prefilter};
use crate::{
    graph::{
        contract::{
            Builder, Image, InitialContents::Zeroed, NodeIdentity, Out, PreparedNode, Rewrite, Run,
            Sensor, Slot, UniformSlot,
        },
        SupportRule::{Global, Pointwise},
        Window::Whole,
    },
    nodes::sensor::blue_despeckle,
    recipe::{Key, RetainedBytes},
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};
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

struct Work {
    params: UniformSlot<Ports, Params>,
    blue: Slot<Ports, f32>,
    despeckle: blue_despeckle::Repair<Ports>,
    channels: Slot<Ports, [f32; 3]>,
    ratio: chromatic_ratio::Work<Ports>,
    decorrelate: neighborhood_decorrelate::Work<Ports>,
    filter: rgb_prefilter::RangeWork<Ports>,
}

pub(crate) struct Ports {
    work: Option<Work>,
    pub rgb: Out<Self, Sensor>,
    pub source: Rewrite<Self, Sensor>,
}

impl PreparedNode for Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = (Option<Image<Sensor>>, Image<Sensor>);

    fn node_label(&self) -> &'static str {
        "filter channel noise"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent);
        let rgb = b.output_with_support_rule("noise.rgb", Sensor, Fixed(self.extent), Global);
        Ports {
            work: b.needed(&rgb).then(|| Work {
                params: b.uniform(),
                blue: b.plane("Extracted blue channel", Zeroed, Inherited),
                despeckle: self.despeckle.declare(b),
                channels: b.plane("Nonnegative repaired channels", Zeroed, Inherited),
                ratio: self.ratio.declare(b),
                decorrelate: self.decorrelate.declare(b),
                filter: self.filter.declare(b),
            }),
            rgb,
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
        let Some(work) = ports.work else {
            return Ok((None, source));
        };
        let [w, h] = ctx.extent;
        let mut channels = {
            let p = &ctx.upload_uniform(
                work.params,
                &Params {
                    shape: [w, h, 0, 0],
                },
            )?;
            let mut blue = ctx.acquire(work.blue)?;
            ExtractBlue {
                source: source.read(),
                extract_params: p,
                blue: blue.write(),
            }
            .dispatch(ctx);
            let blue = self.despeckle.apply(ctx, work.despeckle, blue)?;
            let mut replaced = ctx.acquire(work.channels)?.flatten();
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
        self.ratio
            .apply(ctx, work.ratio, channels.read(), rgb.binding())?;
        self.decorrelate
            .apply(ctx, work.decorrelate, rgb.read(), channels.write())?;
        self.filter
            .apply(ctx, work.filter, channels.read(), rgb.binding())?;
        Ok((Some(rgb), source))
    }
}

#[test]
#[ignore = "gpu"]
fn channel_noise_allocates_only_for_filtered_rgb() {
    use crate::graph::contract::{check_allocation, test_outputs};

    let gpu = crate::gpu::Context::test();
    let extent = [17, 13];
    let model = [1., 1., 1., 0., 0., 0., 0., 0., 0.];
    let intensity = vec![1.; 14_385];
    let range = vec![1.; 2_048];
    let node = Arc::new(
        Prepared::new(
            extent,
            blue_despeckle::NeighborRange::new(extent, [1., 0., 0.], 1.).unwrap(),
            chromatic_ratio::Prepared::new(extent, [1.; 3], model).unwrap(),
            neighborhood_decorrelate::Prepared::new(
                extent,
                model,
                intensity.clone(),
                range.clone(),
                1.,
            )
            .unwrap(),
            rgb_prefilter::RangePrepared::new(extent, model, intensity, range, 1., 3, None)
                .unwrap(),
        )
        .unwrap(),
    );
    let outputs = test_outputs(&node, extent);
    let scratch = |required| node.declared_scratch_bytes(extent, required, &outputs);
    assert_eq!(scratch(&[false, true]), Some(0));
    assert_eq!(scratch(&[true, true]), scratch(&[true, false]));

    let source = gpu
        .upload("Channel noise input", &[[100_f32; 3]; 17 * 13])
        .unwrap();
    let (rgb, forwarded) = check_allocation(
        gpu.executor(),
        "ChannelNoise",
        &node,
        extent,
        &[(&source, extent)],
        &[true, false],
    );
    assert!(rgb.is_some());
    assert!(forwarded.buffer().shares_storage(&source));
}
