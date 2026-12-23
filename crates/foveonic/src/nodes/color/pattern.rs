//! Prepares repeatable pattern-correction geometry without moving photo work to the CPU.

//!
//! Adapted with owner permission from Foveonic noise.rs and filtering/pattern.rs
//! at e47af35. Photographic detection, ordering, and swaps execute on GPU.
use super::reconstruction;
#[cfg(test)]
#[path = "pattern_test.rs"]
mod tests;

use crate::{
    graph::{
        contract::{
            Builder, Image, In, InitialContents::Unspecified, LuminanceRatio, NodeIdentity, Out,
            PatternSeedTiles, PreparedNode, Product, RatioTiles, Returned, Run, ScalarField, Slot,
            TableSlot, UniformSlot,
        },
        SupportRule::Global,
        Window::Whole,
    },
    noise::{Parameters, RecipeStage},
    recipe::{Key, RetainedBytes, Shared},
    render::allocation::uploaded_bytes,
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

mod shader {
    use super::Params as PatternParams;
    crate::gpu::bindings!(color::pattern);
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    thresholds: [f32; 4],
}

pub(crate) struct Prepared {
    geometry: Parameters,
    pub(super) half: u32,
    pub(super) thresholds: [f32; 4],
    offsets: Shared<u32>,
}

impl Prepared {
    const RATIO: &'static str = "detail.ratio";
    const MASK: &'static str = "pattern.mask";

    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params()).with_shared(&self.offsets)
    }

    fn params(&self) -> Params {
        let p = self.geometry;
        Params {
            shape: [p.tile[0], p.tile[1], p.tile_count(), self.half],
            thresholds: self.thresholds,
        }
    }
    /// Whether any ratio inside the blending rectangle can change. The shader blends only
    /// ratios strictly within the blend threshold, so a zero threshold blends nothing.
    /// Swaps still permute the outer tile margin when this is false.
    pub(crate) fn blends(&self) -> bool {
        let [blend_threshold, _, blend, _] = self.thresholds;
        blend_threshold > 0. && blend > 0.
    }

    pub(crate) fn new(geometry: Parameters, half: u32, thresholds: [f32; 4]) -> Result<Self> {
        if geometry.tile[..2].contains(&0)
            || geometry.tile_count() == 0
            || half > 4
            || thresholds.iter().any(|v| !v.is_finite())
            || thresholds[0] < 0.
            || thresholds[1] < 0.
            || !(0. ..=1.).contains(&thresholds[2])
        {
            return Err("invalid pattern geometry or thresholds".into());
        }
        let span = half * 2 + 1;
        let (mut x, mut y, mut z, mut w) =
            (123456789_u32, 362436069_u32, 521288629_u32, 88675123_u32);
        let offsets: Vec<_> = (0..span * 512)
            .map(|_| {
                let t = x ^ (x << 11);
                (x, y, z) = (y, z, w);
                w = w ^ (w >> 19) ^ t ^ (t >> 8);
                w % span
            })
            .collect();
        Ok(Self {
            geometry,
            half,
            thresholds,
            offsets: offsets.into(),
        })
    }
}

impl NodeIdentity for Prepared {
    fn node_key(&self, output: &str) -> Key {
        let key = self.geometry.key(RecipeStage::Geometry).join(self.key());
        if matches!(output, Self::RATIO | Self::MASK) {
            key.with(&self.geometry.region)
        } else {
            key
        }
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        self.offsets.account(bytes);
        Some(())
    }
}

pub(crate) struct Ports {
    pub original: In<Self, RatioTiles>,
    pub seed: In<Self, PatternSeedTiles>,
    pub tiles: Out<Self, RatioTiles>,
    ratio: Out<Self, LuminanceRatio>,
    mask: Out<Self, ScalarField>,
    params: UniformSlot<Self, Params>,
    masks: Slot<Self, f32>,
    permutation: Option<Permutation>,
}

struct Permutation {
    counts: Slot<Ports, u32>,
    offsets: TableSlot<Ports, u32>,
}

