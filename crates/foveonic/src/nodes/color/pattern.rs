//! Prepares repeatable pattern-correction geometry without moving photo work to the CPU.

//!
//! Adapted with owner permission from Foveonic noise.rs and filtering/pattern.rs
//! at e47af35. Photographic detection, ordering, and swaps execute on GPU.
use super::reconstruction;
use crate::gpu::shader::color::pattern as shader;
use crate::gpu::Binding::{Read, Write};
#[cfg(test)]
#[path = "pattern_test.rs"]
mod tests;

use crate::{
    graph::{
        contract::{
            Builder, Image, In, LuminanceRatio, NodeIdentity, Out, PatternSeedTiles, PreparedNode,
            Product, RatioTiles, Returned, Run, ScalarField,
        },
        SupportRule::Global,
        Window::Whole,
    },
    noise::{Parameters, RecipeStage},
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Fixed;

mod layout {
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
    type Ports = Ports;
    type Output = Output;

    fn node_label(&self) -> &'static str {
        "submit reference pattern conditioning"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let image = Fixed(self.geometry.output_extent());
        Ports {
            original: b.input(RatioTiles, Global, Whole),
            seed: b.input(PatternSeedTiles, Global, Whole),
            tiles: b.output(
                "detail.ratio-tiles",
                RatioTiles,
                Fixed(self.geometry.atlas_extent()),
            ),
            ratio: b.output(Self::RATIO, LuminanceRatio, image),
            mask: b.output(Self::MASK, ScalarField, image),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Output> {
        let gpu = ctx.gpu;
        let input = ctx.read(ports.original).buffer();
        let seed = ctx.read(ports.seed);
        let keep = ctx.needed(&ports.tiles);
        let want_ratio = keep || ctx.needed(&ports.ratio);
        let want_mask = ctx.needed(&ports.mask);
        let params = self.params();
        let [w, h, tiles, _] = params.shape;
        if ctx.extent != self.geometry.atlas_extent() || seed.extent() != ctx.extent {
            return Err("pattern input does not match the tile grid".into());
        }
        let bytes = self.geometry.atlas_pixels() * 4;
        let (tiles, mask_tiles) = {
            let mut masks = gpu.storage("Native pattern selection", bytes)?;
            let uniform = gpu.uniform(&params)?;
            let groups = ctx.extent.map(|n| n.div_ceil(8));
            let mut trace = gpu.trace(ctx.profile.mode.gpu(), 7);
            gpu.dispatch(
                shader::MASK,
                &mut [
                    (0, Read(input)),
                    (1, Read(seed.buffer())),
                    (2, Read(&uniform)),
                    (3, Write(masks.write())),
                ],
                groups,
                &mut trace,
            );
            let ratio = if want_ratio {
                let mut counts = gpu.storage(
                    "Ordered pattern line prefixes",
                    u64::from(w + h) * u64::from(tiles) * 4,
                )?;
                let offsets = gpu.upload("Deterministic pattern offsets", &self.offsets)?;
                let mut permuted = gpu.storage("Owned pattern permutation", bytes)?;
                gpu.dispatch(
                    shader::LINE_COUNTS,
                    &mut [
                        (2, Read(&uniform)),
                        (3, Read(&masks)),
                        (4, Write(counts.write())),
                    ],
                    [w.max(h).div_ceil(64), tiles],
                    &mut trace,
                );
                gpu.dispatch(
                    shader::LINE_PREFIX,
                    &mut [(2, Read(&uniform)), (4, Write(counts.write()))],
                    [tiles, 1],
                    &mut trace,
                );
                gpu.copy(input, permuted.write(), bytes);
                for (kernel, lines) in [(shader::HORIZONTAL, h), (shader::VERTICAL, w)] {
                    gpu.dispatch(
                        kernel,
                        &mut [
                            (2, Read(&uniform)),
                            (3, Read(&masks)),
                            (4, Read(&counts)),
                            (6, Read(&offsets)),
                            (7, Write(permuted.write())),
                        ],
                        [(lines * tiles).div_ceil(64), 1],
                        &mut trace,
                    );
                }
                let mut output = ctx.output(ports.tiles)?;
                gpu.dispatch(
                    shader::BLEND,
                    &mut [
                        (0, Read(input)),
                        (2, Read(&uniform)),
                        (7, Read(&permuted)),
                        (8, Write(output.write())),
                    ],
                    groups,
                    &mut trace,
                );
                Some(output)
            } else {
                None
            };
            let mask = if want_mask {
                let mut output = gpu.storage("Projected binary pattern mask", bytes)?;
                gpu.dispatch(
                    shader::MASK_IMAGE,
                    &mut [
                        (2, Read(&uniform)),
                        (3, Read(&masks)),
                        (8, Write(output.write())),
                    ],
                    groups,
                    &mut trace,
                );
                Some(output)
            } else {
                None
            };
            gpu.finish_trace(&trace, ctx.profile)?;
            (ratio, mask)
        };
        let ratio = if let Some(tiles) = &tiles {
            reconstruction::project_requested(ctx, ports.ratio, tiles, self.geometry)?
        } else {
            None
        };
        let mask = if let Some(mask) = mask_tiles {
            let mut image = ctx.output(ports.mask)?;
            reconstruction::project_into(gpu, &mask, self.geometry, 1, image.write(), ctx.profile)?;
            Some(image)
        } else {
            None
        };
        Ok(Output {
            tiles: tiles.filter(|_| keep),
            ratio,
            mask,
        })
    }
}
