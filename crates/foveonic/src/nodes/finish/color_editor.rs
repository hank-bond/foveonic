//! Edits linear Hue, Saturation and Lightness and picks subject ranges from the same cleaned color guide.

use crate::gpu::shader::finish::color_editor;
use crate::{
    color_space::{ColorSpace, TiffColorSpace},
    gpu::Context,
    graph::{
        contract::{
            Builder, Image, In, InitialContents::Zeroed, Linear, PreparedNode, Run, Scratch, Slot,
            Transform, UniformSlot,
        },
        SupportRule::{Halo, Pointwise},
        Window::Whole,
    },
    recipe::NodeParameters,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::color_editor);
}

/// One selected color range. Zero leaves its hue, saturation and lightness unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Adjustment {
    pub hue: f32,
    pub saturation: f32,
    pub lightness: f32,
}
impl Adjustment {
    pub(crate) fn validate(self) -> Result<()> {
        if !Controls::HUE_LIGHTNESS_RANGE.contains(&self.hue)
            || !super::perceptual_grade::Controls::SATURATION_RANGE.contains(&self.saturation)
            || !Controls::HUE_LIGHTNESS_RANGE.contains(&self.lightness)
        {
            return Err(
                "Color Range requires Hue/Lightness in -1..1 and Saturation in -1..2".into(),
            );
        }
        Ok(())
    }
}

/// Red, Orange, Yellow, Green, Cyan, Blue, Purple and Magenta, plus all colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Controls {
    pub bands: [Adjustment; 8],
    pub master: Adjustment,
    pub advanced: super::advanced_color::Controls,
}
impl Controls {
    pub const HUE_LIGHTNESS_RANGE: std::ops::RangeInclusive<f32> = -1. ..=1.;
    pub const LABELS: [&'static str; 9] = [
        "Red",
        "Orange",
        "Yellow",
        "Green",
        "Cyan",
        "Blue",
        "Purple",
        "Magenta",
        "All colors",
    ];
    /// Set Lightness independently in the eight displayed color ranges.
    pub fn from_lightness(values: [f32; 8]) -> Self {
        Self {
            bands: values.map(|lightness| Adjustment {
                lightness,
                ..Default::default()
            }),
            ..Default::default()
        }
    }
    pub fn chromatic_active(self) -> bool {
        self.advanced.chromatic_active() || self.basic_chromatic_active()
    }
    fn basic_chromatic_active(self) -> bool {
        self.bands
            .into_iter()
            .chain([self.master])
            .any(|v| v.hue != 0. || v.saturation != 0.)
    }
    pub fn is_active(self, monochrome: bool) -> bool {
        self.advanced.is_active(monochrome) || self.basic_active(monochrome)
    }
    pub fn basic_active(self, monochrome: bool) -> bool {
        self.bands
            .into_iter()
            .chain([self.master])
            .any(|v| v.lightness != 0.)
            || (!monochrome && self.basic_chromatic_active())
    }
    pub(crate) fn validate(self) -> Result<()> {
        self.advanced.validate()?;
        for adjustment in self.bands.into_iter().chain([self.master]) {
            adjustment.validate()?;
        }
        Ok(())
    }
}
/// Native-pixel support of the separable color-adjustment filter.
const NATIVE_RADIUS: u32 = 8;
/// How far around its pixel a pick averages: the 3x3 neighbourhood of
/// color_editor_pick.wgsl.
pub(crate) const PICK_REACH: u32 = 1;

/// The clean guide's bilateral radius at a working scale.
fn guide_radius_at(scale: f32) -> u32 {
    (NATIVE_RADIUS as f32 * scale).ceil().max(1.) as u32
}

#[cfg(test)]
#[path = "color_editor_test.rs"]
mod tests;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    /// Dispatch dimensions, filter radius and reserved.
    shape: [u32; 4],
    /// Guide code white, chromatic-map flag, main RGB code white and reserved.
    values: [f32; 4],
    bands: [[f32; 4]; 8],
    master: [f32; 4],
    luma: [f32; 4],
    guide_matrix: [[f32; 4]; 3],
    to_srgb: [[f32; 4]; 3],
    from_srgb: [[f32; 4]; 3],
    /// Shared gamut protection flag and linear code white.
    protection: [f32; 4],
}

