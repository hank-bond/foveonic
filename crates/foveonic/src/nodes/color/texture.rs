//! Restores independently cleaned brightness and chroma in sensor tiles before color conversion.

mod shader {
    use super::{Parameters as NoiseParams, Uniforms as TextureControls};
    crate::gpu::bindings!(color::texture);
}

use crate::{
    color_space::{ColorSpace, TiffColorSpace},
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
    area: [u32; 4],
    rgb_y: [f32; 4],
    neutral_y: [f32; 4],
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
                area: color.active,
                rgb_y: color.rgb_y,
                neutral_y: color.neutral_y,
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
        Builder, ConditionedTiles, FilteredTiles, Image, In, InitialContents::Unspecified,
        LuminanceRatio, NodeIdentity, Out, PreparedNode, RatioTiles, Run, Scratch, Slot,
        UniformSlot,
    },
    SupportRule::Global,
    Window::Whole,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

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
    work: Option<Restoration>,
}

struct Restoration {
    params: UniformSlot<Ports, Parameters>,
    controls: UniformSlot<Ports, Uniforms>,
    pyramid: Option<Pyramid>,
    change: Option<Slot<Ports, f32>>,
}

struct Pyramid {
    fine: Slot<Ports, f32>,
    horizontal: Slot<Ports, f32>,
    steps: Vec<Blur>,
}

struct Blur {
    step: f32,
    axes: [UniformSlot<Ports, Uniforms>; 2],
    start_coarse: Option<Slot<Ports, f32>>,
}

impl PreparedNode for Restore {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = (Option<Image<FilteredTiles>>, Option<Image<LuminanceRatio>>);
    fn node_label(&self) -> &'static str {
        "submit texture restoration"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let tiles = self.params.atlas_extent();
        b.require_extent(tiles);
        let layers = b.output("texture.layers-tiles", FilteredTiles, Fixed(tiles));
        let change = b.output(
            CHANGE_NAME,
            LuminanceRatio,
            Fixed(self.params.output_extent()),
        );
        let inspect = b.needed(&change);
        let restore = b.needed(&layers) && !self.prepared.returns_raw_layers();
        let work = (inspect || restore).then(|| {
            let steps = &self.prepared.uniforms.steps[..self.prepared.blur_step_count];
            Restoration {
                params: b.uniform(),
                controls: b.uniform(),
                pyramid: (!steps.is_empty()).then(|| Pyramid {
                    fine: b.plane("Texture luminance residual", Unspecified, Inherited),
                    horizontal: b.plane("Texture horizontal blur", Unspecified, Inherited),
                    steps: steps
                        .iter()
                        .enumerate()
                        .map(|(index, &step)| Blur {
                            step,
                            axes: [b.uniform(), b.uniform()],
                            start_coarse: (index == FINE_BOUNDARY_STEP + 1)
                                .then(|| b.plane("Texture coarse blur", Unspecified, Inherited)),
                        })
                        .collect(),
                }),
                change: inspect.then(|| {
                    b.charge(crate::render::allocation::uploaded_bytes::<Parameters>(1));
                    b.plane("Texture luminance change", Unspecified, Inherited)
                }),
            }
        });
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
            layers,
            change,
            work,
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let raw = ctx.read(ports.raw);
        let input_values = raw.binding();
        let need_layers = ctx.needed(&ports.layers);
        if !need_layers && !ctx.needed(&ports.change) {
            return Err("no texture output requested".into());
        }
        let Some(work) = ports.work else {
            return Ok((Some(ctx.publish(ports.layers, raw.buffer().clone())?), None));
        };
        let params = &ctx.upload_uniform(work.params, &self.params)?;
        let controls = &ctx.upload_uniform(work.controls, &self.prepared.uniforms)?;
        // Inactive branches still need valid shader bindings.
        let base = ports.base.map_or(input_values, |p| ctx.read(p).binding());
        let ratios = ports.ratio.map_or(input_values, |p| ctx.read(p).binding());
        let (fine, coarse) = if let Some(pyramid) = work.pyramid {
            let mut fine = ctx.acquire(pyramid.fine)?;
            shader::Extract {
                input_values,
                params,
                output_values: fine.write(),
                base,
                ratios,
                controls,
            }
            .dispatch(ctx);
            let mut horizontal = ctx.acquire(pyramid.horizontal)?;
            let mut coarse = None;
            for blur in pyramid.steps {
                let [x, y] = blur.axes;
                let settings = |axis| Uniforms {
                    steps: [blur.step, axis, 0., 0.],
                    ..self.prepared.uniforms
                };
                shader::Blur {
                    input_values: coarse.as_ref().unwrap_or(&fine).read(),
                    params,
                    output_values: horizontal.write(),
                    controls: &ctx.upload_uniform(x, &settings(0.))?,
                }
                .dispatch(ctx);
                if let Some(slot) = blur.start_coarse {
                    coarse = Some(ctx.acquire(slot)?);
                }
                shader::Blur {
                    input_values: horizontal.read(),
                    params,
                    output_values: coarse.as_mut().unwrap_or(&mut fine).write(),
                    controls: &ctx.upload_uniform(y, &settings(1.))?,
                }
                .dispatch(ctx);
            }
            (Some(fine), coarse)
        } else {
            (None, None)
        };
        let fine_low = fine.as_ref().map_or(ratios, Scratch::read);
        let coarse_low = coarse.as_ref().map_or(fine_low, Scratch::read);
        let layers_result = if !need_layers {
            None
        } else if self.prepared.returns_raw_layers() {
            Some(ctx.publish(ports.layers, raw.buffer().clone())?)
        } else {
            let mut layers = ctx.output(ports.layers)?;
            shader::MixTexture {
                input_values,
                params,
                output_values: layers.binding(),
                base,
                ratios,
                fine_low,
                coarse_low,
                controls,
            }
            .dispatch(ctx);
            Some(layers)
        };
        let change_result = if let Some(slot) = work.change {
            let mut change = ctx.acquire(slot)?;
            shader::InspectTexture {
                input_values,
                params,
                output_values: change.write(),
                base,
                ratios,
                fine_low,
                coarse_low,
                controls,
            }
            .dispatch(ctx);
            let mut output = ctx.output(ports.change)?;
            super::reconstruction::project_into(
                ctx,
                change.read(),
                self.params,
                1,
                output.binding(),
            )?;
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
#[cfg(test)]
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
