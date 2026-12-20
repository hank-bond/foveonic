//! Edits linear Hue, Saturation and Lightness and picks subject ranges from the same cleaned color guide.

use crate::gpu::shader::finish::{color_editor, color_editor_pick};
use crate::{
    color_space::{ColorSpace, TiffColorSpace},
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard,
    },
    graph::{
        contract::{Builder, Image, In, InitialContents, Linear, Out, PreparedNode, Rewrite, Run},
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
        if !(-1. ..=1.).contains(&self.hue)
            || !super::perceptual_grade::Controls::SATURATION_RANGE.contains(&self.saturation)
            || !(-1. ..=1.).contains(&self.lightness)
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

pub(crate) struct Ports {
    image: Main,
    pub guide: In<Self, Linear>,
}

enum Main {
    Pass(Rewrite<Ports, Linear>),
    Edit(In<Ports, Linear>, Out<Ports, Linear>),
}

impl Ports {
    pub(crate) fn image(&self) -> &In<Self, Linear> {
        match &self.image {
            Main::Pass(pair) => pair.input(),
            Main::Edit(input, _) => input,
        }
    }

    pub(crate) fn output(&self) -> &Out<Self, Linear> {
        match &self.image {
            Main::Pass(pair) => pair.output(),
            Main::Edit(_, output) => output,
        }
    }
}

impl PreparedNode for Prepared {
    type Ports = Ports;
    type Output = Image<Linear>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(3);

    fn node_label(&self) -> &'static str {
        "submit linear Color Editor"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let rgb = Linear(self.space);
        let name = "color-editor.rgb";
        let image = if self.passes_through() {
            Main::Pass(b.rewrite(name, rgb, Inherited, Pointwise, Whole))
        } else {
            Main::Edit(
                b.input(rgb, Pointwise, Whole),
                b.output(name, rgb, Inherited),
            )
        };
        let halo = Halo {
            radius: self.guide_radius(),
            alignment: 1,
        };
        Ports {
            image,
            guide: b.input(rgb, halo, Whole),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let (image, output) = match ports.image {
            Main::Pass(pair) => return ctx.forward(pair),
            Main::Edit(image, output) => (ctx.read(image), output),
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
        let plane = |ctx: &Run<Ports>, label| {
            if chromatic != 0 {
                ctx.scratch_plane::<[f32; 4]>(label, InitialContents::Zeroed)
                    .map(|s| s.flatten())
            } else {
                ctx.scratch_plane::<[f32; 2]>(label, InitialContents::Zeroed)
                    .map(|s| s.flatten())
            }
        };
        let mut map = plane(ctx, color_editor::COLOR_EDITOR_MAP.label())?;
        shader::ColorEditorMap {
            src: guide.binding(),
            p: &ctx.uniform(&params)?,
            dst: map.write(),
        }
        .dispatch(ctx);
        let mut horizontal = plane(ctx, color_editor::COLOR_EDITOR_FILTER.label())?;
        // The shared smoothing function reads the adjustment map through both slots.
        shader::ColorEditorFilter {
            src: map.read(),
            p: &ctx.uniform(&params)?,
            dst: horizontal.write(),
            aux: map.read(),
        }
        .dispatch(ctx);
        drop(map);
        let mut output = ctx.zeroed(output, color_editor::COLOR_EDITOR_APPLY.label())?;
        shader::ColorEditorApply {
            src: image.binding(),
            p: &ctx.uniform(&params)?,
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

/// Full photographic samples remain on the GPU.
pub(crate) fn pick(gpu: &Context, guide: &ReadGuard, params: PickParams) -> Result<Sample> {
    let uniform = gpu.uniform(&params)?;
    let mut output = gpu.storage("Color Range pick", size_of::<Sample>() as u64)?;
    let mut trace = gpu.trace(false, 1);
    gpu.dispatch(
        color_editor_pick::COLOR_EDITOR_PICK,
        &mut [
            (0, Read(guide)),
            (1, Read(&uniform)),
            (2, Write(output.write())),
        ],
        [1, 1],
        &mut trace,
    );
    gpu.finish_capture_trace(&trace)?;
    let bytes = gpu.readback(&output)?;
    Ok(*bytemuck::from_bytes::<Sample>(&bytes))
}