#[derive(Clone, Copy, NodeParameters)]
pub(crate) struct Prepared {
    space: ColorSpace,
    /// Guide radius and chromatic-map flag.
    filter: [u32; 2],
    guide_white: f32,
    bands: [[f32; 4]; 8],
    master: [f32; 4],
    guide_matrix: [[f32; 4]; 3],
    protection: [f32; 4],
}

impl Prepared {
    /// The clean guide's bilateral radius, horizontal then vertical.
    pub(crate) fn guide_radius(&self) -> u32 {
        self.filter[0]
    }
    pub(crate) fn new(
        controls: Controls,
        space: ColorSpace,
        white: f32,
        guide_white: f32,
        scale: f32,
        monochrome: bool,
    ) -> Self {
        let pack = |v: Adjustment| {
            [
                if monochrome { 0. } else { v.hue },
                if monochrome { 0. } else { v.saturation },
                v.lightness,
                0.,
            ]
        };
        Self {
            space,
            filter: [
                guide_radius_at(scale),
                u32::from(!monochrome && controls.basic_chromatic_active()),
            ],
            guide_white,
            bands: controls.bands.map(pack),
            master: pack(controls.master),
            guide_matrix: guide_matrix(space),
            protection: [1., white, 0., 0.],
        }
    }
    pub(crate) fn with_clipping_protection(mut self, prevent: bool) -> Self {
        self.protection[0] = u32::from(prevent) as f32;
        self
    }
    pub(crate) fn passes_through(&self) -> bool {
        self.bands == [[0.; 4]; 8] && self.master == [0.; 4]
    }
}

pub(super) fn guide_matrix(space: ColorSpace) -> [[f32; 4]; 3] {
    // D50 colorants of the researched linear reference working profile.
    // The profile's Adobe name alone does not identify these exact colorants.
    const REFERENCE_COLORANTS: [f64; 9] = [
        42294., 11865., 9030., 21808., 40115., 3611., 1982., 4520., 47557.,
    ];
    const ICC_FIXED_SCALE: f64 = (1_u32 << 16) as f64;
    let inverse = crate::color_space::inverse(REFERENCE_COLORANTS.map(|v| v / ICC_FIXED_SCALE));
    let source = TiffColorSpace::from(space).to_xyz();
    std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            if c < 3 {
                (0..3)
                    .map(|k| inverse[r * 3 + k] * source[k * 3 + c])
                    .sum::<f64>() as f32
            } else {
                0.
            }
        })
    })
}

enum AdjustmentMap {
    Lightness(Slot<Ports, [f32; 2]>),
    Chromatic(Slot<Ports, [f32; 4]>),
}

impl AdjustmentMap {
    fn declare(b: &mut Builder<Ports>, label: &'static str, chromatic: bool) -> Self {
        if chromatic {
            Self::Chromatic(b.plane(label, Zeroed, Inherited))
        } else {
            Self::Lightness(b.plane(label, Zeroed, Inherited))
        }
    }

    fn acquire(self, ctx: &Run<Ports>) -> Result<Scratch<f32>> {
        Ok(match self {
            Self::Lightness(slot) => ctx.acquire(slot)?.flatten(),
            Self::Chromatic(slot) => ctx.acquire(slot)?.flatten(),
        })
    }
}

struct Work {
    params: UniformSlot<Ports, Params>,
    maps: [AdjustmentMap; 2],
}

pub(crate) struct Ports {
    work: Option<Work>,
    pub image: Transform<Self, Linear>,
    pub guide: In<Self, Linear>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Linear>;

