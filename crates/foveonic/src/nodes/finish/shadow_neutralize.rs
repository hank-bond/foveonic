//! Selectively reduces green and magenta chroma in dark, nearly neutral regions on GPU.

use crate::{
    color_space::{ColorSpace, TiffColorSpace},
    graph::{
        contract::{
            Builder, Image, In, InitialContents::Zeroed, Linear, Out, PreparedNode, Run,
            ShadowColorGuide, Slot, UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::{NodeParameters, ParameterVisitor},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::shadow_neutralize);
}

const NATIVE_RADIUS: u32 = 8;

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    foveonic_derive::ControlInputs,
)]
#[control_prefix("/noise/neutralize_shadows")]
#[serde(default)]
pub struct Controls {
    #[control]
    pub strength: f32,
    /// Upper shadow boundary in stops below nominal linear white.
    #[control]
    pub shadow_ev: f32,
    /// Regional Oklab chroma divided by lightness. Lower values protect more colors.
    #[control]
    pub color_tolerance: f32,
    /// Angular tolerance around the green/magenta axis, in degrees.
    #[control]
    pub hue_width: f32,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            strength: 0.,
            shadow_ev: -4.,
            color_tolerance: 0.25,
            hue_width: 35.,
        }
    }
}
impl Controls {
    pub const STRENGTH_RANGE: std::ops::RangeInclusive<f32> = 0. ..=1.;
    pub const SHADOW_EV_RANGE: std::ops::RangeInclusive<f32> = -10. ..=-1.;
    pub const COLOR_TOLERANCE_RANGE: std::ops::RangeInclusive<f32> = 0.05..=1.;
    pub const HUE_WIDTH_RANGE: std::ops::RangeInclusive<f32> = 10. ..=75.;
    pub fn is_neutral(self) -> bool {
        self.strength == 0.
    }
    pub fn validate(self) -> Result<()> {
        for (value, range) in [
            (self.strength, Self::STRENGTH_RANGE),
            (self.shadow_ev, Self::SHADOW_EV_RANGE),
            (self.color_tolerance, Self::COLOR_TOLERANCE_RANGE),
            (self.hue_width, Self::HUE_WIDTH_RANGE),
        ] {
            if !value.is_finite() || !range.contains(&value) {
                return Err("invalid Neutralize shadows control".into());
            }
        }
        Ok(())
    }

    pub(crate) fn prepare(self, space: ColorSpace, scale: f32) -> Option<Prepared> {
        if self.is_neutral() {
            return None;
        }
        let radius = (NATIVE_RADIUS as f32 * scale)
            .ceil()
            .clamp(1., NATIVE_RADIUS as f32) as u32;
        Some(Prepared {
            guide: Guide {
                space,
                radius,
                to_srgb: TiffColorSpace::Srgb.transform(space),
            },
            selectivity: [
                self.strength,
                self.shadow_ev.exp2(),
                self.color_tolerance,
                self.hue_width.to_radians().tan(),
            ],
            from_srgb: TiffColorSpace::from(space).transform(ColorSpace::Srgb),
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    geometry: [u32; 4],
    selectivity: [f32; 4],
    to_srgb: [[f32; 4]; 3],
    from_srgb: [[f32; 4]; 3],
}

#[derive(Clone, Copy)]
pub(crate) struct Guide {
    space: ColorSpace,
    radius: u32,
    to_srgb: [[f32; 4]; 3],
}

impl NodeParameters for Guide {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.radius);
        visitor.scalar(&self.to_srgb);
    }
}

pub(crate) struct GuidePorts {
    guide: Slot<Self, [f32; 4]>,
    horizontal: Slot<Self, [f32; 4]>,
    first: UniformSlot<Self, Params>,
    second: UniformSlot<Self, Params>,
    pub input: In<Self, Linear>,
    pub output: Out<Self, ShadowColorGuide>,
}

impl PreparedNode for Guide {
    const DECLARES_SCRATCH: bool = true;
    fn node_label(&self) -> &'static str {
        "prepare regional shadow color"
    }
    type Ports = GuidePorts;
    type Output = Image<ShadowColorGuide>;

    fn describe_ports(&self, b: &mut Builder<GuidePorts>) -> GuidePorts {
        GuidePorts {
            guide: b.plane("Shadow color", Zeroed, Inherited),
            horizontal: b.plane("Horizontal shadow color", Zeroed, Inherited),
            first: b.uniform(),
            second: b.uniform(),
            input: b.input(
                Linear(self.space),
                SupportRule::Halo {
                    radius: self.radius,
                    alignment: 1,
                },
                Window::Whole,
            ),
            output: b.output("shadow-neutralize.guide", ShadowColorGuide, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<GuidePorts>, ports: GuidePorts) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let [w, h] = ctx.extent;
        let params = |axis| Params {
            geometry: [w, h, self.radius, axis],
            selectivity: [0.; 4],
            to_srgb: self.to_srgb,
            from_srgb: [[0.; 4]; 3],
        };
        let first = ctx.upload_uniform(ports.first, &params(0))?;
        let mut guide = ctx.acquire(ports.guide)?.flatten();
        shader::Analyze {
            input_pixels: input.binding(),
            p: &first,
            output_pixels: guide.write(),
        }
        .dispatch(ctx);
        let mut horizontal = ctx.acquire(ports.horizontal)?.flatten();
        shader::RegionalFilter {
            input_pixels: guide.read(),
            p: &first,
            output_pixels: horizontal.write(),
            guide_pixels: guide.read(),
        }
        .dispatch(ctx);
        let mut output = ctx.output(ports.output)?;
        shader::RegionalFilter {
            input_pixels: horizontal.read(),
            p: &ctx.upload_uniform(ports.second, &params(1))?,
            output_pixels: output.binding(),
            guide_pixels: guide.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

pub(crate) struct Prepared {
    guide: Guide,
    selectivity: [f32; 4],
    from_srgb: [[f32; 4]; 3],
}

impl Prepared {
    pub(crate) fn guide(&self) -> Guide {
        self.guide
    }

    fn params(&self, [w, h]: [u32; 2]) -> Params {
        Params {
            geometry: [w, h, self.guide.radius, 0],
            selectivity: self.selectivity,
            to_srgb: self.guide.to_srgb,
            from_srgb: self.from_srgb,
        }
    }
}

impl NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.params([0; 2]));
    }
}

pub(crate) struct Ports {
    params: UniformSlot<Self, Params>,
    pub rgb: In<Self, Linear>,
    pub guide: In<Self, ShadowColorGuide>,
    pub output: Out<Self, Linear>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    fn node_label(&self) -> &'static str {
        "neutralize green and magenta shadows"
    }
    type Ports = Ports;
    type Output = Image<Linear>;

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let rgb = Linear(self.guide.space);
        Ports {
            params: b.uniform(),
            rgb: b.input(rgb, SupportRule::Pointwise, Window::Whole),
            guide: b.input(ShadowColorGuide, SupportRule::Pointwise, Window::Whole),
            output: b.output("shadow-neutralize.rgb", rgb, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.rgb);
        let guide = ctx.read(ports.guide);
        let mut output = ctx.output(ports.output)?;
        shader::Neutralize {
            input_pixels: input.binding(),
            p: &ctx.upload_uniform(ports.params, &self.params(ctx.extent))?,
            output_pixels: output.binding(),
            guide_pixels: guide.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "shadow_neutralize_test.rs"]
mod tests;