pub(crate) struct Output {
    pub(super) tiles: Option<Image<RatioTiles>>,
    ratio: Option<Image<LuminanceRatio>>,
    mask: Option<Image<ScalarField>>,
}

impl Returned for Output {
    fn visit(self, mut f: impl FnMut(Product)) {
        self.tiles.visit(&mut f);
        self.ratio.visit(&mut f);
        self.mask.visit(f);
    }
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Output;

    fn node_label(&self) -> &'static str {
        "submit reference pattern conditioning"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let atlas = self.geometry.atlas_extent();
        b.require_extent(atlas);
        let image = Fixed(self.geometry.output_extent());
        let tiles = b.output("detail.ratio-tiles", RatioTiles, Fixed(atlas));
        let ratio = b.output(Self::RATIO, LuminanceRatio, image);
        let mask = b.output(Self::MASK, ScalarField, image);
        let permutation = (b.needed(&tiles) || b.needed(&ratio)).then(|| {
            // A projected ratio still needs the whole tile destination.
            b.always_written(&tiles);
            let [w, h, count, _] = self.params().shape;
            Permutation {
                counts: b.plane(
                    "Ordered pattern line prefixes",
                    Unspecified,
                    Fixed([w + h, count]),
                ),
                offsets: b.table_slot("Deterministic pattern offsets", self.offsets.len()),
            }
        });
        // Each projection uploads its own stitching parameters.
        for needed in [b.needed(&ratio), b.needed(&mask)] {
            if needed {
                b.charge(uploaded_bytes::<Parameters>(1));
            }
        }
        Ports {
            original: b.input(RatioTiles, Global, Whole),
            seed: b.input(PatternSeedTiles, Global, Whole),
            tiles,
            ratio,
            mask,
            params: b.uniform(),
            masks: b.plane("Native pattern selection", Unspecified, Inherited),
            permutation,
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Output> {
        let original = ctx.read(ports.original);
        let settings = self.params();
        let params = &ctx.upload_uniform(ports.params, &settings)?;
        let mut masks = ctx.acquire(ports.masks)?;
        shader::Mask {
            original: original.binding(),
            edges: ctx.read(ports.seed).binding(),
            params,
            masks: masks.write(),
        }
        .dispatch(ctx);

        let keep_tiles = ctx.needed(&ports.tiles);
        let tiles = if let Some(work) = ports.permutation {
            let [w, h, count, _] = settings.shape;
            let mut counts = ctx.acquire(work.counts)?;
            shader::LineCounts {
                params,
                masks: masks.read(),
                counts: counts.write(),
            }
            .dispatch_over(ctx.gpu, [w.max(h), count]);
            shader::LinePrefix {
                params,
                counts: counts.write(),
            }
            .dispatch_over(ctx.gpu, [count, 1]);
            let offsets = ctx.upload_declared(work.offsets, &self.offsets)?;
            let mut output = ctx.output(ports.tiles)?;
            ctx.gpu
                .copy(original.buffer(), output.write(), original.buffer().size());
            shader::Horizontal {
                params,
                masks: masks.read(),
                counts: counts.read(),
                offsets: offsets.binding(),
                permuted: output.binding(),
            }
            .dispatch_over(ctx.gpu, [h * count, 1]);
            shader::Vertical {
                params,
                masks: masks.read(),
                counts: counts.read(),
                offsets: offsets.binding(),
                permuted: output.binding(),
            }
            .dispatch_over(ctx.gpu, [w * count, 1]);
            shader::Blend {
                original: original.binding(),
                params,
                permuted: output.binding(),
            }
            .dispatch(ctx);
            Some(output)
        } else {
            None
        };

        let mask = if ctx.needed(&ports.mask) {
            let mut image = ctx.output(ports.mask)?;
            reconstruction::project_into(ctx, masks.read(), self.geometry, 1, image.binding())?;
            Some(image)
        } else {
            None
        };
        drop(masks);
        let ratio = if let Some(tiles) = &tiles {
            reconstruction::project_requested(ctx, ports.ratio, tiles, self.geometry)?
        } else {
            None
        };
        Ok(Output {
            tiles: tiles.filter(|_| keep_tiles),
            ratio,
            mask,
        })
    }
}