    fn node_label(&self) -> &'static str {
        "submit linear Color Editor"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let rgb = Linear(self.space);
        let halo = Halo {
            radius: self.guide_radius(),
            alignment: 1,
        };
        let pass = self.passes_through();
        Ports {
            work: (!pass).then(|| Work {
                params: b.uniform(),
                maps: [
                    color_editor::COLOR_EDITOR_MAP.label(),
                    color_editor::COLOR_EDITOR_FILTER.label(),
                ]
                .map(|label| AdjustmentMap::declare(b, label, self.filter[1] != 0)),
            }),
            image: b.transform("color-editor.rgb", rgb, Inherited, Pointwise, Whole, pass),
            guide: b.input(rgb, halo, Whole),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let (image, output) = match ports.image {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => (ctx.read(input), output),
        };
        let guide = ctx.read(ports.guide);
        let [w, h] = ctx.extent;
        let [radius, chromatic] = self.filter;
        let params = Params {
            shape: [w, h, radius, 0],
            values: [self.guide_white, chromatic as f32, self.protection[1], 0.],
            bands: self.bands,
            master: self.master,
            luma: super::photographic::luminance(self.space),
            guide_matrix: self.guide_matrix,
            to_srgb: TiffColorSpace::Srgb.transform(self.space),
            from_srgb: TiffColorSpace::from(self.space).transform(ColorSpace::Srgb),
            protection: self.protection,
        };
        let work = ports.work.ok_or("missing color adjustment maps")?;
        let p = &ctx.upload_uniform(work.params, &params)?;
        let [map, horizontal] = work.maps;
        let mut map = map.acquire(ctx)?;
        shader::ColorEditorMap {
            src: guide.binding(),
            p,
            dst: map.write(),
        }
        .dispatch(ctx);
        let mut horizontal = horizontal.acquire(ctx)?;
        // The shared smoothing function reads the adjustment map through both slots.
        shader::ColorEditorFilter {
            src: map.read(),
            p,
            dst: horizontal.write(),
            aux: map.read(),
        }
        .dispatch(ctx);
        drop(map);
        let mut output = ctx.zeroed(output, color_editor::COLOR_EDITOR_APPLY.label())?;
        shader::ColorEditorApply {
            src: image.binding(),
            p,
            dst: output.binding(),
            aux: horizontal.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

/// Picking has its own uniform contract, separate from photographic adjustments.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct PickParams {
    shape: [u32; 4],
    crop: [u32; 4],
    guide_matrix: [[f32; 4]; 3],
    normalization: [f32; 4],
}
impl PickParams {
    pub fn new(
        extent: [u32; 2],
        space: ColorSpace,
        white: f32,
        pixel: [u32; 2],
        crop: [u32; 4],
    ) -> Self {
        Self {
            shape: [extent[0], extent[1], pixel[0], pixel[1]],
            crop,
            guide_matrix: guide_matrix(space),
            normalization: [white, 0., 0., 0.],
        }
    }
}

/// Small GPU selection record shared by Basic gestures and Advanced picking.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Sample {
    pub weights: [f32; 8],
    /// Hue in degrees, relative saturation and selection confidence.
    pub color: [f32; 4],
}
impl From<[f32; 8]> for Sample {
    fn from(weights: [f32; 8]) -> Self {
        Self {
            weights,
            ..Default::default()
        }
    }
}

mod picker {
    use super::PickParams;
    crate::gpu::bindings!(finish::color_editor_pick);
}
/// Full photographic samples remain on the GPU.
pub(crate) fn pick(
    gpu: &Context,
    guide: crate::graph::contract::ReadBinding<'_, f32>,
    params: PickParams,
) -> Result<Sample> {
    use crate::graph::contract::Uniform;
    let uniform = Uniform::new(gpu, &params)?;
    let mut output = Scratch::plane(
        gpu,
        "Color Range pick",
        Zeroed,
        [size_of::<Sample>() as u32 / 4, 1],
    )?;
    picker::ColorEditorPick {
        src: guide,
        p: &uniform,
        dst: output.write(),
    }
    .dispatch_groups(gpu, [1, 1]);
    let bytes = gpu.readback(output.buffer())?;
    Ok(*bytemuck::from_bytes::<Sample>(&bytes))
}
