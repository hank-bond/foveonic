//! Restores independently cleaned brightness and chroma in sensor tiles before color conversion.

use crate::gpu::shader::color::texture as shader;
use crate::{
    color_space::{ColorSpace, TiffColorSpace},
    gpu::Binding::{Read, Write},
    noise::{Controls, Parameters},
    recipe::Key,
    source::Result,
};

// Two binomial steps define the fine/coarse boundary. Two more separate
// broad shading, which is always restored. Size controls can double the
// native 30-pixel support, staying inside the existing 64-pixel tile context.
pub(crate) const NATIVE_STEPS: [u32; 4] = [1, 2, 4, 8];
pub(crate) const FINE_BOUNDARY_STEP: usize = 1;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    // Fine, coarse, luminance cleanup, chromatic cleanup.
    strength: [f32; 4],
    steps: [f32; 4],
    color: Color,
}
/// Sensor coordinates for neutral restored grain and true linear RGB luminance.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Color {
    active: [u32; 4],
    rgb_y: [f32; 4],
    neutral_y: [f32; 4],
}
impl Color {
    pub(crate) fn new(matrix: [[f32; 4]; 3], space: ColorSpace, active: [u32; 4]) -> Result<Self> {
        let display = TiffColorSpace::Srgb.transform(space);
        let combined: [[f32; 3]; 3] = std::array::from_fn(|r| {
            std::array::from_fn(|c| (0..3).map(|k| display[r][k] * matrix[k][c]).sum())
        });
        let rgb_y = std::array::from_fn(|c| {
            if c == 3 {
                0.
            } else {
                (0..3)
                    .map(|r| [0.2126, 0.7152, 0.0722][r] * combined[r][c])
                    .sum()
            }
        });
        let inverse =
            crate::color_space::inverse(std::array::from_fn(|i| f64::from(combined[i / 3][i % 3])));
        let mut neutral_y: [f32; 4] = std::array::from_fn(|c| {
            if c == 3 {
                0.
            } else {
                inverse[c * 3..c * 3 + 3].iter().sum::<f64>() as f32
            }
        });
        let y: f32 = (0..3).map(|c| neutral_y[c] * rgb_y[c]).sum();
        if active[0] >= active[2]
            || active[1] >= active[3]
            || !y.is_finite()
            || y <= 0.
            || rgb_y.iter().any(|v| !v.is_finite())
            || neutral_y[..3].iter().any(|v| !v.is_finite() || *v <= 0.)
        {
            return Err("invalid texture color coordinates".into());
        }
        neutral_y.iter_mut().for_each(|v| *v /= y);
        Ok(Self {
            active,
            rgb_y,
            neutral_y,
        })
    }
}
#[cfg(test)]
impl Default for Color {
    fn default() -> Self {
        Self::new(
            [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
            ColorSpace::Srgb,
            [0, 0, u32::MAX, u32::MAX],
        )
        .unwrap()
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Prepared {
    uniforms: Uniforms,
    blur_step_count: usize,
    identity: bool,
}
impl Prepared {
    /// The neutral spatial controls skip the pyramid. Uniforms are still
    /// allocated when the identity branch returns the input unchanged.
    pub(crate) fn allocation(
        self,
        params: Parameters,
        requested: Requested,
    ) -> Option<crate::render::allocation::GpuAllocation> {
        use crate::render::allocation::{image_bytes, uploaded_bytes, GpuAllocation};
        if self.blur_step_count != 0 || !requested.layers {
            return None;
        }
        let params_bytes = uploaded_bytes::<Parameters>(1)?;
        let uniforms = params_bytes.checked_add(uploaded_bytes::<Uniforms>(1)?)?;
        if self.returns_raw_layers() {
            let extent = super::reconstruction::checked_atlas_extent(params)?;
            // Input-size validation runs before the identity return in apply.
            image_bytes(extent, 3)?;
            if !requested.change {
                return GpuAllocation::new(0, uniforms);
            }
            // Inspection projects a one-channel atlas with a second params upload.
            return GpuAllocation::new(
                image_bytes(params.output_extent(), 1)?,
                uniforms
                    .checked_add(image_bytes(extent, 1)?)?
                    .checked_add(params_bytes)?,
            );
        }
        if requested.change {
            return None;
        }
        let extent = super::reconstruction::whole_atlas_extent(params)?;
        GpuAllocation::new(image_bytes(extent, 3)?, uniforms)
    }

    pub(crate) fn returns_raw_layers(self) -> bool {
        self.identity
    }
    pub(crate) fn needs_base(self) -> bool {
        !self.returns_raw_layers()
    }
    pub(crate) fn needs_ratio(self) -> bool {
        self.uniforms.strength[2] != 0.
    }
    pub(crate) fn new(controls: Controls, scale: f32, color: Color) -> Result<Self> {
        controls.validate()?;
        let effects = controls.merrill_effects();
        let detail = effects.texture.unwrap_or_default();
        if !scale.is_finite() || !(0. ..=1.).contains(&scale) || scale == 0. {
            return Err("invalid texture sampling scale".into());
        }
        Ok(Self {
            blur_step_count: match effects.texture {
                None => 0,
                // At unit Coarse Amount the broad blur cancels in the mix.
                Some(t) if t.coarse == 1. => FINE_BOUNDARY_STEP + 1,
                Some(_) => NATIVE_STEPS.len(),
            },
            identity: !effects.changes_layers(),
            uniforms: Uniforms {
                strength: effects.strength,
                color,
                steps: std::array::from_fn(|i| {
                    let size = if i <= FINE_BOUNDARY_STEP {
                        detail.fine_size
                    } else {
                        detail.coarse_size
                    };
                    // Fractional taps preserve support in native sensor pixels,
                    // including bands narrower than one working-grid cell.
                    NATIVE_STEPS[i] as f32 * scale * size
                }),
            },
        })
    }
    pub(crate) fn key(self) -> Key {
        Key::pod(&self.uniforms)
    }
}

use crate::graph::{
    contract::{
        Builder, ConditionedTiles, FilteredTiles, Image, In, LuminanceRatio, NodeIdentity, Out,
        PreparedNode, RatioTiles, Run,
    },
    SupportRule::Global,
    Window::Whole,
};
use foveonic_engine::Geometry::Fixed;

pub struct Restore {
    pub(crate) params: Parameters,
    pub(crate) prepared: Prepared,
}
const CHANGE_NAME: &str = "texture.change";
impl NodeIdentity for Restore {
    fn node_key(&self, output: &str) -> Key {
        let key = self
            .params
            .key(crate::noise::RecipeStage::Texture)
            .join(self.prepared.key());
        if output == CHANGE_NAME {
            key.with(&self.params.region)
        } else {
            key
        }
    }
    fn account_node(&self, _: &mut crate::recipe::RetainedBytes) -> Option<()> {
        Some(())
    }
}

pub(crate) struct Ports {
    pub raw: In<Self, ConditionedTiles>,
    pub base: Option<In<Self, FilteredTiles>>,
    pub ratio: Option<In<Self, RatioTiles>>,
    pub layers: Out<Self, FilteredTiles>,
    pub change: Out<Self, LuminanceRatio>,
}

impl PreparedNode for Restore {
    type Ports = Ports;
    type Output = (Option<Image<FilteredTiles>>, Option<Image<LuminanceRatio>>);
    fn node_label(&self) -> &'static str {
        "submit texture restoration"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let tiles = self.params.atlas_extent();
        b.require_extent(tiles);
        Ports {
            raw: b.input(ConditionedTiles, Global, Whole),
            base: self
                .prepared
                .needs_base()
                .then(|| b.input(FilteredTiles, Global, Whole)),
            ratio: self
                .prepared
                .needs_ratio()
                .then(|| b.input(RatioTiles, Global, Whole)),
            layers: b.output("texture.layers-tiles", FilteredTiles, Fixed(tiles)),
            change: b.output(
                CHANGE_NAME,
                LuminanceRatio,
                Fixed(self.params.output_extent()),
            ),
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let gpu = ctx.gpu;
        let params = self.params;
        let prepared = self.prepared;
        let bytes = params.atlas_pixels() * 4;
        let raw = ctx.read(ports.raw).buffer();
        let base = ports.base.map(|p| ctx.read(p).buffer());
        let ratio = ports.ratio.map(|p| ctx.read(p).buffer());
        let need_layers = ctx.needed(&ports.layers);
        let need_change = ctx.needed(&ports.change);
        // Inactive shader branches never read these bindings. Reuse an existing
        // allocation for their required binding slots rather than allocating dummies.
        let base = base.unwrap_or(raw);
        let ratio = ratio.unwrap_or(raw);
        if !need_layers && !need_change {
            return Err("no texture output requested".into());
        }
        let groups = [
            params.tile[0].div_ceil(8),
            (params.tile[1] * params.tile_count()).div_ceil(8),
        ];
        let uniform = gpu.uniform(&params)?;
        let controls = gpu.uniform(&prepared.uniforms)?;
        let steps = &prepared.uniforms.steps[..prepared.blur_step_count];
        let identity = prepared.returns_raw_layers();
        if identity && !need_change {
            return Ok((Some(ctx.publish(ports.layers, raw.clone())?), None));
        }
        let mut fine = ratio.clone();
        let mut coarse = ratio.clone();
        if !steps.is_empty() {
            let mut log = gpu.storage("Texture luminance residual", bytes)?;
            gpu.dispatch(
                shader::EXTRACT,
                &mut [
                    (0, Read(raw)),
                    (1, Read(&uniform)),
                    (2, Write(log.write())),
                    (3, Read(base)),
                    (4, Read(ratio)),
                    (7, Read(&controls)),
                ],
                groups,
            );
            let mut current = log;
            for (index, &step) in steps.iter().enumerate() {
                for axis in 0..2 {
                    let pass = gpu.uniform(&Uniforms {
                        steps: [step, axis as f32, 0., 0.],
                        ..prepared.uniforms
                    })?;
                    let mut output = gpu.storage("Texture binomial scale", bytes)?;
                    gpu.dispatch(
                        shader::BLUR,
                        &mut [
                            (0, Read(&current)),
                            (1, Read(&uniform)),
                            (2, Write(output.write())),
                            (7, Read(&pass)),
                        ],
                        groups,
                    );
                    current = output;
                }
                if index == FINE_BOUNDARY_STEP {
                    fine = current.clone();
                }
            }
            coarse = current;
        }
        let layers_result = if !need_layers {
            None
        } else if identity {
            Some(ctx.publish(ports.layers, raw.clone())?)
        } else {
            let mut layers = ctx.zeroed(ports.layers, "Restored sensor texture")?;
            gpu.dispatch(
                shader::MIX_TEXTURE,
                &mut [
                    (0, Read(raw)),
                    (1, Read(&uniform)),
                    (2, Write(layers.write())),
                    (3, Read(base)),
                    (4, Read(ratio)),
                    (5, Read(&fine)),
                    (6, Read(&coarse)),
                    (7, Read(&controls)),
                ],
                groups,
            );
            Some(layers)
        };
        let change_result = if need_change {
            let mut change = gpu.storage("Texture luminance change", bytes)?;
            gpu.dispatch(
                shader::INSPECT_TEXTURE,
                &mut [
                    (0, Read(raw)),
                    (1, Read(&uniform)),
                    (2, Write(change.write())),
                    (3, Read(base)),
                    (4, Read(ratio)),
                    (5, Read(&fine)),
                    (6, Read(&coarse)),
                    (7, Read(&controls)),
                ],
                groups,
            );
            let mut output = ctx.output(ports.change)?;
            super::reconstruction::project_into(gpu, &change, params, 1, output.write())?;
            Some(output)
        } else {
            None
        };
        Ok((layers_result, change_result))
    }
}

#[cfg(test)]
use crate::gpu::{Context, ReadGuard};
#[cfg(test)]
pub(crate) struct Inputs<'a> {
    pub raw: &'a ReadGuard,
    pub base: Option<&'a ReadGuard>,
    pub ratio: Option<&'a ReadGuard>,
}
#[derive(Default)]
pub(crate) struct Requested {
    pub layers: bool,
    pub change: bool,
}
#[cfg(test)]
pub(crate) struct Output {
    pub layers: Option<ReadGuard>,
    /// Multiplicative luminance maps. One is neutral, as for other ratio views.
    pub change: Option<ReadGuard>,
}

#[cfg(test)]
pub(crate) fn apply(
    gpu: &Context,
    inputs: Inputs<'_>,
    params: Parameters,
    prepared: Prepared,
    requested: Requested,
) -> Result<Output> {
    let node = Restore { params, prepared };
    let grid = params.atlas_extent();
    let mut buffers = vec![(inputs.raw, grid)];
    if prepared.needs_base() {
        buffers.push((inputs.base.ok_or("missing base")?, grid));
    }
    if prepared.needs_ratio() {
        buffers.push((inputs.ratio.ok_or("missing ratio")?, grid));
    }
    let ports = node.handles();
    let (layers, change) = crate::graph::contract::run_for_test_outputs(
        gpu.executor(),
        "Texture",
        &node,
        grid,
        &buffers,
        &|slot| {
            (slot == ports.layers.slot() && requested.layers)
                || (slot == ports.change.slot() && requested.change)
        },
        &mut Default::default(),
    )?;
    Ok(Output {
        layers: layers.map(|v| v.buffer().clone()),
        change: change.map(|v| v.buffer().clone()),
    })
}

#[cfg(test)]
#[path = "texture_test.rs"]
mod tests;
