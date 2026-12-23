//! Shapes gamut-relative colorfulness with saturation, saturation contrast and three overlapping tonal bands.

use crate::{
    color_space::{ColorSpace, TiffColorSpace},
    graph::{
        contract::{Builder, Image, In, Kind, Linear, Out, PreparedNode, Run, ScalarField},
        SupportRule::Pointwise,
        Window::Keeps,
    },
    recipe::NodeParameters,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::perceptual_grade);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Band {
    pub saturation: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Controls {
    pub saturation: f32,
    pub contrast: f32,
    pub bands: [Band; 3],
}
impl Controls {
    /// Stored processing amounts retain their established strength and recipe meaning.
    pub const SATURATION_RANGE: std::ops::RangeInclusive<f32> = -1. ..=2.;
    pub const SATURATION_CONTROL_RANGE: std::ops::RangeInclusive<f32> = -1. ..=1.;
    /// Balanced control coordinates preserve negative amounts and halve positive amounts.
    pub fn saturation_to_control(amount: f32) -> f32 {
        if amount > 0. {
            amount * 0.5
        } else {
            amount
        }
    }
    pub fn saturation_from_control(control: f32) -> f32 {
        if control > 0. {
            control * 2.
        } else {
            control
        }
    }
    pub fn chromatic_active(self) -> bool {
        self.saturation != 0.
            || self.contrast != 0.
            || self.bands.iter().any(|b| b.saturation != 0.)
    }
    pub fn is_active(self, mono: bool) -> bool {
        !mono && self.chromatic_active()
    }
    pub(crate) fn validate(self) -> Result<()> {
        if std::iter::once(self.saturation)
            .chain(self.bands.map(|b| b.saturation))
            .any(|v| !Self::SATURATION_RANGE.contains(&v))
            || !(-1. ..=1.).contains(&self.contrast)
        {
            return Err("invalid perceptual grading controls".into());
        }
        Ok(())
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    /// Dimensions, optional scalar mask (one-based band), and chroma bypass.
    shape: [u32; 4],
    /// Linear code white, log2 middle-gray pivot, saturation contrast, saturation.
    values: [f32; 4],
    bands: [[f32; 4]; 3],
    luma: [f32; 4],
    to_srgb: [[f32; 4]; 3],
    from_srgb: [[f32; 4]; 3],
    /// Shared gamut protection flag and linear code white.
    protection: [f32; 4],
}

#[derive(Clone, Copy, NodeParameters)]
struct Weights {
    space: ColorSpace,
    white: f32,
    pivot: f32,
}

#[derive(NodeParameters)]
pub(crate) struct Prepared {
    weights: Weights,
    saturation: f32,
    contrast: f32,
    bands: [f32; 3],
    protect: f32,
}

impl Prepared {
    pub(crate) fn new(space: ColorSpace, white: f32, pivot: f32, c: Controls, mono: bool) -> Self {
        let c = if mono { Controls::default() } else { c };
        Self {
            weights: Weights {
                space,
                white,
                pivot,
            },
            saturation: c.saturation,
            contrast: c.contrast,
            bands: c.bands.map(|b| b.saturation),
            protect: 1.,
        }
    }

    pub(crate) fn with_clipping_protection(mut self, prevent: bool) -> Self {
        self.protect = u32::from(prevent) as f32;
        self
    }

    pub(crate) fn masks(&self) -> [Mask; 3] {
        std::array::from_fn(|band| Mask {
            weights: self.weights,
            band,
        })
    }
}

pub(crate) struct Mask {
    weights: Weights,
    band: usize,
}

impl Mask {
    pub(crate) fn name(&self) -> &'static str {
        [
            "perceptual.shadows",
            "perceptual.midtones",
            "perceptual.highlights",
        ][self.band]
    }
}

impl NodeParameters for Mask {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        self.weights.visit(visitor);
        visitor.scalar(&(self.band as u32));
    }
}

pub(crate) struct Ports<T> {
    params: crate::graph::contract::UniformSlot<Self, Params>,
    pub input: In<Self, Linear>,
    pub output: Out<Self, T>,
}

const LABEL: &str = "submit perceptual grading";

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports<Linear>;
    type Output = Image<Linear>;

    fn node_label(&self) -> &'static str {
        LABEL
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        let rgb = Linear(self.weights.space);
        Ports {
            params: b.uniform(),
            input: b.input(rgb, Pointwise, Keeps),
            output: b.output("perceptual.rgb", rgb, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let space = self.weights.space;
        let bypass = self.saturation == 0. && self.contrast == 0. && self.bands == [0.; 3];
        let mut params = self.weights.params(ctx.extent);
        params.shape[3] = u32::from(bypass);
        params.values[2] = self.contrast;
        params.values[3] = self.saturation;
        params.bands = self.bands.map(|amount| [0., amount, 0., 0.]);
        params.to_srgb = TiffColorSpace::Srgb.transform(space);
        params.from_srgb = TiffColorSpace::from(space).transform(ColorSpace::Srgb);
        params.protection = [self.protect, self.weights.white, 0., 0.];
        dispatch(ctx, ports, &params)
    }
}

impl PreparedNode for Mask {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports<ScalarField>;
    type Output = Image<ScalarField>;

    fn node_label(&self) -> &'static str {
        LABEL
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        Ports {
            params: b.uniform(),
            input: b.input(Linear(self.weights.space), Pointwise, Keeps),
            output: b.output(self.name(), ScalarField, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let mut params = self.weights.params(ctx.extent);
        params.shape[2] = self.band as u32 + 1;
        dispatch(ctx, ports, &params)
    }
}

impl Weights {
    fn params(self, [w, h]: [u32; 2]) -> Params {
        Params {
            shape: [w, h, 0, 0],
            values: [self.white, self.pivot, 0., 0.],
            luma: super::photographic::luminance(self.space),
            ..bytemuck::Zeroable::zeroed()
        }
    }
}

fn dispatch<T: Kind<Element = f32>>(
    ctx: &mut Run<Ports<T>>,
    ports: Ports<T>,
    params: &Params,
) -> Result<Image<T>> {
    let input = ctx.read(ports.input);
    let mut output = ctx.output(ports.output)?;
    shader::PerceptualGrade {
        src: input.binding(),
        p: &ctx.upload_uniform(ports.params, params)?,
        dst: output.binding(),
    }
    .dispatch(ctx);
    Ok(output)
}

#[cfg(test)]
#[path = "perceptual_grade_test.rs"]
mod tests;
