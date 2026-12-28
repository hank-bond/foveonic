//! Shares viewport geometry between embedded previews and GPU images, with diagnostic mapping and manual filtering.

use crate::{display::ViewParams as Params, preferences::ZoomPreset};
use eframe::{
    egui,
    egui_wgpu::{self, CallbackResources, CallbackTrait},
    wgpu,
};
use foveonic::image::{ColorSpace, ImageTexture, Space};
use std::{collections::HashMap, sync::Arc};

/// The navigator's zoom readout reserves room for this many digits, enough for the 6400% zoom limit.
const ZOOM_READOUT_DIGITS: usize = 4;
/// Maximum deviation from a positive integer physical zoom still snapped to whole display pixels.
const INTEGER_ZOOM_TOLERANCE: f32 = 1e-4;

/// Round to the nearest integer physical pixel consistently across negative and positive coordinates.
fn snap_pixel(value: f32) -> f32 {
    (value + 0.5).floor()
}

/// Display-only side, component, and difference amplification. Zero gain shows the selected side normally.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mapping {
    pub channel: i32,
    pub input: bool,
    pub difference_gain: f32,
    pub signal_scale: f32,
    pub photographic: bool,
}
impl Mapping {
    pub fn normal(channel: i32) -> Self {
        Self {
            channel,
            input: false,
            difference_gain: 0.,
            signal_scale: 1.,
            photographic: false,
        }
    }
    fn apply(self, mut params: Params) -> Params {
        params.options[1] *= self.signal_scale;
        if self.difference_gain > 0. {
            params.options[1] *= 0.5 * self.difference_gain;
            params.options[2] = -3.;
        }
        params
    }
}

impl Params {
    fn filter_photo(&mut self, texture: [u32; 2], displayed: egui::Vec2, zoom: f32) {
        // Fade to the native view's bilinear sampling as zoom reaches 1:1.
        const FADE_WIDTH: f32 = 0.05;
        let strength = ((1. - zoom) / FADE_WIDTH).clamp(0., 1.);
        self.sampling = [
            texture[0] as f32 / displayed.x,
            texture[1] as f32 / displayed.y,
            strength,
            0.,
        ];
    }

    fn rotate(&mut self, degrees: f32, input: [u32; 2], output: [u32; 2]) {
        let (sn, cs) = degrees.to_radians().sin_cos();
        let input = input.map(|v| v as f32);
        let output = output.map(|v| v as f32);
        let a = cs * output[0] / input[0];
        let b = sn * output[1] / input[0];
        let c = -sn * output[0] / input[1];
        let d = cs * output[1] / input[1];
        self.rotation = [
            [a, b, 0.5 - (a + b) * 0.5, 0.],
            [c, d, 0.5 - (c + d) * 0.5, 0.],
        ];
    }
    fn new(
        canvas: egui::Rect,
        image: egui::Rect,
        space: Space,
        channel: i32,
        srgb_target: bool,
    ) -> Self {
        let origin = image.min - canvas.min;
        let sensor14 = matches!(
            space,
            Space::SensorRgb
                | Space::SensorBlue
                | Space::CorrectedSensorRgb
                | Space::CorrectedSensorBlue
        );
        let sensor = matches!(
            space,
            Space::SensorLayers
                | Space::CalibratedLayers
                | Space::SensorRgb
                | Space::CorrectedSensorRgb
        );
        Self {
            rotation: [[1., 0., 0., 0.], [0., 1., 0., 0.]],
            rect: [
                origin.x / canvas.width(),
                origin.y / canvas.height(),
                image.width() / canvas.width(),
                image.height() / canvas.height(),
            ],
            circle: [0.; 4],
            sampling: [0.; 4],
            primaries: foveonic::color_space::TiffColorSpace::Srgb.transform(match space {
                Space::LinearRgb(space) | Space::ToneMappedRgb(space) => space,
                _ => foveonic::image::ColorSpace::Srgb,
            }),
            color_transform: Default::default(),
            options: [
                if sensor && channel < 0 {
                    0.
                } else {
                    channel as f32
                },
                if sensor14 {
                    1. / 16383.
                } else if sensor || matches!(space, Space::LinearRgb(_) | Space::Monochrome) {
                    1. / 4095.
                } else if space == Space::UnsignedCodeRgb {
                    1. / 65535.
                } else if space == Space::LuminanceRatio {
                    0.5
                } else if space == Space::SignedDetail {
                    1. / 2000.
                } else {
                    1.
                },
                if space == Space::SignedDetail {
                    -2.
                } else if space.buffer_layout() == foveonic::image::Layout::Scalar32Float {
                    -1.
                } else {
                    match space {
                        Space::LinearRgb(space) | Space::ToneMappedRgb(space) => {
                            space as u32 as f32
                        }
                        _ => 0.,
                    }
                },
                f32::from(srgb_target),
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DrawSlot {
    Main(egui::Id),
    Detail(egui::Id),
    LoupeOverview(egui::Id),
    LoupeDetail(egui::Id),
}

struct Resources {
    pipeline: wgpu::RenderPipeline,
    navigator_pipeline: wgpu::RenderPipeline,
    color_transform: egui_wgpu::ColorTransform,
    layout: wgpu::BindGroupLayout,
    binds: HashMap<DrawSlot, wgpu::BindGroup>,
    frame: Option<u64>,
}

pub(crate) fn shader_source() -> String {
    format!(
        "{}\n{}",
        egui_wgpu::COLOR_TRANSFORM_SHADER,
        include_str!("view.wgsl")
    )
}

/// The color transform the viewport draws with.
pub(crate) fn color_transform(rs: &egui_wgpu::RenderState) -> egui_wgpu::ColorTransform {
    let renderer = rs.renderer.read();
    renderer
        .callback_resources
        .get::<Resources>()
        .unwrap()
        .color_transform
}

pub(crate) fn set_gamut(rs: &egui_wgpu::RenderState, gamut: crate::preferences::DisplayGamut) {
    let mut renderer = rs.renderer.write();
    let transform = gamut.transform();
    renderer.set_color_transform(transform);
    renderer
        .callback_resources
        .get_mut::<Resources>()
        .unwrap()
        .color_transform = transform;
}

/// UI-thread queue operations run in `queue_order`.
pub fn install(rs: &egui_wgpu::RenderState, queue_order: &crate::display::QueueOrder) {
    let device = &rs.device;
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Image view"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Image presentation"),
        source: wgpu::ShaderSource::Wgsl(shader_source().into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline_for = |format, linear_output| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Image presentation"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[
                        (
                            "EXTENDED_DISPLAY",
                            f64::from(u8::from(
                                crate::display::Target::for_format(format).extended(),
                            )),
                        ),
                        ("LINEAR_OUTPUT", f64::from(linear_output)),
                    ],
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let pipeline = pipeline_for(rs.target_format, false);
    let navigator_pipeline = pipeline_for(wgpu::TextureFormat::Rgba16Float, true);
    let mut renderer = rs.renderer.write();
    renderer.callback_resources.insert(Resources {
        pipeline,
        navigator_pipeline,
        color_transform: Default::default(),
        layout,
        binds: HashMap::new(),
        frame: None,
    });
    renderer.callback_resources.insert(queue_order.clone());
}

pub fn clear(rs: &egui_wgpu::RenderState) {
    rs.renderer
        .write()
        .callback_resources
        .get_mut::<Resources>()
        .unwrap()
        .binds
        .clear();
}

/// Reuse viewport display mapping for bounded navigator and photographic previews.
/// Callers own scheduling and choose whether diagnostic mapping is appropriate.
/// `gate` is the engine's: the navigator and preview threads submit on the
/// display device in its queue order.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_preview(
    rs: &egui_wgpu::RenderState,
    gate: &foveonic::priority::Gate,
    source: &wgpu::Texture,
    space: Space,
    target: &wgpu::Texture,
    mapping: Mapping,
    input: Option<&wgpu::Texture>,
    framing: Option<crate::framing::Presentation>,
) {
    let full = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));
    let mut params = mapping.apply(Params::new(full, full, space, mapping.channel, true));
    if let Some(view) = framing {
        params.rotate(view.angle(), view.native_extent, view.extent());
    }
    let commands = render_preview(rs, source, target, input, params);
    gate.outside_engine(|| rs.queue.submit(Some(commands)));
}

/// Browser textures already hold normalized linear sRGB, including out-of-gamut components.
pub(crate) fn rotate_linear_preview(
    rs: &egui_wgpu::RenderState,
    source: &wgpu::Texture,
    target: &wgpu::Texture,
    framing: crate::framing::Presentation,
) {
    let full = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));
    let mut params = Params::new(full, full, Space::ToneMappedRgb(ColorSpace::Srgb), -1, true);
    params.options[2] = -4.;
    params.rotate(framing.angle(), framing.native_extent, framing.extent());
    let commands = render_preview(rs, source, target, None, params);
    outside_engine(rs, || rs.queue.submit(Some(commands)));
}

/// Runs a UI-thread queue operation in the engine's queue order, kept with
/// the display device's shared resources.
pub(crate) fn outside_engine<T>(rs: &egui_wgpu::RenderState, operation: impl FnOnce() -> T) -> T {
    let queue_order = rs
        .renderer
        .read()
        .callback_resources
        .get::<crate::display::QueueOrder>()
        .cloned()
        .expect("the display device's queue order, stored at startup");
    queue_order.outside_engine(operation)
}

fn render_preview(
    rs: &egui_wgpu::RenderState,
    source: &wgpu::Texture,
    target: &wgpu::Texture,
    input: Option<&wgpu::Texture>,
    params: Params,
) -> wgpu::CommandBuffer {
    use wgpu::util::DeviceExt;
    let uniform = rs
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Display preview mapping"),
            contents: bytemuck::bytes_of(&params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
    let view = source.create_view(&Default::default());
    let input_view = input.unwrap_or(source).create_view(&Default::default());
    let target_view = target.create_view(&Default::default());
    let renderer = rs.renderer.write();
    let resources = renderer.callback_resources.get::<Resources>().unwrap();
    let bind = rs.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Display preview source"),
        layout: &resources.layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&input_view),
            },
        ],
    });
    let mut encoder = rs
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Small navigator presentation"),
        });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Small navigator presentation"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&resources.navigator_pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..6, 0..1);
    }
    encoder.finish()
}

/// Existing photographic textures carry their coverage in native image coordinates.
pub(crate) struct ImageLayer {
    pub texture: Arc<ImageTexture>,
    pub coverage: [u32; 4],
    pub identity: Option<crate::timing::ImageIdentity>,
}

#[derive(Clone, Copy)]
struct LayerView {
    origin: egui::Pos2,
    native_origin: egui::Vec2,
    points_per_pixel: egui::Vec2,
    clip: egui::Rect,
    circle: Option<egui::Rect>,
}
impl LayerView {
    fn rectangles(self, coverage: [u32; 4]) -> Option<(egui::Rect, egui::Rect)> {
        let tile = self.placement(coverage)?;
        // egui-wgpu rounds each callback viewport to physical pixels. Keep that
        // viewport independent of section bounds so replacement cannot shift it.
        tile.intersects(self.clip).then_some((self.clip, tile))
    }

    fn placement(self, coverage: [u32; 4]) -> Option<egui::Rect> {
        if coverage[0] >= coverage[2] || coverage[1] >= coverage[3] {
            return None;
        }
        let position = |x, y| {
            self.origin
                + (egui::vec2(x as f32, y as f32) - self.native_origin) * self.points_per_pixel
        };
        Some(egui::Rect::from_min_max(
            position(coverage[0], coverage[1]),
            position(coverage[2], coverage[3]),
        ))
    }
}

/// Physical-pixel placement of a callback layer so shader UVs, lens clipping and
/// display filtering match the rounded GPU viewport `egui-wgpu` rasterizes into
/// and integer zooms land on whole display pixels.
#[derive(Clone, Copy)]
struct RasterView {
    visible: egui::Rect,
    /// Shared grid anchor in logical points so an overview and its detail patch snap identically.
    anchor: egui::Pos2,
    points_per_pixel: egui::Vec2,
    native_offset: [f32; 2],
    native_extent: [u32; 2],
    circle: Option<egui::Rect>,
    /// Photographic texture extent when display filtering applies below 100%.
    photo_texture: Option<[u32; 2]>,
    snap: bool,
}

impl RasterView {
    fn physical_image(&self, pixels_per_point: f32) -> (egui::Pos2, egui::Vec2, f32) {
        let zoom = self.points_per_pixel * pixels_per_point;
        if self.snap && self.native_extent[0] > 0 && self.native_extent[1] > 0 {
            let scale = zoom.x.round();
            if scale >= 1.
                && (zoom.x - scale).abs() <= INTEGER_ZOOM_TOLERANCE
                && (zoom.y - scale).abs() <= INTEGER_ZOOM_TOLERANCE
            {
                let anchor = egui::pos2(
                    snap_pixel(self.anchor.x * pixels_per_point),
                    snap_pixel(self.anchor.y * pixels_per_point),
                );
                return (
                    anchor
                        + egui::vec2(self.native_offset[0] * scale, self.native_offset[1] * scale),
                    egui::vec2(
                        self.native_extent[0] as f32 * scale,
                        self.native_extent[1] as f32 * scale,
                    ),
                    scale,
                );
            }
        }
        (
            egui::pos2(
                self.anchor.x * pixels_per_point + self.native_offset[0] * zoom.x,
                self.anchor.y * pixels_per_point + self.native_offset[1] * zoom.y,
            ),
            egui::vec2(
                self.native_extent[0] as f32 * zoom.x,
                self.native_extent[1] as f32 * zoom.y,
            ),
            zoom.x,
        )
    }

    fn apply(&self, params: &mut Params, pixels_per_point: f32, screen_size_px: [u32; 2]) {
        let raster = egui::PaintCallbackInfo {
            viewport: self.visible,
            clip_rect: self.visible,
            pixels_per_point,
            screen_size_px,
        }
        .viewport_in_pixels();
        if raster.width_px <= 0 || raster.height_px <= 0 {
            return;
        }
        let vp_min = egui::pos2(raster.left_px as f32, raster.top_px as f32);
        let vp_size = egui::vec2(raster.width_px as f32, raster.height_px as f32);
        let (img_min, img_size, zoom) = self.physical_image(pixels_per_point);
        params.rect = [
            (img_min.x - vp_min.x) / vp_size.x,
            (img_min.y - vp_min.y) / vp_size.y,
            img_size.x / vp_size.x,
            img_size.y / vp_size.y,
        ];
        if let Some(texture) = self.photo_texture {
            params.filter_photo(texture, img_size, zoom);
        }
        if let Some(lens) = self.circle {
            let center = egui::pos2(
                lens.center().x * pixels_per_point,
                lens.center().y * pixels_per_point,
            );
            let radius = lens.size() * (0.5 * pixels_per_point);
            params.circle = [
                (center.x - vp_min.x) / vp_size.x,
                (center.y - vp_min.y) / vp_size.y,
                radius.x / vp_size.x,
                radius.y / vp_size.y,
            ];
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_raster_params(
    view: LayerView,
    coverage: [u32; 4],
    texture_extent: [u32; 2],
    space: Space,
    clip_rect: egui::Rect,
    framing: Option<crate::framing::Presentation>,
    mapping: Mapping,
    srgb_target: bool,
) -> Option<(egui::Rect, Params, RasterView)> {
    let (canvas, tile) = view.rectangles(coverage)?;
    let visible = canvas.intersect(clip_rect);
    if !visible.is_positive() {
        return None;
    }
    let mut params = Params::new(visible, tile, space, mapping.channel, srgb_target);
    if let Some(framing) = framing {
        params.rotate(framing.angle(), framing.native_extent, framing.extent());
    }
    let raster = RasterView {
        visible,
        anchor: view.origin,
        points_per_pixel: view.points_per_pixel,
        native_offset: [
            coverage[0] as f32 - view.native_origin.x,
            coverage[1] as f32 - view.native_origin.y,
        ],
        native_extent: [coverage[2] - coverage[0], coverage[3] - coverage[1]],
        circle: view.circle,
        photo_texture: (mapping.photographic && view.circle.is_none() && framing.is_none())
            .then_some(texture_extent),
        snap: framing.is_none(),
    };
    Some((visible, mapping.apply(params), raster))
}

#[allow(clippy::too_many_arguments)]
fn paint_layer(
    painter: &egui::Painter,
    key: DrawSlot,
    view: LayerView,
    layer: ImageLayer,
    input: Option<Arc<ImageTexture>>,
    framing: Option<crate::framing::Presentation>,
    mapping: Mapping,
    srgb_target: bool,
) {
    let description = layer.texture.description();
    let Some((visible, params, raster)) = build_raster_params(
        view,
        layer.coverage,
        description.extent,
        description.space,
        painter.clip_rect().intersect(painter.ctx().viewport_rect()),
        framing,
        mapping,
        srgb_target,
    ) else {
        return;
    };
    painter.add(egui_wgpu::Callback::new_paint_callback(
        visible,
        Draw {
            key,
            frame: painter.ctx().cumulative_pass_nr(),
            texture: layer.texture,
            input,
            params,
            raster,
            probe: crate::timing::DrawProbe::new(layer.identity),
        },
    ));
}

fn loupe_view(lens: egui::Rect, focus_native: [f32; 2], points_per_native_pixel: f32) -> LayerView {
    // Anchor at the nearest integer native pixel below focus so integer-zoom
    // snapping aligns overview and detail layers to one physical grid without
    // large-origin float cancellation near the far edges of the photograph.
    let base = egui::vec2(focus_native[0].floor(), focus_native[1].floor());
    LayerView {
        origin: lens.center()
            - (egui::vec2(focus_native[0], focus_native[1]) - base) * points_per_native_pixel,
        native_origin: base,
        points_per_pixel: egui::Vec2::splat(points_per_native_pixel),
        clip: lens,
        circle: Some(lens),
    }
}

/// The overview and latest detail share one transform and circular clip.
/// The background and rim surround the photographic layers.
#[allow(clippy::too_many_arguments)]
pub fn show_loupe(
    painter: &egui::Painter,
    photo: egui::Id,
    layers: [Option<ImageLayer>; 2],
    lens: egui::Rect,
    focus_native: [f32; 2],
    points_per_native_pixel: f32,
    mapping: Mapping,
    srgb_target: bool,
) {
    if !lens.is_positive()
        || !lens.min.is_finite()
        || !lens.max.is_finite()
        || !points_per_native_pixel.is_finite()
        || points_per_native_pixel <= 0.
        || focus_native.iter().any(|v| !v.is_finite())
    {
        return;
    }
    let radius = lens.width().min(lens.height()) * 0.5;
    painter.circle_filled(lens.center(), radius, egui::Color32::from_gray(18));
    let view = loupe_view(lens, focus_native, points_per_native_pixel);
    for (key, layer) in [DrawSlot::LoupeOverview(photo), DrawSlot::LoupeDetail(photo)]
        .into_iter()
        .zip(layers)
    {
        if let Some(layer) = layer {
            paint_layer(painter, key, view, layer, None, None, mapping, srgb_target);
        }
    }
    painter.circle_stroke(
        lens.center(),
        radius,
        egui::Stroke::new(2_f32, egui::Color32::BLACK),
    );
    painter.circle_stroke(
        lens.center(),
        (radius - 1.).max(0.),
        egui::Stroke::new(1_f32, egui::Color32::from_gray(135)),
    );
}

struct Draw {
    key: DrawSlot,
    frame: u64,
    texture: Arc<ImageTexture>,
    input: Option<Arc<ImageTexture>>,
    params: Params,
    raster: RasterView,
    probe: crate::timing::DrawProbe,
}
impl CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let _span = self.probe.prepare();
        use wgpu::util::DeviceExt;
        let r = resources.get_mut::<Resources>().unwrap();
        // Bind groups are rebuilt for every draw. Retire the previous egui pass's
        // slots so hidden comparison tiles do not keep their textures alive.
        if r.frame != Some(self.frame) {
            r.binds.clear();
            r.frame = Some(self.frame);
        }
        let mut params = self.params;
        self.raster
            .apply(&mut params, screen.pixels_per_point, screen.size_in_pixels);
        params.color_transform = r.color_transform;
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("View parameters"),
            contents: bytemuck::bytes_of(&params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let view = self.texture.texture().create_view(&Default::default());
        let input_view = self
            .input
            .as_ref()
            .unwrap_or(&self.texture)
            .texture()
            .create_view(&Default::default());
        r.binds.insert(
            self.key,
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &r.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&input_view),
                    },
                ],
            }),
        );
        self.probe.prepared();
        Vec::new()
    }
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let _span = self.probe.encode();
        let r = resources.get::<Resources>().unwrap();
        pass.set_pipeline(&r.pipeline);
        pass.set_bind_group(0, r.binds.get(&self.key).unwrap(), &[]);
        pass.draw(0..6, 0..1);
    }
}

/// Only the transform is carried by explicit Option-arrow navigation.
/// Widget responses, photo identity and tool state stay with their own viewport.
#[derive(Clone, Copy)]
pub struct ViewTransform {
    scale: Option<f32>,
    one_to_one: bool,
    center: Option<egui::Vec2>,
    pending_zoom: Option<f32>,
    pending_pan: egui::Vec2,
}

/// Group pans use UI-point displacement. Zoom anchors locate each displayed image region.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ViewChange {
    Pan(egui::Vec2),
    Zoom { factor: f32, anchor: egui::Vec2 },
    Fit,
    Snap { scale: f32, center: egui::Vec2 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRegion {
    pub top_left: [u32; 2],
    pub bottom_right: [u32; 2],
    pub extent: [u32; 2],
}
impl PixelRegion {
    /// `[left, top, right, bottom]` with an exclusive end.
    pub fn bounds(&self) -> [u32; 4] {
        [
            self.top_left[0],
            self.top_left[1],
            self.bottom_right[0] + 1,
            self.bottom_right[1] + 1,
        ]
    }
    /// The bounds in native image coordinates, given the native window this grid shows.
    pub fn native_bounds(&self, window: [u32; 4]) -> [u32; 4] {
        let [left, top, right, bottom] = self.bounds();
        [
            left + window[0],
            top + window[1],
            right + window[0],
            bottom + window[1],
        ]
    }
}

pub struct Viewport {
    id: egui::Id,
    /// None follows Fit. Some fixes the number of UI points per image pixel.
    scale: Option<f32>,
    pub pan: egui::Vec2,
    pub editing: bool,
    pub group_target: bool,
    pub framing: Option<crate::framing::Presentation>,
    response: Option<egui::Response>,
    pub one_to_one: bool,
    pub zoom_snap: ZoomPreset,
    last_canvas: Option<(egui::Vec2, [u32; 2])>,
    anchor_canvas: Option<(egui::Vec2, [u32; 2])>,
    /// The tile's size at its last paint. Layout, not view state: resets keep
    /// it, and a hidden photo keeps its scale.
    tile: Option<egui::Vec2>,
    last_image: Option<(egui::Rect, egui::Rect)>,
    /// Image-relative center carried until the next photograph's geometry arrives.
    pending_center: Option<egui::Vec2>,
    navigator_offset: egui::Vec2,
    pending_zoom: Option<f32>,
    /// UI-point displacement waiting for this photograph's first usable geometry.
    pending_pan: egui::Vec2,
    group_drag: bool,
    group_changes: Vec<ViewChange>,
    interacted: bool,
    main_click: PhotoDoubleClick,
    navigator_click: PhotoDoubleClick,
}

/// Egui counts clicks globally, so verify that the preceding click belonged to
/// this surface before interpreting the next click as a double click.
#[derive(Default)]
struct PhotoDoubleClick {
    last: Option<(f64, egui::Pos2)>,
    paired_press: bool,
}

#[derive(Clone, Default)]
struct ObservedClicks {
    pass: Option<u64>,
    last: Option<f64>,
    previous: Option<f64>,
}

impl PhotoDoubleClick {
    fn clicked(&mut self, response: &egui::Response, modified: bool, enabled: bool) -> bool {
        let options = response.ctx.options(|options| options.input_options);
        let (pressed, any_click, time, since_click, position) = response.ctx.input(|input| {
            (
                input.pointer.primary_pressed(),
                input.pointer.any_click(),
                input.time,
                input.pointer.time_since_last_click(),
                input.pointer.interact_pos(),
            )
        });
        let pass = response.ctx.cumulative_pass_nr();
        let prior_global = response.ctx.data_mut(|data| {
            let id = egui::Id::unique("photograph double click observation");
            let mut observed = data.get_temp::<ObservedClicks>(id).unwrap_or_default();
            if any_click && observed.pass != Some(pass) {
                observed.pass = Some(pass);
                observed.previous = observed.last;
                observed.last = Some(time);
            }
            let prior = if any_click {
                observed.previous
            } else {
                observed.last
            };
            data.insert_temp(id, observed);
            prior
        });
        if !enabled {
            self.last = None;
            self.paired_press = false;
            return false;
        }
        if pressed && (response.is_pointer_button_down_on() || response.clicked()) {
            self.paired_press =
                self.last
                    .zip(position)
                    .is_some_and(|((last_time, last_pos), pos)| {
                        let elapsed = time - last_time;
                        // Matching the observed global click rejects an intervening
                        // click on another widget, including coalesced input.
                        !modified
                            && elapsed >= 0.
                            && elapsed < options.max_double_click_delay
                            && prior_global == Some(last_time)
                            && (any_click || elapsed as f32 == since_click)
                            && last_pos.distance(pos) <= options.max_click_dist
                    });
        }
        if response.clicked() {
            let paired = std::mem::take(&mut self.paired_press)
                && !modified
                && self.last.is_some_and(|(last, _)| {
                    time >= last && time - last < options.max_double_click_delay
                });
            self.last = if paired || modified {
                None
            } else {
                position.map(|pos| (time, pos))
            };
            paired
        } else {
            false
        }
    }
}
impl Default for Viewport {
    fn default() -> Self {
        Self {
            id: egui::Id::unique("empty photograph viewport"),
            scale: None,
            pan: egui::Vec2::ZERO,
            editing: false,
            group_target: false,
            framing: None,
            response: None,
            one_to_one: false,
            zoom_snap: ZoomPreset::default(),
            last_canvas: None,
            anchor_canvas: None,
            tile: None,
            last_image: None,
            pending_center: None,
            navigator_offset: egui::Vec2::ZERO,
            pending_zoom: None,
            pending_pan: egui::Vec2::ZERO,
            group_drag: false,
            group_changes: Vec::new(),
            interacted: false,
            main_click: PhotoDoubleClick::default(),
            navigator_click: PhotoDoubleClick::default(),
        }
    }
}
impl Viewport {
    pub fn id(&self) -> egui::Id {
        self.id
    }
    pub fn response(&self) -> Option<egui::Response> {
        self.response.clone()
    }
    pub fn take_interacted(&mut self) -> bool {
        std::mem::take(&mut self.interacted)
    }

    pub fn show_empty(&mut self, ui: &mut egui::Ui) {
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
        self.response = Some(ui.interact(rect, self.id, egui::Sense::click_and_drag()));
        self.last_image = None;
        self.last_canvas = None;
        if rect.width() > 0. && rect.height() > 0. {
            self.tile = Some(rect.size());
        }
    }
    pub fn for_photo(path: &std::path::Path) -> Self {
        Self {
            id: egui::Id::unique(("photograph viewport", path)),
            ..Default::default()
        }
    }

    pub fn transform(&self) -> ViewTransform {
        let center = self.pending_center.or_else(|| {
            self.last_canvas.map(|(size, extent)| {
                let scale = self.scale.unwrap_or_else(|| Self::fit_scale(size, extent));
                egui::vec2(0.5, 0.5)
                    - self.pan / (egui::vec2(extent[0] as f32, extent[1] as f32) * scale)
            })
        });
        ViewTransform {
            scale: self.scale,
            one_to_one: self.one_to_one,
            center,
            pending_zoom: self.pending_zoom,
            pending_pan: self.pending_pan,
        }
    }

    pub fn set_transform(&mut self, transform: ViewTransform) {
        self.reset();
        self.scale = transform.scale;
        self.one_to_one = transform.one_to_one;
        self.pending_center = transform.center;
        self.pending_zoom = transform.pending_zoom;
        self.pending_pan = transform.pending_pan;
    }

    pub fn reset(&mut self) {
        self.pending_zoom = None;
        self.pending_pan = egui::Vec2::ZERO;
        self.scale = None;
        self.pan = egui::Vec2::ZERO;
        self.one_to_one = false;
        self.last_canvas = None;
        self.anchor_canvas = None;
        self.last_image = None;
        self.response = None;
        self.pending_center = None;
        self.navigator_offset = egui::Vec2::ZERO;
    }

    /// Retain zoom and image-relative center while discarding old layout bounds.
    pub fn detach_layout(&mut self) {
        // Hidden peers use their last displayed geometry for group viewing.
        // Keep it separate from active bounds used by native-detail requests.
        self.anchor_canvas = self.last_canvas.or(self.anchor_canvas);
        if let Some((size, extent)) = self.last_canvas {
            let scale = self.scale.unwrap_or_else(|| Self::fit_scale(size, extent));
            let image_size = egui::vec2(extent[0] as f32, extent[1] as f32) * scale;
            self.pending_center = Some(egui::vec2(0.5, 0.5) - self.pan / image_size);
        }
        self.last_canvas = None;
        self.last_image = None;
        self.response = None;
        self.navigator_offset = egui::Vec2::ZERO;
    }
    /// Shift on an existing blue group reserves the image click for viewing.
    pub(crate) fn selection_eligible(&self, selecting: bool) -> bool {
        selecting
            && !(self.group_target
                && self
                    .response
                    .as_ref()
                    .is_some_and(|response| response.ctx.input(|input| input.modifiers.shift)))
    }

    pub(crate) fn take_group_changes(&mut self) -> Vec<ViewChange> {
        std::mem::take(&mut self.group_changes)
    }

    /// Apply relative intent to this photograph's own magnification and center.
    pub(crate) fn apply_view_change(&mut self, change: ViewChange, pixels_per_point: f32) {
        let mut center = self.transform().center.unwrap_or(egui::vec2(0.5, 0.5));
        let old_scale = if self.one_to_one {
            Some(1. / pixels_per_point)
        } else {
            self.scale.or_else(|| {
                self.last_canvas
                    .or(self.anchor_canvas)
                    .map(|(size, extent)| Self::fit_scale(size, extent))
            })
        };
        match change {
            ViewChange::Fit => {
                let canvas = self.last_canvas;
                let anchor_canvas = self.anchor_canvas;
                self.reset();
                self.last_canvas = canvas;
                self.anchor_canvas = anchor_canvas;
                return;
            }
            ViewChange::Snap {
                scale,
                center: next,
            } => {
                self.scale = Some(scale);
                self.pending_zoom = None;
                self.pending_pan = egui::Vec2::ZERO;
                center = next;
            }
            ViewChange::Pan(delta) => {
                if let (Some(scale), Some((_, extent))) =
                    (old_scale, self.last_canvas.or(self.anchor_canvas))
                {
                    center -= delta / (egui::vec2(extent[0] as f32, extent[1] as f32) * scale);
                } else {
                    self.pending_pan += delta;
                }
                self.scale = old_scale;
                if old_scale.is_none() {
                    self.pending_zoom.get_or_insert(1.);
                }
            }
            ViewChange::Zoom { factor, anchor } => {
                let anchor = if let Some((size, extent)) = self.last_canvas.or(self.anchor_canvas) {
                    let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                    let scale = old_scale.unwrap_or_else(|| Self::fit_scale(size, extent));
                    let image_size = egui::vec2(extent[0] as f32, extent[1] as f32) * scale;
                    let image = egui::Rect::from_center_size(
                        canvas.center() + (egui::vec2(0.5, 0.5) - center) * image_size,
                        image_size,
                    );
                    let visible = canvas.intersect(image);
                    let region = if visible.is_positive() {
                        visible
                    } else {
                        canvas
                    };
                    (region.min + anchor * region.size() - image.min) / image_size
                } else {
                    // A never-drawn Fit photograph exposes its whole image.
                    anchor
                };
                let effective = if let Some(old) = old_scale {
                    let next =
                        (old * factor).clamp(0.05 / pixels_per_point, 64. / pixels_per_point);
                    self.scale = Some(next);
                    next / old
                } else {
                    // A never-drawn Fit view has no physical scale yet.
                    self.pending_zoom = Some(self.pending_zoom.unwrap_or(1.) * factor);
                    factor
                };
                center = anchor + (center - anchor) / effective;
            }
        }
        self.one_to_one = false;
        self.pending_center = Some(center);
        if let Some((size, extent)) = self.last_canvas {
            if size.x > 0. && size.y > 0. {
                let scale = self.scale.unwrap_or_else(|| Self::fit_scale(size, extent));
                self.pan = (egui::vec2(0.5, 0.5) - center)
                    * egui::vec2(extent[0] as f32, extent[1] as f32)
                    * scale;
                self.pending_center = None;
            }
        }
    }

    fn fit_scale(size: egui::Vec2, extent: [u32; 2]) -> f32 {
        (size.x / extent[0] as f32).min(size.y / extent[1] as f32)
    }

    /// Zoom around the image currently at the canvas centre, leaving Fit mode.
    pub fn zoom_by(&mut self, factor: f32) {
        if let Some((size, extent)) = self.last_canvas {
            let scale = self.scale.unwrap_or_else(|| Self::fit_scale(size, extent));
            self.set_scale_at(scale * factor, egui::Vec2::ZERO);
        }
    }

    /// Set UI points per image pixel, preserving the image point at an offset from canvas centre.
    fn set_scale_at(&mut self, next: f32, anchor: egui::Vec2) {
        if let Some((size, extent)) = self.last_canvas {
            let old = self.scale.unwrap_or_else(|| Self::fit_scale(size, extent));
            if old > 0. {
                self.pan = anchor - (anchor - self.pan) * (next / old);
            }
            self.scale = Some(next);
            self.one_to_one = false;
        }
    }

    fn toggle_fit_snap(&mut self, pixels_per_point: f32, anchor: egui::Vec2) {
        if self.scale.is_none() && !self.one_to_one {
            self.set_scale_at(self.zoom_snap.multiple() / pixels_per_point, anchor);
        } else {
            let canvas = self.last_canvas;
            self.reset();
            self.last_canvas = canvas;
        }
    }

    /// Display pixels per image pixel if this view were fitted.
    pub fn tile_size(&self) -> Option<[f32; 2]> {
        self.tile.map(|size| [size.x, size.y])
    }

    pub fn explicit_zoom(&self) -> bool {
        self.scale.is_some() || self.one_to_one
    }

    pub fn zoom_percent(&self, pixels_per_point: f32) -> Option<f32> {
        if self.one_to_one {
            return Some(100.);
        }
        let scale = if let Some(scale) = self.scale {
            scale
        } else {
            let (size, extent) = self.last_canvas?;
            Self::fit_scale(size, extent)
        };
        Some(scale * pixels_per_point * 100.)
    }

    fn navigator_zoom_controls(&mut self, ui: &mut egui::Ui) {
        let pixels_per_point = ui.ctx().pixels_per_point();
        crate::widgets::horizontally_centered_control_row(ui, "navigator zoom", |ui| {
            ui.label("Zoom");
            // A fixed slot keeps the buttons still as the percentage changes.
            // Right alignment keeps the percent sign beside the buttons.
            let slot = egui::WidgetText::from(format!("{}%", "0".repeat(ZOOM_READOUT_DIGITS)))
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Body,
                )
                .size()
                .x;
            let value = self
                .zoom_percent(pixels_per_point)
                .map(|percent| format!("{percent:.0}%"))
                .unwrap_or_else(|| "—".into());
            ui.allocate_ui_with_layout(
                egui::vec2(slot, ui.available_height()),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| ui.label(value),
            );
            for preset in ZoomPreset::ALL {
                let response = crate::help::attach(
                    crate::widgets::button(ui, preset.label(), false, egui::Vec2::ZERO),
                    &crate::help::navigator(ui.ctx().os()),
                );
                if response.clicked() {
                    if ui.input(|i| i.modifiers.command) {
                        self.zoom_snap = preset;
                    } else {
                        self.set_scale_at(preset.multiple() / pixels_per_point, egui::Vec2::ZERO);
                    }
                    ui.ctx().request_repaint();
                }
                if preset == self.zoom_snap {
                    let rect = response.rect;
                    let y = rect.bottom() - 2.;
                    ui.painter().line_segment(
                        [
                            egui::pos2(rect.left() + 5., y),
                            egui::pos2(rect.right() - 5., y),
                        ],
                        egui::Stroke::new(2_f32, ui.visuals().selection.stroke.color),
                    );
                }
            }
        });
    }

    fn reframe(&mut self, size: egui::Vec2, extent: [u32; 2], pixels_per_point: f32) {
        if size.x > 0. && size.y > 0. {
            if let Some(factor) = self.pending_zoom.take() {
                let fit = Self::fit_scale(size, extent);
                // Absolute limits become meaningful only when this Fit view has geometry.
                self.scale =
                    Some((fit * factor).clamp(0.05 / pixels_per_point, 64. / pixels_per_point));
            }
            if let Some(center) = self.pending_center.take() {
                let scale = self.scale.unwrap_or_else(|| Self::fit_scale(size, extent));
                let image_size = egui::vec2(extent[0] as f32, extent[1] as f32) * scale;
                self.pan = (egui::vec2(0.5, 0.5) - center) * image_size;
            }
            self.pan += std::mem::take(&mut self.pending_pan);
        }
        if let (Some(scale), Some((old_size, old_extent))) = (self.scale, self.last_canvas) {
            if size != old_size && extent == old_extent && size.x > 0. && size.y > 0. {
                let old_canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, old_size);
                let old_image = self.image_rect(old_canvas, extent);
                let display = egui::vec2(extent[0] as f32, extent[1] as f32) * scale;
                // Rounding to the information-bar coordinates would make the image jump
                // during resize. Keep the precise origin and center fully visible axes.
                for axis in 0..2 {
                    self.pan[axis] = if display[axis] <= size[axis] {
                        0.
                    } else {
                        old_image.min[axis].min(0.) + (display[axis] - size[axis]) * 0.5
                    };
                }
            }
        }
        if size.x > 0. && size.y > 0. {
            self.last_canvas = Some((size, extent));
            self.tile = Some(size);
        }
    }

    /// Allocate the same canvas and interaction geometry for JPEG and pipeline presentation.
    fn layout(&mut self, ui: &mut egui::Ui, extent: [u32; 2]) -> (egui::Rect, egui::Rect) {
        self.group_changes.clear();
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
        let response = ui.interact(rect, self.id, egui::Sense::click_and_drag());
        self.reframe(rect.size(), extent, ui.ctx().pixels_per_point());
        let fit = Self::fit_scale(rect.size(), extent);
        if self.one_to_one {
            self.set_scale_at(1. / ui.ctx().pixels_per_point(), egui::Vec2::ZERO);
        }
        self.response = Some(response.clone());
        let temporary_pan = ui.input(|i| i.key_down(egui::Key::Space));
        let pan = crate::photo_tools::selects_photos(ui.ctx()) || temporary_pan;
        let viewing = !crate::loupe_tool::active(ui.ctx()) || temporary_pan;
        let (pressed, released, shift) = ui.input(|input| {
            (
                input.pointer.primary_pressed(),
                input.pointer.primary_released(),
                input.modifiers.shift,
            )
        });
        let group = self.group_target && pan && viewing && shift;
        if pressed {
            self.group_drag = group && (response.is_pointer_button_down_on() || response.clicked());
        }
        if pan && (response.hovered() || response.dragged()) {
            ui.ctx().set_cursor_icon(if response.dragged() {
                egui::CursorIcon::Grabbing
            } else if temporary_pan {
                egui::CursorIcon::Grab
            } else {
                egui::CursorIcon::Default
            });
        }
        if response.dragged() && pan {
            self.scale.get_or_insert(fit);
            let delta = ui.input(|i| i.pointer.delta());
            if delta != egui::Vec2::ZERO {
                self.interacted = true;
            }
            self.pan += delta;
            if self.group_drag {
                self.group_changes.push(ViewChange::Pan(delta));
            }
        }
        let selection_click = ui.input(|input| {
            input.modifiers.alt
                || (input.modifiers.shift && !group)
                || input.modifiers.ctrl
                || input.modifiers.mac_cmd
                || input.modifiers.command
        });
        if self.main_click.clicked(
            &response,
            selection_click,
            (!self.editing || temporary_pan) && viewing,
        ) {
            let anchor = response
                .interact_pointer_pos()
                .map(|mouse| mouse - rect.center())
                .unwrap_or(egui::Vec2::ZERO);
            self.toggle_fit_snap(ui.ctx().pixels_per_point(), anchor);
            if self.group_drag {
                let change = self
                    .scale
                    .map_or(ViewChange::Fit, |scale| ViewChange::Snap {
                        scale,
                        center: self.transform().center.unwrap_or(egui::vec2(0.5, 0.5)),
                    });
                self.group_changes.push(change);
            }
        }
        if response.hovered() && viewing {
            let (scroll, pinch) = ui.input(|i| {
                (
                    if i.modifiers.shift && i.smooth_scroll_delta.y == 0. {
                        i.smooth_scroll_delta.x
                    } else {
                        i.smooth_scroll_delta.y
                    },
                    i.zoom_delta(),
                )
            });
            let factor = if pinch != 1. {
                pinch
            } else {
                (scroll * 0.005).exp()
            };
            if factor != 1. {
                self.interacted = true;
                let old = self.scale.unwrap_or(fit);
                let pixels_per_point = ui.ctx().pixels_per_point();
                let next = (old * factor).clamp(0.05 / pixels_per_point, 64. / pixels_per_point);
                let anchor = response
                    .hover_pos()
                    .map(|mouse| mouse - rect.center())
                    .unwrap_or(egui::Vec2::ZERO);
                let image = self.image_rect(rect, extent);
                let visible = rect.intersect(image);
                let region = if visible.is_positive() { visible } else { rect };
                let region_anchor = (rect.center() + anchor - region.min) / region.size();
                self.set_scale_at(next, anchor);
                if group {
                    self.group_changes.push(ViewChange::Zoom {
                        factor,
                        anchor: region_anchor,
                    });
                }
            }
        }
        if released {
            self.group_drag = false;
        }
        if rect.width() > 0. && rect.height() > 0. {
            self.last_canvas = Some((rect.size(), extent));
            self.tile = Some(rect.size());
        }
        (rect, self.image_rect(rect, extent))
    }

    fn image_rect(&self, canvas: egui::Rect, extent: [u32; 2]) -> egui::Rect {
        let size = egui::vec2(extent[0] as f32, extent[1] as f32);
        let scale = self
            .scale
            .unwrap_or_else(|| Self::fit_scale(canvas.size(), extent));
        egui::Rect::from_center_size(canvas.center() + self.pan, size * scale)
    }

    pub fn show_preview(
        &mut self,
        ui: &mut egui::Ui,
        texture: impl Into<egui::load::SizedTexture>,
        native_extent: [u32; 2],
        crop: foveonic::crop::Crop,
    ) {
        let [l, t, r, b] = crop.pixels(native_extent);
        let (canvas, image) = self.layout(ui, [r - l, b - t]);
        self.last_image = Some((canvas, image));
        let painter = ui
            .painter()
            .with_clip_rect(canvas.intersect(ui.clip_rect()));
        painter.image(
            texture.into().id,
            image,
            egui::Rect::from_min_max(
                egui::pos2(
                    l as f32 / native_extent[0] as f32,
                    t as f32 / native_extent[1] as f32,
                ),
                egui::pos2(
                    r as f32 / native_extent[0] as f32,
                    b as f32 / native_extent[1] as f32,
                ),
            ),
            egui::Color32::WHITE,
        );
    }

    fn layer_view(canvas: egui::Rect, image: egui::Rect, window: [u32; 4]) -> LayerView {
        LayerView {
            origin: image.min,
            native_origin: egui::vec2(window[0] as f32, window[1] as f32),
            points_per_pixel: image.size()
                / egui::vec2(
                    window[2].saturating_sub(window[0]).max(1) as f32,
                    window[3].saturating_sub(window[1]).max(1) as f32,
                ),
            clip: canvas,
            circle: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        texture: Arc<ImageTexture>,
        display_extent: [u32; 2],
        input: Option<Arc<ImageTexture>>,
        mapping: Mapping,
        srgb_target: bool,
        identity: Option<crate::timing::ImageIdentity>,
    ) {
        let (rect, image) = self.layout(ui, display_extent);
        self.last_image = Some((rect, image));
        let coverage = [0, 0, display_extent[0], display_extent[1]];
        let view = Self::layer_view(rect, image, coverage);
        let layer = ImageLayer {
            texture,
            coverage,
            identity,
        };
        paint_layer(
            ui.painter(),
            DrawSlot::Main(self.id),
            view,
            layer,
            input,
            self.framing,
            mapping,
            srgb_target,
        );
    }

    pub fn pointer(
        &self,
        position: Option<egui::Pos2>,
    ) -> Option<(egui::Response, Option<[f32; 2]>)> {
        let response = self.response.clone()?;
        let (canvas, image) = self.last_image?;
        let uv = position
            .filter(|p| canvas.contains(*p) && image.contains(*p))
            .map(|p| {
                let q = (p - image.min) / image.size();
                [q.x, q.y]
            });
        Some((response, uv))
    }

    pub fn image_rectangles(&self) -> Option<(egui::Rect, egui::Rect)> {
        self.last_image
    }

    /// Geometry at the latest transform, including changes applied after painting a peer.
    pub(crate) fn current_image_size(&self) -> Option<[f32; 2]> {
        let (size, extent) = self.last_canvas?;
        let image = self.image_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, size), extent);
        Some([image.width(), image.height()])
    }

    pub fn visible_uv(&self) -> egui::Rect {
        let Some((size, extent)) = self.last_canvas else {
            return egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));
        };
        let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let image = self.image_rect(canvas, extent);
        let visible = canvas.intersect(image);
        egui::Rect::from_min_max(
            egui::pos2(
                (visible.left() - image.left()) / image.width(),
                (visible.top() - image.top()) / image.height(),
            ),
            egui::pos2(
                (visible.right() - image.left()) / image.width(),
                (visible.bottom() - image.top()) / image.height(),
            ),
        )
    }

    /// Map a visible photographic point for opt-in native gesture checks.
    pub fn position_at_uv(&self, uv: [f32; 2]) -> Option<egui::Pos2> {
        if uv.iter().any(|v| !v.is_finite() || !(0. ..=1.).contains(v)) {
            return None;
        }
        let (canvas, image) = self.last_image?;
        let position = image.min + egui::vec2(uv[0], uv[1]) * image.size();
        canvas.contains(position).then_some(position)
    }
    /// Paint the latest native section over the overview using the same transform.
    pub fn show_region(
        &self,
        ui: &mut egui::Ui,
        layer: ImageLayer,
        window: [u32; 4],
        mapping: Mapping,
        srgb_target: bool,
    ) {
        let Some((canvas, image)) = self.last_image else {
            return;
        };
        let view = Self::layer_view(canvas, image, window);
        paint_layer(
            ui.painter(),
            DrawSlot::Detail(self.id),
            view,
            layer,
            None,
            None,
            mapping,
            srgb_target,
        );
    }
    /// Include partly visible pixels so the readout describes everything on screen.
    /// Bounds are inclusive and use the cropped, oriented image grid.
    pub fn visible_pixels(&self) -> Option<PixelRegion> {
        let (_, extent) = self.last_canvas?;
        self.visible_pixels_for(extent)
    }
    /// Scope sampling uses the actual rendered grid while the readout keeps native coordinates.
    pub fn visible_pixels_for(&self, extent: [u32; 2]) -> Option<PixelRegion> {
        let uv = self.visible_uv();
        if !uv.is_positive() || !uv.min.is_finite() || !uv.max.is_finite() {
            return None;
        }
        let top_left: [u32; 2] =
            std::array::from_fn(|i| (uv.min[i].clamp(0., 1.) * extent[i] as f32).floor() as u32);
        let end: [u32; 2] =
            std::array::from_fn(|i| (uv.max[i].clamp(0., 1.) * extent[i] as f32).ceil() as u32);
        if end[0] <= top_left[0] || end[1] <= top_left[1] {
            return None;
        }
        Some(PixelRegion {
            top_left,
            bottom_right: end.map(|v| v - 1),
            extent: [end[0] - top_left[0], end[1] - top_left[1]],
        })
    }
    pub fn pan_to(&mut self, uv: egui::Vec2) {
        if let Some((size, extent)) = self.last_canvas {
            let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            self.scale.get_or_insert(Self::fit_scale(size, extent));
            let display = self.image_rect(canvas, extent).size();
            let half = (size / display * 0.5).min(egui::vec2(0.5, 0.5));
            let uv = uv.max(half).min(egui::vec2(1., 1.) - half);
            self.pan = (egui::vec2(0.5, 0.5) - uv) * display;
        }
    }
    pub fn navigator(
        &mut self,
        ui: &mut egui::Ui,
        texture: Option<crate::navigator::Image>,
        preview: Option<&crate::browser::Thumbnail>,
        // Shown in the empty canvas when there is no photo to navigate.
        empty: Option<&str>,
    ) {
        // Before the photograph has any rendered tile, show its preview.
        let shown = texture
            .and_then(|t| t.id.map(|id| (id, t.extent)))
            .or_else(|| preview.map(|p| (p.texture.id(), p.native_extent)));
        let extent = shown
            .map(|(_, extent)| extent)
            .or(texture.map(|t| t.extent));
        let (canvas, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 150.),
            egui::Sense::click_and_drag(),
        );
        ui.painter()
            .rect_filled(canvas, 3., egui::Color32::from_gray(14));
        let Some(extent) = extent else {
            if let Some(empty) = empty {
                ui.painter().text(
                    canvas.center(),
                    egui::Align2::CENTER_CENTER,
                    empty,
                    egui::FontId::proportional(12.5),
                    ui.visuals().weak_text_color(),
                );
            }
            self.navigator_zoom_controls(ui);
            return;
        };
        let size = egui::vec2(extent[0] as f32, extent[1] as f32);
        let fit = (canvas.width() / size.x).min(canvas.height() / size.y);
        let image = egui::Rect::from_center_size(canvas.center(), size * fit);
        if let Some((id, _)) = shown {
            ui.painter().image(
                id,
                image,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                egui::Color32::WHITE,
            );
        }
        let uv = self.visible_uv();
        if response.drag_started() || response.clicked() {
            let mouse = if response.drag_started() {
                ui.input(|i| i.pointer.press_origin())
            } else {
                response.interact_pointer_pos()
            };
            if let Some(mouse) = mouse {
                let point = (mouse - image.min) / image.size();
                let inside = uv.contains(egui::pos2(point.x, point.y));
                self.navigator_offset = if response.drag_started() && inside {
                    point - uv.center().to_vec2()
                } else {
                    egui::Vec2::ZERO
                };
            }
        }
        if self.navigator_click.clicked(&response, false, true) {
            let fitted = self.scale.is_none() && !self.one_to_one;
            self.toggle_fit_snap(ui.ctx().pixels_per_point(), egui::Vec2::ZERO);
            if fitted {
                if let Some(mouse) = response.interact_pointer_pos() {
                    self.pan_to((mouse - image.min) / image.size());
                }
            }
            ui.ctx().request_repaint();
        } else if self.scale.is_some() && (response.dragged() || response.clicked()) {
            // A first click must leave Fit unchanged, or the following double-click
            // would start from the wrong zoom state.
            if response.dragged() && ui.input(|i| i.pointer.delta()) != egui::Vec2::ZERO {
                self.interacted = true;
            }
            if let Some(mouse) = response.interact_pointer_pos() {
                self.pan_to((mouse - image.min) / image.size() - self.navigator_offset);
                ui.ctx().request_repaint();
            }
        }
        self.navigator_zoom_controls(ui);
        let visible = self.visible_uv();
        if visible.is_positive() {
            let overlay = egui::Rect::from_min_max(
                image.min + visible.min.to_vec2() * image.size(),
                image.min + visible.max.to_vec2() * image.size(),
            );
            ui.painter().rect_filled(
                overlay,
                0.,
                egui::Color32::from_rgba_unmultiplied(85, 145, 245, 25),
            );
            ui.painter().rect_stroke(
                overlay,
                0.,
                egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(95, 155, 245)),
                egui::StrokeKind::Inside,
            );
        }
    }
}

#[cfg(test)]
mod photo_navigation_tests {
    use super::*;

    #[test]
    fn preserved_view_survives_loading_and_maps_to_the_next_images_geometry() {
        let canvas_size = egui::vec2(800., 600.);
        let previous_extent = [4000, 3000];
        let expected_center = egui::vec2(0.65, 0.4);
        for pixels_per_point in [1., 2.] {
            for extent in [previous_extent, [2000, 1500], [3000, 4000]] {
                let scale = 2. / pixels_per_point;
                let mut viewport = Viewport {
                    scale: Some(scale),
                    pan: (egui::vec2(0.5, 0.5) - expected_center)
                        * egui::vec2(4000., 3000.)
                        * scale,
                    last_canvas: Some((canvas_size, previous_extent)),
                    ..Default::default()
                };
                viewport.detach_layout();
                assert_eq!(viewport.zoom_percent(pixels_per_point), Some(200.));
                assert!(viewport.visible_pixels().is_none());
                // Repeated navigation can supersede photos before they load.
                viewport.detach_layout();
                viewport.reframe(egui::Vec2::ZERO, extent, 1.);
                viewport.reframe(canvas_size, extent, 1.);
                let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, canvas_size);
                let image = viewport.image_rect(canvas, extent);
                let center = (canvas.center() - image.min) / image.size();
                assert!((center - expected_center).length() < 1e-6);
                assert_eq!(viewport.zoom_percent(pixels_per_point), Some(200.));
                let bounds = viewport.visible_pixels();
                // Replacing the loading preview with the render must not move it.
                viewport.reframe(canvas_size, extent, 1.);
                assert_eq!(viewport.visible_pixels(), bounds);
            }
        }
    }

    #[test]
    fn normal_navigation_cancels_a_pending_view_and_fit_stays_centered() {
        let size = egui::vec2(800., 600.);
        let mut viewport = Viewport {
            scale: Some(2.),
            pan: egui::vec2(-700., 240.),
            last_canvas: Some((size, [4000, 3000])),
            ..Default::default()
        };
        viewport.detach_layout();
        viewport.reset();
        assert_eq!(viewport.zoom_percent(1.), None);
        for extent in [[4000, 3000], [3000, 4000]] {
            viewport.reframe(size, extent, 1.);
            assert_eq!(viewport.scale, None);
            assert_eq!(viewport.pan, egui::Vec2::ZERO);
            viewport.detach_layout();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiscardTextures as _;

    /// Draw the navigator and return its height and the text painted in it.
    fn navigator_panel(
        texture: Option<crate::navigator::Image>,
        empty: Option<&str>,
    ) -> (f32, Vec<String>) {
        let ctx = egui::Context::default();
        let mut height = 0.;
        let output = ctx
            .run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.add_enabled_ui(texture.is_some(), |ui| {
                        Viewport::default().navigator(ui, texture, None, empty);
                    });
                    height = ui.min_rect().height();
                });
            })
            .discard_textures();
        let text = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
                _ => None,
            })
            .collect();
        (height, text)
    }

    #[test]
    fn an_unavailable_navigator_keeps_its_height_and_says_why() {
        let image = crate::navigator::Image {
            id: Some(egui::TextureId::User(7)),
            extent: [900, 600],
        };
        let (shown, _) = navigator_panel(Some(image), None);
        let (unavailable, text) = navigator_panel(None, Some("Only with one photo"));
        assert_eq!(unavailable, shown);
        assert!(text.iter().any(|text| text == "Only with one photo"));
    }
    #[test]
    fn ordinary_navigator_clips_without_compression_and_overlay_tracks_original_geometry() {
        for offset in [0., -60., -140.] {
            let ctx = egui::Context::default();
            let mut viewport = Viewport {
                scale: Some(4. / 3.),
                last_canvas: Some((egui::vec2(600., 400.), [900, 600])),
                ..Default::default()
            };
            let clip = egui::Rect::from_min_max(egui::pos2(8., 8.), egui::pos2(392., 250.));
            let result = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(400., 300.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            ui.set_clip_rect(clip);
                            ui.add_space(offset);
                            viewport.navigator(
                                ui,
                                Some(crate::navigator::Image {
                                    id: Some(egui::TextureId::User(7)),
                                    extent: [900, 600],
                                }),
                                None,
                                None,
                            );
                        });
                    },
                )
                .discard_textures();
            assert!(!result
                .shapes
                .iter()
                .any(|shape| matches!(shape.shape, egui::Shape::Callback(_))));
            let mesh = result
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::User(7) => {
                        Some(mesh)
                    }
                    _ => None,
                })
                .unwrap();
            let mut rect = egui::Rect::NOTHING;
            for vertex in &mesh.vertices {
                rect.extend_with(vertex.pos);
                assert!(vertex.uv.x == 0. || vertex.uv.x == 1.);
                assert!(vertex.uv.y == 0. || vertex.uv.y == 1.);
            }
            assert!((rect.width() - 225.).abs() < 0.001);
            assert!((rect.height() - 150.).abs() < 0.001);
            let uv = viewport.visible_uv();
            let overlay = egui::Rect::from_min_max(
                rect.min + uv.min.to_vec2() * rect.size(),
                rect.min + uv.max.to_vec2() * rect.size(),
            );
            assert!(result
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape,egui::Shape::Rect(r)if r.rect==overlay)));
            assert_eq!(viewport.pan, egui::Vec2::ZERO);
        }
    }
    #[test]
    fn visible_pixel_bounds_follow_fit_zoom_pan_and_oriented_extent() {
        let mut viewport = Viewport {
            last_canvas: Some((egui::vec2(800., 800.), [400, 200])),
            ..Default::default()
        };
        assert_eq!(
            viewport.visible_pixels().unwrap(),
            PixelRegion {
                top_left: [0, 0],
                bottom_right: [399, 199],
                extent: [400, 200]
            }
        );
        viewport.zoom_by(2.);
        assert_eq!(
            viewport.visible_pixels().unwrap(),
            PixelRegion {
                top_left: [100, 0],
                bottom_right: [299, 199],
                extent: [200, 200]
            }
        );
        viewport.pan_to(egui::vec2(0.75, 0.5));
        assert_eq!(viewport.visible_pixels().unwrap().top_left, [200, 0]);
        viewport.pan = egui::vec2(10000., 10000.);
        assert!(viewport.visible_pixels().is_none());
        viewport.reset();
        assert!(viewport.visible_pixels().is_none());
        viewport.last_canvas = Some((egui::vec2(800., 800.), [200, 400]));
        assert_eq!(viewport.visible_pixels().unwrap().bottom_right, [199, 399]);
    }

    #[test]
    fn difference_mapping_is_signed_display_gray_with_space_aware_amplification() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200., 100.));
        for (space, expected) in [
            (Space::CalibratedLayers, 16. / 4095.),
            (Space::SensorRgb, 16. / 16383.),
            (Space::CorrectedSensorRgb, 16. / 16383.),
            (Space::LinearRgb(ColorSpace::AdobeRgb), 16. / 4095.),
            (Space::ToneMappedRgb(ColorSpace::Srgb), 16.),
        ] {
            let normal = Params::new(rect, rect, space, 1, true);
            let mapped = Mapping {
                channel: 1,
                input: false,
                difference_gain: 32.,
                ..Mapping::normal(1)
            }
            .apply(normal);
            assert_eq!(mapped.options, [1., expected, -3., 1.]);
            assert_eq!(Mapping::normal(1).apply(normal).options, normal.options);
        }
    }

    #[test]
    fn presentation_mapping_respects_buffer_meaning_and_canvas_geometry() {
        let canvas = egui::Rect::from_min_size(egui::pos2(20., 30.), egui::vec2(400., 200.));
        let image = egui::Rect::from_min_size(egui::pos2(120., 80.), egui::vec2(200., 100.));
        for (space, channel, expected) in [
            (Space::SensorLayers, -1, [0., 1. / 4095., 0., 1.]),
            (Space::SensorRgb, -1, [0., 1. / 16383., 0., 1.]),
            (Space::SensorRgb, 2, [2., 1. / 16383., 0., 1.]),
            (Space::CorrectedSensorRgb, 1, [1., 1. / 16383., 0., 1.]),
            (Space::SensorBlue, -1, [-1., 1. / 16383., -1., 1.]),
            (Space::CorrectedSensorBlue, -1, [-1., 1. / 16383., -1., 1.]),
            (Space::CalibratedLayers, 2, [2., 1. / 4095., 0., 1.]),
            (Space::ScalarField, -1, [-1., 1., -1., 1.]),
            (Space::UnsignedCodeRgb, -1, [-1., 1. / 65535., 0., 1.]),
            (Space::LuminanceRatio, -1, [-1., 0.5, -1., 1.]),
            (Space::SignedDetail, -1, [-1., 1. / 2000., -2., 1.]),
            (
                Space::LinearRgb(ColorSpace::Srgb),
                -1,
                [-1., 1. / 4095., 0., 1.],
            ),
            (
                Space::ToneMappedRgb(ColorSpace::ProPhotoRgb),
                -1,
                [-1., 1., 2., 1.],
            ),
            (
                Space::ToneMappedRgb(ColorSpace::AdobeRgb),
                -1,
                [-1., 1., 1., 1.],
            ),
        ] {
            let params = Params::new(canvas, image, space, channel, true);
            assert_eq!(params.rect, [0.25, 0.25, 0.5, 0.5]);
            assert_eq!(params.options, expected);
            assert_eq!(
                Params::new(canvas, image, space, channel, false).options[3],
                0.
            );
        }
    }

    #[test]
    fn clipped_gpu_canvas_preserves_image_scale_and_overlay_coordinates() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400., 300.));
        let clip = egui::Rect::from_min_max(egui::pos2(8., 10.), egui::pos2(392., 290.));
        for extent in [[900, 600], [600, 900]] {
            for origin in [
                egui::pos2(8., 20.),  // fully visible
                egui::pos2(8., -60.), // scrolled above the window
                egui::pos2(8., 230.), // partly below the window
                egui::pos2(-60., 20.),
                egui::pos2(300., 20.),
            ] {
                let canvas = egui::Rect::from_min_size(origin, egui::vec2(384., 150.));
                let image = Viewport::default().image_rect(canvas, extent);
                let view = Viewport::layer_view(canvas, image, [0, 0, extent[0], extent[1]]);
                let (visible, base_params, raster) = build_raster_params(
                    view,
                    [0, 0, extent[0], extent[1]],
                    extent,
                    Space::CalibratedLayers,
                    clip.intersect(screen),
                    None,
                    Mapping::normal(0),
                    false,
                )
                .unwrap();
                assert_eq!(visible, canvas.intersect(clip));
                for pixels_per_point in [1., 1.25, 2.] {
                    let screen_size_px = [
                        (screen.width() * pixels_per_point).round() as u32,
                        (screen.height() * pixels_per_point).round() as u32,
                    ];
                    let mut params = base_params;
                    raster.apply(&mut params, pixels_per_point, screen_size_px);
                    let viewport = egui::PaintCallbackInfo {
                        viewport: visible,
                        clip_rect: clip,
                        pixels_per_point,
                        screen_size_px,
                    }
                    .viewport_in_pixels();
                    let vp_min = egui::pos2(viewport.left_px as f32, viewport.top_px as f32);
                    let vp_size = egui::vec2(viewport.width_px as f32, viewport.height_px as f32);
                    assert!(
                        (egui::vec2(params.rect[2], params.rect[3]) * vp_size
                            - image.size() * pixels_per_point)
                            .length()
                            < 0.001
                    );
                    // The shader's sampled UV must agree with the original image and navigator overlay.
                    for point in [visible.min, visible.center(), visible.max] {
                        let physical =
                            egui::pos2(point.x * pixels_per_point, point.y * pixels_per_point);
                        let canvas_uv = (physical - vp_min) / vp_size;
                        let shader_uv = (canvas_uv - egui::vec2(params.rect[0], params.rect[1]))
                            / egui::vec2(params.rect[2], params.rect[3]);
                        let image_uv = (point - image.min) / image.size();
                        assert!((shader_uv - image_uv).length() < 1e-5);
                    }
                }
            }
        }
        for top in [-200., 310.] {
            let canvas = egui::Rect::from_min_size(egui::pos2(8., top), egui::vec2(384., 150.));
            let view = Viewport::layer_view(canvas, canvas, [0, 0, 384, 150]);
            assert!(build_raster_params(
                view,
                [0, 0, 384, 150],
                [384, 150],
                Space::ScalarField,
                clip,
                None,
                Mapping::normal(-1),
                false,
            )
            .is_none());
        }
    }

    /// On first load the embedded preview gives way to the rendered photograph.
    /// The navigator must show an image in the same place on every frame.
    #[test]
    fn navigator_keeps_an_image_while_the_first_render_prepares_its_tile() {
        let ctx = egui::Context::default();
        let preview = crate::browser::Thumbnail {
            texture: ctx
                .load_texture(
                    "embedded preview",
                    egui::ColorImage::filled([3, 2], egui::Color32::WHITE),
                    Default::default(),
                )
                .into(),
            native_extent: [900, 600],
        };
        let rendered = |id| crate::navigator::Image {
            id,
            extent: [900, 600],
        };
        let mut drawn = Vec::new();
        for (stage, texture) in [
            ("embedded preview", None),
            ("render delivered", Some(rendered(None))),
            ("tile ready", Some(rendered(Some(egui::TextureId::User(7))))),
        ] {
            let output = ctx
                .run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        Viewport::default().navigator(ui, texture, Some(&preview), None);
                    });
                })
                .discard_textures();
            let image = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.calc_bounds())
                }
                _ => None,
            });
            drawn.push((stage, image));
        }
        assert!(
            drawn
                .iter()
                .all(|(_, image)| *image == drawn[0].1 && image.is_some()),
            "{drawn:?}"
        );
    }

    #[test]
    fn navigator_pointer_click_drag_and_double_click_control_the_main_view() {
        let ctx = egui::Context::default();
        let preview = crate::browser::Thumbnail {
            texture: ctx
                .load_texture(
                    "navigator fixture",
                    egui::ColorImage::filled([2, 2], egui::Color32::WHITE),
                    Default::default(),
                )
                .into(),
            native_extent: [900, 600],
        };
        let mut viewport = Viewport {
            scale: Some(4. / 3.),
            last_canvas: Some((egui::vec2(600., 400.), [900, 600])),
            ..Default::default()
        };
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400., 200.),
            )),
            ..Default::default()
        };
        let run = |viewport: &mut Viewport, time: f64, events: Vec<egui::Event>| {
            let mut input = input.clone();
            input.time = Some(time);
            input.events = events;
            let _ = ctx
                .run_ui(input, |ui| {
                    egui::CentralPanel::default()
                        .show(ui, |ui| viewport.navigator(ui, None, Some(&preview), None));
                })
                .discard_textures();
        };
        run(&mut viewport, 0., vec![]);
        let point = egui::pos2(233.75, 83.); // miniature coordinate (.65,.5)
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(
            &mut viewport,
            0.1,
            vec![egui::Event::PointerMoved(point), button(point, true)],
        );
        run(&mut viewport, 0.2, vec![button(point, false)]);
        assert!((viewport.pan.x + 180.).abs() < 0.01);
        let start = point + egui::vec2(10., 0.);
        let end = start + egui::vec2(18., 0.);
        run(
            &mut viewport,
            0.5,
            vec![egui::Event::PointerMoved(start), button(start, true)],
        );
        run(&mut viewport, 0.6, vec![egui::Event::PointerMoved(end)]);
        run(&mut viewport, 0.7, vec![button(end, false)]);
        assert!((viewport.pan.x + 276.).abs() < 0.01); // Keep the grab offset. Here 18 navigator pixels span 96 canvas pixels.
        viewport.one_to_one = true;
        for (time, pressed) in [(1., true), (1.05, false), (1.1, true), (1.15, false)] {
            run(
                &mut viewport,
                time,
                vec![egui::Event::PointerMoved(end), button(end, pressed)],
            );
        }
        assert_eq!(viewport.scale, None);
        assert_eq!(viewport.pan, egui::Vec2::ZERO);
        assert!(!viewport.one_to_one);
        assert_eq!(
            viewport.visible_uv(),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.))
        );
    }

    #[test]
    fn double_click_toggles_fit_and_snap_zoom_in_both_views() {
        for navigator in [false, true] {
            for pixels_per_point in [1., 2.] {
                for zoom_snap in ZoomPreset::ALL {
                    for initial_zoom in [None, Some(1.), Some(2.), Some(4.), Some(0.05)] {
                        let ctx = egui::Context::default();
                        ctx.set_pixels_per_point(pixels_per_point);
                        let extent = [900, 600];
                        let mut viewport = Viewport {
                            scale: initial_zoom.map(|zoom| zoom / pixels_per_point),
                            zoom_snap,
                            last_canvas: Some((egui::vec2(600., 400.), extent)),
                            ..Default::default()
                        };
                        let run = |viewport: &mut Viewport, time, events| {
                            let mut bounds = (egui::Rect::NOTHING, egui::Rect::NOTHING);
                            let _ = ctx
                                .run_ui(
                                    egui::RawInput {
                                        screen_rect: Some(egui::Rect::from_min_size(
                                            egui::Pos2::ZERO,
                                            egui::vec2(400., 240.),
                                        )),
                                        time: Some(time),
                                        events,
                                        ..Default::default()
                                    },
                                    |ui| {
                                        egui::CentralPanel::default().show(ui, |ui| {
                                            if navigator {
                                                viewport.navigator(
                                                    ui,
                                                    Some(crate::navigator::Image {
                                                        id: Some(egui::TextureId::User(7)),
                                                        extent,
                                                    }),
                                                    None,
                                                    None,
                                                );
                                            } else {
                                                bounds = viewport.layout(ui, extent);
                                            }
                                        });
                                    },
                                )
                                .discard_textures();
                            bounds
                        };
                        run(&mut viewport, 0., vec![]); // Apply the display-density change first.
                        let (canvas, before) = run(&mut viewport, 0.01, vec![]);
                        let point = egui::pos2(190., 83.);
                        for (time, pressed) in
                            [(0.1, true), (0.15, false), (0.2, true), (0.25, false)]
                        {
                            run(
                                &mut viewport,
                                time,
                                vec![
                                    egui::Event::PointerMoved(point),
                                    egui::Event::PointerButton {
                                        pos: point,
                                        button: egui::PointerButton::Primary,
                                        pressed,
                                        modifiers: Default::default(),
                                    },
                                ],
                            );
                            if initial_zoom.is_none() && time == 0.15 {
                                assert_eq!(viewport.scale, None);
                            }
                        }
                        assert_eq!(
                            viewport.scale,
                            initial_zoom
                                .is_none()
                                .then_some(zoom_snap.multiple() / pixels_per_point),
                            "navigator={navigator}, density={pixels_per_point}, initial={initial_zoom:?}"
                        );
                        if initial_zoom.is_some() {
                            assert_eq!(viewport.pan, egui::Vec2::ZERO);
                        } else if !navigator {
                            let after = viewport.image_rect(canvas, extent);
                            let before_uv = (point - before.min) / before.size();
                            let after_uv = (point - after.min) / after.size();
                            assert!(
                                (after_uv - before_uv).length() < 1e-6,
                                "density={pixels_per_point}, before_uv={before_uv:?}, after_uv={after_uv:?}"
                            );
                            assert_ne!(viewport.pan, egui::Vec2::ZERO);
                        }
                        assert!(!viewport.one_to_one);
                        assert!(viewport.zoom_percent(pixels_per_point).is_some());
                    }
                }
            }
        }
    }

    #[test]
    fn navigator_double_click_zooms_into_clicked_image_location() {
        for pixels_per_point in [1., 2.] {
            for extent in [[4704, 3136], [3136, 4704]] {
                for uv in [egui::vec2(0.65, 0.35), egui::vec2(0.01, 0.99)] {
                    let ctx = egui::Context::default();
                    ctx.set_pixels_per_point(pixels_per_point);
                    let size = egui::vec2(600., 400.);
                    let mut viewport = Viewport {
                        last_canvas: Some((size, extent)),
                        ..Default::default()
                    };
                    let run = |viewport: &mut Viewport, time, events| {
                        ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(400., 240.),
                                )),
                                time: Some(time),
                                events,
                                ..Default::default()
                            },
                            |ui| {
                                egui::CentralPanel::default().show(ui, |ui| {
                                    viewport.navigator(
                                        ui,
                                        Some(crate::navigator::Image {
                                            id: Some(egui::TextureId::User(7)),
                                            extent,
                                        }),
                                        None,
                                        None,
                                    );
                                });
                            },
                        )
                        .discard_textures()
                    };
                    run(&mut viewport, 0., vec![]); // Apply the display-density change first.
                    let output = run(&mut viewport, 0.01, vec![]);
                    let mesh = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Mesh(mesh)
                                if mesh.texture_id == egui::TextureId::User(7) =>
                            {
                                Some(mesh)
                            }
                            _ => None,
                        })
                        .unwrap();
                    let mut image = egui::Rect::NOTHING;
                    for vertex in &mesh.vertices {
                        image.extend_with(vertex.pos);
                    }
                    let point = image.min + uv * image.size();
                    for (time, pressed) in [(0.1, true), (0.15, false), (0.2, true), (0.25, false)]
                    {
                        run(
                            &mut viewport,
                            time,
                            vec![
                                egui::Event::PointerMoved(point),
                                egui::Event::PointerButton {
                                    pos: point,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: Default::default(),
                                },
                            ],
                        );
                    }
                    assert_eq!(
                        viewport.scale,
                        Some(2. / pixels_per_point),
                        "density={pixels_per_point}, extent={extent:?}, uv={uv:?}, image={image:?}, point={point:?}"
                    );
                    let display =
                        egui::vec2(extent[0] as f32, extent[1] as f32) * 2. / pixels_per_point;
                    let half = size / display * 0.5;
                    let expected = uv.max(half).min(egui::vec2(1., 1.) - half);
                    assert!((viewport.visible_uv().center().to_vec2() - expected).length() < 1e-6);
                    assert_ne!(viewport.pan, egui::Vec2::ZERO);
                }
            }
        }
    }

    #[test]
    fn navigator_zoom_row_stays_still_and_centered_under_the_thumbnail() {
        for extent in [[900, 600], [600, 900]] {
            for width in [260., 400.] {
                let mut button_rects = Vec::new();
                for percent in [5., 6400.] {
                    let ctx = egui::Context::default();
                    crate::widgets::install_style(&ctx);
                    let mut viewport = Viewport {
                        scale: Some(percent / 100.),
                        last_canvas: Some((egui::vec2(600., 400.), extent)),
                        ..Default::default()
                    };
                    let output = ctx
                        .run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(width, 240.),
                                )),
                                ..Default::default()
                            },
                            |ui| {
                                egui::CentralPanel::default().show(ui, |ui| {
                                    viewport.navigator(
                                        ui,
                                        Some(crate::navigator::Image {
                                            id: Some(egui::TextureId::User(7)),
                                            extent,
                                        }),
                                        None,
                                        None,
                                    );
                                });
                            },
                        )
                        .discard_textures();
                    let text_rect = |label: &str| {
                        output
                            .shapes
                            .iter()
                            .find_map(|shape| match &shape.shape {
                                egui::Shape::Text(text) if text.galley.text() == label => {
                                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                                }
                                _ => None,
                            })
                            .unwrap()
                    };
                    // Each button's frame is the smallest painted rectangle around its label.
                    let frame = |label: &str| {
                        let center = text_rect(label).center();
                        output
                            .shapes
                            .iter()
                            .filter_map(|shape| match &shape.shape {
                                egui::Shape::Rect(rect) if rect.rect.contains(center) => {
                                    Some(rect.rect)
                                }
                                _ => None,
                            })
                            .min_by(|a, b| a.area().total_cmp(&b.area()))
                            .unwrap()
                    };
                    let thumbnail = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Mesh(mesh)
                                if mesh.texture_id == egui::TextureId::User(7) =>
                            {
                                Some(mesh.calc_bounds())
                            }
                            _ => None,
                        })
                        .unwrap();
                    let buttons: Vec<_> = ["100%", "200%", "400%"].map(frame).into();
                    let row_center = (text_rect("Zoom").left() + buttons[2].right()) * 0.5;
                    assert!(
                        (row_center - thumbnail.center().x).abs() <= 1.,
                        "{extent:?} at {width} points: row center {row_center}, thumbnail {thumbnail:?}"
                    );
                    button_rects.push(buttons);
                }
                assert_eq!(
                    button_rects[0], button_rects[1],
                    "{extent:?} at {width} points"
                );
            }
        }
    }

    #[test]
    fn navigator_zoom_buttons_and_readout_use_physical_pixels() {
        for pixels_per_point in [1., 2.] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(pixels_per_point);
            let mut viewport = Viewport {
                last_canvas: Some((egui::vec2(600., 400.), [900, 600])),
                ..Default::default()
            };
            let run = |viewport: &mut Viewport, time, events| {
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(400., 240.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            viewport.navigator(
                                ui,
                                Some(crate::navigator::Image {
                                    id: Some(egui::TextureId::User(7)),
                                    extent: [900, 600],
                                }),
                                None,
                                None,
                            );
                        });
                    },
                )
                .discard_textures()
            };
            let mut output = run(&mut viewport, 0., vec![]);
            let expected_fit = 600. / 900. * pixels_per_point * 100.;
            assert!(
                (viewport.zoom_percent(pixels_per_point).unwrap() - expected_fit).abs() < 0.001
            );
            for (index, percent) in [100., 200., 400.].into_iter().enumerate() {
                let label = format!("{percent:.0}%");
                let point = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            Some(text.pos + text.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .unwrap();
                assert!(point.y > 158.); // Controls are below the 150-point miniature.
                viewport.pan = egui::vec2(-30., 12.);
                let old = viewport.scale.unwrap_or(600. / 900.);
                let time = index as f64 + 0.1;
                for (time, pressed) in [(time, true), (time + 0.05, false)] {
                    run(
                        &mut viewport,
                        time,
                        vec![
                            egui::Event::PointerMoved(point),
                            egui::Event::PointerButton {
                                pos: point,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                    );
                }
                let next = percent / 100. / pixels_per_point;
                assert_eq!(viewport.scale, Some(next));
                assert!((viewport.pan - egui::vec2(-30., 12.) * (next / old)).length() < 0.001);
                assert_eq!(viewport.zoom_percent(pixels_per_point), Some(percent));
                assert_eq!(viewport.zoom_snap, ZoomPreset::Percent200);
                output = run(&mut viewport, time + 0.1, vec![]);
                // The readout repeats the clicked button's label.
                let readouts = output
                    .shapes
                    .iter()
                    .filter(|shape| {
                        matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)
                    })
                    .count();
                assert_eq!(readouts, 2);
            }
        }
    }

    #[test]
    fn modifier_click_selects_snap_without_changing_the_view() {
        for modifiers in [
            egui::Modifiers {
                mac_cmd: true,
                command: true,
                ..Default::default()
            },
            egui::Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            },
        ] {
            for pixels_per_point in [1., 2.] {
                for (last_canvas, scale) in [
                    (None, None),
                    (Some((egui::vec2(600., 400.), [4704, 3136])), None),
                    (Some((egui::vec2(600., 400.), [4704, 3136])), Some(0.25)),
                ] {
                    let ctx = egui::Context::default();
                    ctx.set_pixels_per_point(pixels_per_point);
                    let mut viewport = Viewport {
                        last_canvas,
                        scale,
                        pan: egui::vec2(-23.5, 12.25),
                        ..Default::default()
                    };
                    let run = |viewport: &mut Viewport, time, events| {
                        ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(400., 240.),
                                )),
                                time: Some(time),
                                events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                                    .chain(events)
                                    .collect(),
                                ..Default::default()
                            },
                            |ui| {
                                egui::CentralPanel::default().show(ui, |ui| {
                                    viewport.navigator_zoom_controls(ui);
                                });
                            },
                        )
                        .discard_textures()
                    };
                    run(&mut viewport, 0., vec![]);
                    let mut output = run(&mut viewport, 0.01, vec![]);
                    for (index, preset) in ZoomPreset::ALL.into_iter().enumerate() {
                        let point = output
                            .shapes
                            .iter()
                            .find_map(|shape| match &shape.shape {
                                egui::Shape::Text(text) if text.galley.text() == preset.label() => {
                                    Some(text.pos + text.galley.size() * 0.5)
                                }
                                _ => None,
                            })
                            .unwrap();
                        let before = (
                            viewport.scale,
                            viewport.pan,
                            viewport.one_to_one,
                            viewport.last_canvas,
                        );
                        let time = index as f64 + 0.1;
                        for (time, pressed) in [(time, true), (time + 0.05, false)] {
                            run(
                                &mut viewport,
                                time,
                                vec![
                                    egui::Event::PointerMoved(point),
                                    egui::Event::PointerButton {
                                        pos: point,
                                        button: egui::PointerButton::Primary,
                                        pressed,
                                        modifiers,
                                    },
                                ],
                            );
                        }
                        assert_eq!(viewport.zoom_snap, preset);
                        assert_eq!(
                            (
                                viewport.scale,
                                viewport.pan,
                                viewport.one_to_one,
                                viewport.last_canvas,
                            ),
                            before
                        );
                        output = run(&mut viewport, time + 0.1, vec![]);
                        let lines: Vec<_> = output
                            .shapes
                            .iter()
                            .filter_map(|shape| match &shape.shape {
                                egui::Shape::LineSegment { points, stroke }
                                    if stroke.width == 2.
                                        && stroke.color
                                            == ctx
                                                .global_style()
                                                .visuals
                                                .selection
                                                .stroke
                                                .color =>
                                {
                                    Some(points)
                                }
                                _ => None,
                            })
                            .collect();
                        assert_eq!(lines.len(), 1);
                        assert!(((lines[0][0].x + lines[0][1].x) * 0.5 - point.x).abs() < 0.001);
                        assert!(lines[0][0].y > point.y);
                        viewport.reset();
                        assert_eq!(viewport.zoom_snap, preset);
                        viewport.scale = before.0;
                        viewport.pan = before.1;
                        viewport.last_canvas = before.3;
                    }
                }
            }
        }
    }

    #[test]
    fn navigator_pan_tracks_visible_normalized_region() {
        let mut viewport = Viewport {
            scale: Some(4. / 3.),
            last_canvas: Some((egui::vec2(600., 400.), [900, 600])),
            ..Default::default()
        };
        assert_eq!(
            viewport.visible_uv(),
            egui::Rect::from_min_max(egui::pos2(0.25, 0.25), egui::pos2(0.75, 0.75))
        );
        viewport.pan_to(egui::vec2(0.75, 0.5));
        assert_eq!(viewport.pan, egui::vec2(-300., 0.));
        assert_eq!(
            viewport.visible_uv(),
            egui::Rect::from_min_max(egui::pos2(0.5, 0.25), egui::pos2(1., 0.75))
        );
        viewport.pan_to(egui::vec2(2., -1.));
        assert_eq!(
            viewport.visible_uv(),
            egui::Rect::from_min_max(egui::pos2(0.5, 0.), egui::pos2(1., 0.5))
        );
    }

    #[test]
    fn fit_centers_portrait_and_landscape_in_the_same_canvas() {
        let viewport = Viewport::default();
        let canvas = egui::Rect::from_min_size(egui::pos2(20., 30.), egui::vec2(800., 600.));
        for extent in [[3136, 4704], [4704, 3136]] {
            let image = viewport.image_rect(canvas, extent);
            assert_eq!(image.center(), canvas.center());
            assert!(image.width() <= canvas.width() + 0.001);
            assert!(image.height() <= canvas.height() + 0.001);
            assert!(
                (image.width() - canvas.width()).abs() < 0.001
                    || (image.height() - canvas.height()).abs() < 0.001
            );
        }
    }

    #[test]
    fn fixed_scale_resize_preserves_fractional_crop_origin_for_both_orientations() {
        for extent in [[4704, 3136], [3136, 4704]] {
            let mut viewport = Viewport {
                scale: Some(0.5),
                pan: egui::vec2(-47.25, 31.125),
                last_canvas: Some((egui::vec2(800., 600.), extent)),
                ..Default::default()
            };
            let uv = viewport.visible_uv().min;
            let pixels = viewport.visible_pixels().unwrap().top_left;
            for size in [
                egui::vec2(1100., 600.), // pane width
                egui::vec2(1100., 900.), // window height
                egui::vec2(600., 400.),
                egui::vec2(800., 600.),
            ] {
                viewport.reframe(size, extent, 1.);
                let image =
                    viewport.image_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, size), extent);
                assert_eq!(
                    image.size(),
                    egui::vec2(extent[0] as f32, extent[1] as f32) * 0.5
                );
                assert!((viewport.visible_uv().min - uv).length() < 1e-6);
                assert_eq!(viewport.visible_pixels().unwrap().top_left, pixels);
                assert_eq!(viewport.scale, Some(0.5));
            }
        }
    }

    #[test]
    fn fit_continues_to_refit_and_letterboxed_fixed_scale_axes_stay_centred() {
        let extent = [900, 600];
        let mut viewport = Viewport::default();
        for size in [egui::vec2(800., 600.), egui::vec2(400., 900.)] {
            viewport.reframe(size, extent, 1.);
            let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let image = viewport.image_rect(canvas, extent);
            assert_eq!(image.center(), canvas.center());
            assert!(image.width() <= size.x && image.height() <= size.y);
            assert_eq!(viewport.visible_pixels().unwrap().extent, extent);
            assert_eq!(viewport.scale, None);
        }
        viewport.scale = Some(1.);
        viewport.pan = egui::vec2(-100., 0.);
        let origin = viewport.visible_uv().min.x;
        viewport.reframe(egui::vec2(600., 800.), extent, 1.);
        assert_eq!(viewport.pan.y, 0.);
        assert!((viewport.visible_uv().min.x - origin).abs() < 1e-6);
        viewport.reframe(egui::vec2(1000., 800.), extent, 1.);
        assert_eq!(viewport.pan, egui::Vec2::ZERO);
        assert_eq!(viewport.visible_pixels().unwrap().extent, extent);
        // Shrinking a fully visible axis starts cropping at image pixel zero.
        viewport.reframe(egui::vec2(500., 400.), extent, 1.);
        assert_eq!(viewport.visible_uv().min, egui::Pos2::ZERO);
        assert_eq!(viewport.scale, Some(1.));
        viewport.one_to_one = true;
        viewport.reset();
        assert_eq!(viewport.scale, None);
        assert!(!viewport.one_to_one);
    }

    #[test]
    fn translating_the_canvas_does_not_change_scale_or_crop() {
        let extent = [4704, 3136];
        let mut viewport = Viewport {
            scale: Some(0.5),
            pan: egui::vec2(-47.25, 31.125),
            last_canvas: Some((egui::vec2(800., 600.), extent)),
            ..Default::default()
        };
        let size = egui::vec2(800., 600.);
        let original =
            viewport.image_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, size), extent);
        let uv = viewport.visible_uv();
        let pan = viewport.pan;
        viewport.reframe(size, extent, 1.);
        let offset = egui::vec2(125., 73.);
        let moved = viewport.image_rect(egui::Rect::from_min_size(offset.to_pos2(), size), extent);
        assert_eq!(moved, original.translate(offset));
        assert_eq!(viewport.pan, pan);
        assert_eq!(viewport.visible_uv(), uv);
    }

    #[test]
    fn pointer_zoom_and_drag_leave_fit_and_keep_their_scale_on_resize() {
        let extent = [4704, 3136];
        for wheel_zoom in [false, true] {
            let ctx = egui::Context::default();
            let mut viewport = Viewport::default();
            let mut run = |size, time, events| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    time: Some(time),
                    events,
                    ..Default::default()
                };
                let mut bounds = (egui::Rect::NOTHING, egui::Rect::NOTHING);
                let _ = ctx
                    .run_ui(input, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            bounds = viewport.layout(ui, extent);
                        });
                    })
                    .discard_textures();
                (bounds, viewport.scale, viewport.visible_uv())
            };
            let size = egui::vec2(800., 600.);
            let ((canvas, original_image), scale, _) = run(size, 0., vec![]);
            assert_eq!(scale, None);
            let point = canvas.center() + egui::vec2(40., -30.);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let (bounds, scale, uv) = if wheel_zoom {
                let (bounds, scale, uv) = run(
                    size,
                    0.1,
                    vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0., 40.),
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Unknown,
                            modifiers: Default::default(),
                        },
                    ],
                );
                let before = (point - original_image.min) / original_image.size();
                let after = (point - bounds.1.min) / bounds.1.size();
                assert!((before - after).length() < 1e-6);
                assert!(bounds.1.width() > original_image.width());
                (bounds, scale, uv)
            } else {
                run(
                    size,
                    0.1,
                    vec![egui::Event::PointerMoved(point), button(point, true)],
                );
                let end = point - egui::vec2(60., 40.);
                run(size, 0.2, vec![egui::Event::PointerMoved(end)]);
                let (bounds, scale, uv) = run(size, 0.3, vec![button(end, false)]);
                assert_eq!(bounds.1.size(), original_image.size());
                assert_ne!(bounds.1.min, original_image.min);
                (bounds, scale, uv)
            };
            assert!(scale.is_some());
            let (resized, resized_scale, resized_uv) = run(
                egui::vec2(500., 400.),
                0.4,
                vec![egui::Event::PointerMoved(egui::Pos2::ZERO)],
            );
            assert_eq!(resized_scale, scale);
            assert!((resized.1.size() - bounds.1.size()).length() < 0.001);
            assert!((resized_uv.min - uv.min).length() < 1e-6);
        }
    }

    #[test]
    fn pointer_or_temporary_space_pans_without_changing_the_selected_tool() {
        use crate::photo_tools::{self, Tool};
        for tool in [
            Tool::Pointer,
            Tool::Loupe,
            Tool::Crop,
            Tool::Rotate,
            Tool::ColorRange,
            Tool::Dehaze,
            Tool::WhiteBalance,
        ] {
            for space in [false, true] {
                let ctx = egui::Context::default();
                photo_tools::select(&ctx, tool);
                let mut viewport = Viewport {
                    scale: Some(1.),
                    editing: photo_tools::takes_pointer(&ctx),
                    ..Default::default()
                };
                let mut run = |time, events| {
                    let _ = ctx
                        .run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(400., 240.),
                                )),
                                time: Some(time),
                                events,
                                ..Default::default()
                            },
                            |ui| {
                                egui::CentralPanel::default().show(ui, |ui| {
                                    viewport.layout(ui, [900, 600]);
                                });
                            },
                        )
                        .discard_textures();
                };
                run(0., vec![]);
                let start = egui::pos2(160., 100.);
                let mut events = vec![
                    egui::Event::PointerMoved(start),
                    egui::Event::PointerButton {
                        pos: start,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Default::default(),
                    },
                ];
                if space {
                    events.push(egui::Event::Key {
                        key: egui::Key::Space,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    });
                }
                run(0.1, events);
                run(
                    0.2,
                    vec![egui::Event::PointerMoved(start + egui::vec2(35., 20.))],
                );
                assert_eq!(
                    viewport.pan != egui::Vec2::ZERO,
                    tool == Tool::Pointer || space,
                    "{tool:?}, space={space}"
                );
                assert_eq!(photo_tools::selected(&ctx), tool);
            }
        }
    }

    #[test]
    fn native_pixel_zoom_survives_layout_resizing_at_standard_and_retina_density() {
        let extent = [4704, 3136];
        for pixels_per_point in [1., 2.] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(pixels_per_point);
            let mut viewport = Viewport {
                one_to_one: true,
                ..Default::default()
            };
            let mut original_uv: Option<egui::Pos2> = None;
            for size in [
                egui::vec2(800., 600.),
                egui::vec2(1100., 750.),
                egui::vec2(500., 400.),
            ] {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                let _ = ctx
                    .run_ui(input, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let (_, image) = viewport.layout(ui, extent);
                            assert_eq!(
                                image.size() * ctx.pixels_per_point(),
                                egui::vec2(4704., 3136.)
                            );
                        });
                    })
                    .discard_textures();
                let uv = viewport.visible_uv().min;
                if let Some(original) = original_uv {
                    assert!((uv - original).length() < 1e-6);
                } else {
                    original_uv = Some(uv);
                }
                assert!(!viewport.one_to_one);
            }
        }
    }

    #[test]
    fn thumbnail_and_pipeline_share_bounds_and_native_pixel_zoom() {
        let ctx = egui::Context::default();
        let thumb = ctx.load_texture(
            "tiny preview",
            egui::ColorImage::filled([147, 221], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800., 600.),
            )),
            ..Default::default()
        };
        let extent = [3136, 4704];
        for native_zoom in [false, true] {
            let mut viewport = Viewport {
                scale: Some(0.2),
                pan: egui::vec2(47., -31.),
                one_to_one: native_zoom,
                ..Default::default()
            };
            let preview = ctx
                .run_ui(input.clone(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        viewport.show_preview(ui, &thumb, extent, Default::default())
                    });
                })
                .discard_textures();
            let mesh = preview
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == thumb.id() => Some(mesh),
                    _ => None,
                })
                .unwrap();
            let mut preview_bounds = egui::Rect::NOTHING;
            for vertex in &mesh.vertices {
                preview_bounds.extend_with(vertex.pos);
            }
            let mut pipeline_bounds = egui::Rect::NOTHING;
            let _ = ctx
                .run_ui(input.clone(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        pipeline_bounds = viewport.layout(ui, extent).1;
                    });
                })
                .discard_textures();
            assert_eq!(preview_bounds, pipeline_bounds);
            if native_zoom {
                assert!(
                    (pipeline_bounds.width() - extent[0] as f32 / ctx.pixels_per_point()).abs()
                        < 0.001
                );
                assert!(
                    (pipeline_bounds.height() - extent[1] as f32 / ctx.pixels_per_point()).abs()
                        < 0.001
                );
            } else {
                assert_eq!(viewport.scale, Some(0.2));
                assert_eq!(viewport.pan, egui::vec2(47., -31.));
            }
            let origin = viewport.visible_pixels().unwrap().top_left;
            let resized_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 450.),
                )),
                ..Default::default()
            };
            let resized_preview = ctx
                .run_ui(resized_input.clone(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        viewport.show_preview(ui, &thumb, extent, Default::default())
                    });
                })
                .discard_textures();
            let resized_mesh = resized_preview
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == thumb.id() => Some(mesh),
                    _ => None,
                })
                .unwrap();
            let mut resized_bounds = egui::Rect::NOTHING;
            for vertex in &resized_mesh.vertices {
                resized_bounds.extend_with(vertex.pos);
            }
            assert!((resized_bounds.size() - pipeline_bounds.size()).length() < 0.001);
            assert_eq!(viewport.visible_pixels().unwrap().top_left, origin);
            let _ = ctx
                .run_ui(resized_input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        assert_eq!(viewport.layout(ui, extent).1, resized_bounds);
                    });
                })
                .discard_textures();
        }
    }
}

#[cfg(test)]
mod preview_scale_tests {
    use super::*;
    #[test]
    fn scopes_use_fast_pixels_without_changing_native_zoom_and_pan() {
        for native in [[5424, 3616], [3616, 5424]] {
            let mut viewport = Viewport {
                scale: Some(0.5),
                pan: egui::vec2(75., -40.),
                last_canvas: Some((egui::vec2(900., 600.), native)),
                ..Default::default()
            };
            let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 600.));
            let before = viewport.image_rect(canvas, native);
            let native_pixels = viewport.visible_pixels().unwrap();
            let fast_pixels = viewport.visible_pixels_for(native.map(|v| v / 2)).unwrap();
            for c in 0..2 {
                assert_eq!(fast_pixels.top_left[c], native_pixels.top_left[c] / 2);
                assert_eq!(
                    fast_pixels.bottom_right[c],
                    native_pixels.bottom_right[c] / 2
                );
            }
            viewport.reframe(canvas.size(), native, 1.);
            assert_eq!(viewport.image_rect(canvas, native), before);
        }
    }
}

#[cfg(test)]
mod linear_code_scale_tests {
    use super::*;
    #[test]
    fn code_units_and_difference_amplification_share_the_display_scale() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100., 100.));
        for white in [4095., 4096., 16384.] {
            let p = Params::new(rect, rect, Space::LinearRgb(ColorSpace::Srgb), 1, true);
            let mapping = Mapping {
                signal_scale: 4095. / white,
                ..Mapping::normal(1)
            };
            assert!((mapping.apply(p).options[1] - 1. / white).abs() < 1e-10);
            let difference = Mapping {
                difference_gain: 8.,
                ..mapping
            };
            assert!((difference.apply(p).options[1] - 4. / white).abs() < 1e-9);
        }
    }
}

#[cfg(test)]
mod composition_zoom_tests {
    use super::*;
    #[test]
    fn photo_filter_uses_the_displayed_texture_and_fades_to_native_sampling() {
        let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 400.));
        let mut params = Params::new(
            canvas,
            canvas,
            Space::ToneMappedRgb(ColorSpace::Srgb),
            -1,
            true,
        );
        assert_eq!(params.sampling, [0.; 4]);
        let pixels = canvas.size() * 2.;
        params.filter_photo([1176, 784], pixels, 0.25);
        assert_eq!(params.sampling, [0.98, 0.98, 1., 0.]);
        params.filter_photo([4704, 3136], pixels, 0.25);
        assert_eq!(params.sampling, [3.92, 3.92, 1., 0.]);
        for (zoom, weight) in [(0.975, 0.5), (1., 0.), (2., 0.)] {
            params.filter_photo([1200, 800], pixels * zoom, zoom);
            assert!((params.sampling[2] - weight).abs() < 1e-5);
        }
    }

    #[test]
    fn fitting_small_composition_does_not_count_as_an_explicit_zoom() {
        let mut viewport = Viewport {
            last_canvas: Some((egui::vec2(1200., 800.), [200, 150])),
            ..Default::default()
        };
        assert!(viewport.zoom_percent(1.).unwrap() > 100.);
        assert!(!viewport.explicit_zoom());
        viewport.zoom_by(1.25);
        assert!(viewport.explicit_zoom());
        viewport.zoom_by(1.25);
        viewport.reset();
        assert!(!viewport.explicit_zoom());
    }
}

#[cfg(test)]
mod loupe_tests {
    use super::*;
    use crate::DiscardTextures as _;

    #[test]
    fn circular_shader_parameters_match_rust_and_normal_draws_disable_clipping() {
        use std::mem::{offset_of, size_of};
        let module = wgpu::naga::front::wgsl::parse_str(&shader_source()).unwrap();
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("Params"))
            .unwrap();
        let wgpu::naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("Params must be a structure")
        };
        assert_eq!(*span as usize, size_of::<Params>());
        for (name, offset) in [
            ("rotation", offset_of!(Params, rotation)),
            ("rect", offset_of!(Params, rect)),
            ("circle", offset_of!(Params, circle)),
            ("sampling", offset_of!(Params, sampling)),
            ("options", offset_of!(Params, options)),
            ("primaries", offset_of!(Params, primaries)),
            ("color_transform", offset_of!(Params, color_transform)),
        ] {
            assert_eq!(
                members
                    .iter()
                    .find(|member| member.name.as_deref() == Some(name))
                    .unwrap()
                    .offset as usize,
                offset,
                "{name}"
            );
        }
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100., 100.));
        let params = Params::new(rect, rect, Space::ToneMappedRgb(ColorSpace::Srgb), -1, true);
        assert_eq!(params.circle, [0.; 4]);
    }

    #[test]
    fn replacement_sections_sample_the_same_native_point_after_gpu_viewport_rounding() {
        let view = LayerView {
            origin: egui::pos2(60.13, 100.27),
            native_origin: egui::vec2(0.25, 0.35),
            points_per_pixel: egui::Vec2::splat(0.87),
            clip: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 600.)),
            circle: None,
        };
        for clip in [
            view.clip,
            egui::Rect::from_min_size(egui::pos2(3.17, 7.31), egui::vec2(593.41, 587.23)),
        ] {
            let view = LayerView { clip, ..view };
            for pixels_per_point in [1., 1.25, 1.5, 2., 2.5] {
                let physical_point = egui::pos2(270.5 * pixels_per_point, 310.5 * pixels_per_point);
                let mut expected = None;
                for coverage in [[0, 0, 900, 900], [100, 100, 500, 500], [150, 120, 550, 520]] {
                    let extent = [coverage[2] - coverage[0], coverage[3] - coverage[1]];
                    let (visible, mut params, raster_view) = build_raster_params(
                        view,
                        coverage,
                        extent,
                        Space::ToneMappedRgb(ColorSpace::Srgb),
                        view.clip,
                        None,
                        Mapping::normal(-1),
                        true,
                    )
                    .unwrap();
                    raster_view.apply(&mut params, pixels_per_point, [1500, 1500]);
                    // egui-wgpu rounds callback viewports to physical pixel edges.
                    // Test the actual raster viewport rather than ideal point-space math.
                    let raster = egui::PaintCallbackInfo {
                        viewport: visible,
                        clip_rect: view.clip,
                        pixels_per_point,
                        screen_size_px: [1500, 1500],
                    }
                    .viewport_in_pixels();
                    let uv = (physical_point
                        - egui::pos2(raster.left_px as f32, raster.top_px as f32))
                        / egui::vec2(raster.width_px as f32, raster.height_px as f32);
                    let sample = (uv - egui::vec2(params.rect[0], params.rect[1]))
                        / egui::vec2(params.rect[2], params.rect[3]);
                    let actual = egui::vec2(coverage[0] as f32, coverage[1] as f32)
                        + sample * egui::vec2(extent[0] as f32, extent[1] as f32);
                    let expected = *expected.get_or_insert(actual);
                    assert!(
                        (actual - expected).length() < 0.001,
                        "DPR {pixels_per_point}, section {coverage:?}: {actual:?}, expected {expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn loupe_and_zoom_keep_partial_detail_registered_over_the_overview() {
        let clip = egui::Rect::from_min_max(egui::pos2(10., 20.), egui::pos2(410., 420.));
        let zoom = LayerView {
            origin: clip.min,
            native_origin: egui::vec2(200., 100.),
            points_per_pixel: egui::Vec2::splat(2.),
            clip,
            circle: None,
        };
        let loupe = LayerView {
            origin: clip.center(),
            native_origin: egui::vec2(300., 200.),
            circle: Some(clip),
            ..zoom
        };
        let overview = [0, 0, 1920, 1280];
        let detail = [100, 100, 300, 300];
        for (view, expected) in [
            (zoom, egui::vec2(0., 0.)),
            (
                LayerView {
                    native_origin: zoom.native_origin + egui::vec2(50., 25.),
                    ..zoom
                },
                egui::vec2(-100., -50.),
            ),
        ] {
            let lens = LayerView {
                native_origin: loupe.native_origin + (view.native_origin - zoom.native_origin),
                ..loupe
            };
            assert_eq!(view.placement(overview), lens.placement(overview));
            let tile = view.placement(detail).unwrap();
            assert_eq!(Some(tile), lens.placement(detail));
            assert_eq!(tile.min, egui::pos2(-190., 20.) + expected);
            let overlap = clip.intersect(tile);
            assert!(overlap.is_positive());
            assert!(overlap.width() < clip.width());
            for coverage in [overview, detail] {
                let extent = [coverage[2] - coverage[0], coverage[3] - coverage[1]];
                let (visible, mut params, raster_view) = build_raster_params(
                    view,
                    coverage,
                    extent,
                    Space::ToneMappedRgb(ColorSpace::Srgb),
                    clip,
                    None,
                    Mapping::normal(-1),
                    true,
                )
                .unwrap();
                raster_view.apply(&mut params, 1., [1000, 1000]);
                let point = overlap.center();
                let uv = ((point - visible.min) / visible.size()
                    - egui::vec2(params.rect[0], params.rect[1]))
                    / egui::vec2(params.rect[2], params.rect[3]);
                let native = egui::vec2(coverage[0] as f32, coverage[1] as f32)
                    + uv * egui::vec2(extent[0] as f32, extent[1] as f32);
                let expected = view.native_origin + (point - view.origin) / view.points_per_pixel;
                assert!((native - expected).length() < 0.001);
            }
        }
        let photo = egui::Id::unique("photo");
        let slots = [
            DrawSlot::Main(photo),
            DrawSlot::Detail(photo),
            DrawSlot::LoupeOverview(photo),
            DrawSlot::LoupeDetail(photo),
        ];
        assert_eq!(
            slots
                .into_iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            4
        );
    }

    #[test]
    fn clipping_the_callback_keeps_the_original_lens_circle() {
        let lens = egui::Rect::from_min_max(egui::pos2(100., 80.), egui::pos2(340., 320.));
        let clip = egui::Rect::from_min_max(egui::pos2(150., 100.), egui::pos2(340., 270.));
        let view = loupe_view(lens, [500., 500.], 1.);
        let (visible, params, raster_view) = build_raster_params(
            view,
            [0, 0, 1000, 1000],
            [1000, 1000],
            Space::ToneMappedRgb(ColorSpace::Srgb),
            clip,
            None,
            Mapping::normal(-1),
            true,
        )
        .unwrap();
        assert_eq!(visible, lens.intersect(clip));
        for pixels_per_point in [1., 1.25] {
            let screen_size_px = [
                (800. * pixels_per_point) as u32,
                (600. * pixels_per_point) as u32,
            ];
            let mut applied = params;
            raster_view.apply(&mut applied, pixels_per_point, screen_size_px);
            let raster = egui::PaintCallbackInfo {
                viewport: visible,
                clip_rect: visible,
                pixels_per_point,
                screen_size_px,
            }
            .viewport_in_pixels();
            let vp_min = egui::pos2(raster.left_px as f32, raster.top_px as f32);
            let vp_size = egui::vec2(raster.width_px as f32, raster.height_px as f32);
            let ellipse = |point: egui::Pos2| {
                let physical = egui::pos2(point.x * pixels_per_point, point.y * pixels_per_point);
                let uv = (physical - vp_min) / vp_size;
                ((uv - egui::vec2(applied.circle[0], applied.circle[1]))
                    / egui::vec2(applied.circle[2], applied.circle[3]))
                .length_sq()
            };
            assert!(ellipse(lens.center()) < 1e-10);
            assert!((ellipse(lens.right_center()) - 1.).abs() < 1e-5);
            assert!(ellipse(lens.min) > 1.9);
        }
    }

    #[test]
    fn loupe_blocks_inactive_thumbnail_double_click_zoom_unless_space_is_held() {
        for space in [false, true] {
            let ctx = egui::Context::default();
            crate::loupe_tool::activate(&ctx);
            // Thumbnail-only tiles can leave editing false. Tool selection still owns their clicks.
            let mut viewport = Viewport::default();
            let mut draw = |time, events| {
                let _ = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(400., 300.),
                            )),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                viewport.layout(ui, [1000, 800]);
                            });
                        },
                    )
                    .discard_textures();
            };
            draw(0., vec![]);
            if space {
                draw(
                    0.05,
                    vec![egui::Event::Key {
                        key: egui::Key::Space,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            for (time, pressed) in [(0.1, true), (0.15, false), (0.2, true), (0.25, false)] {
                let pos = egui::pos2(200., 150.);
                draw(
                    time,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            assert_eq!(viewport.explicit_zoom(), space);
            assert_eq!(viewport.pan, egui::Vec2::ZERO);
        }
    }

    #[test]
    fn loupe_reserves_viewport_scroll_until_space_temporarily_pans() {
        for space in [false, true] {
            let ctx = egui::Context::default();
            crate::loupe_tool::activate(&ctx);
            let mut viewport = Viewport::default();
            let mut draw = |time, events| {
                let _ = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(400., 300.),
                            )),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                viewport.layout(ui, [1000, 800]);
                            });
                        },
                    )
                    .discard_textures();
            };
            draw(0., vec![]);
            let mut events = vec![
                egui::Event::PointerMoved(egui::pos2(200., 150.)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., 40.),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            if space {
                events.push(egui::Event::Key {
                    key: egui::Key::Space,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            draw(0.1, events);
            assert_eq!(viewport.explicit_zoom(), space);
        }
    }

    #[test]
    fn pan_and_wheel_zoom_mark_viewport_interacted_until_taken() {
        let ctx = egui::Context::default();
        let mut viewport = Viewport::default();
        let draw = |viewport: &mut Viewport, time: f64, events: Vec<egui::Event>| {
            let _ = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(400., 300.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            viewport.layout(ui, [1000, 800]);
                        });
                    },
                )
                .discard_textures();
        };
        draw(&mut viewport, 0.0, vec![]);
        assert!(!viewport.take_interacted());
        draw(
            &mut viewport,
            0.05,
            vec![
                egui::Event::PointerMoved(egui::pos2(200., 150.)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., 40.),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(viewport.take_interacted());
        assert!(!viewport.take_interacted());

        let ctx = egui::Context::default();
        let mut viewport = Viewport::default();
        let draw_pan = |viewport: &mut Viewport, time: f64, events: Vec<egui::Event>| {
            let _ = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(400., 300.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            viewport.layout(ui, [1000, 800]);
                        });
                    },
                )
                .discard_textures();
        };
        draw_pan(&mut viewport, 0.0, vec![]);
        draw_pan(
            &mut viewport,
            0.05,
            vec![
                egui::Event::PointerMoved(egui::pos2(200., 150.)),
                egui::Event::PointerButton {
                    pos: egui::pos2(200., 150.),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(!viewport.take_interacted());
        draw_pan(
            &mut viewport,
            0.07,
            vec![egui::Event::PointerMoved(egui::pos2(220., 150.))],
        );
        assert!(viewport.take_interacted());
        assert!(!viewport.take_interacted());
    }

    /// Evaluates the same texture coordinate `view.wgsl::sample_at` computes for
    /// physical pixel `(px, py)` inside `egui-wgpu`'s rounded callback viewport.
    fn sampled_texel(
        visible: egui::Rect,
        params: &Params,
        texture_extent: [u32; 2],
        pixels_per_point: f32,
        screen_size_px: [u32; 2],
        px: i32,
        py: i32,
    ) -> egui::Vec2 {
        let raster = egui::PaintCallbackInfo {
            viewport: visible,
            clip_rect: visible,
            pixels_per_point,
            screen_size_px,
        }
        .viewport_in_pixels();
        let uv = egui::vec2(
            (px as f32 + 0.5 - raster.left_px as f32) / raster.width_px as f32,
            (py as f32 + 0.5 - raster.top_px as f32) / raster.height_px as f32,
        );
        let shown = (uv - egui::vec2(params.rect[0], params.rect[1]))
            / egui::vec2(params.rect[2], params.rect[3]);
        shown * egui::vec2(texture_extent[0] as f32, texture_extent[1] as f32)
            - egui::Vec2::splat(0.5)
    }

    #[test]
    fn integer_zooms_snap_main_and_detail_across_fractional_dpis_and_edge_patches() {
        let screen_size_px = [1920, 1080];
        let photographic = Mapping {
            photographic: true,
            ..Mapping::normal(-1)
        };
        // Fractional logical canvas producing an odd physical viewport at 1.25 DPI
        // whose unrounded physical size differs from viewport_in_pixels().
        let canvas = egui::Rect::from_min_max(egui::pos2(224.1, 116.7), egui::pos2(1228.3, 802.5));
        for pixels_per_point in [1.1_f32, 1.2, 1.25, 4. / 3., 1.7] {
            for (window, coverage, pan, zoom) in [
                // Odd cropped extent at 100%, centered and panned.
                (
                    [501_u32, 301, 3502, 2302],
                    [1100_u32, 700, 2500, 1700],
                    egui::Vec2::ZERO,
                    1.,
                ),
                (
                    [501, 301, 3502, 2302],
                    [1100, 700, 2500, 1700],
                    egui::vec2(13.3, -27.7),
                    1.,
                ),
                // Letterboxed positive anchor at 100% (image smaller than canvas).
                ([0, 0, 501, 333], [100, 50, 400, 250], egui::Vec2::ZERO, 1.),
                // 200% and 400% integer zooms.
                (
                    [0, 0, 4704, 3136],
                    [2000, 1200, 2800, 1800],
                    egui::vec2(-11.4, 7.6),
                    2.,
                ),
                (
                    [0, 0, 4704, 3136],
                    [2100, 1300, 2600, 1700],
                    egui::vec2(5.2, -9.8),
                    4.,
                ),
                // 6400% at the far bottom-right edge with a narrow 16x16 patch to catch
                // float cancellation between main and detail.
                (
                    [0, 0, 4704, 3136],
                    [4688, 3120, 4704, 3136],
                    egui::vec2(
                        -2340. * 64. / pixels_per_point,
                        -1556. * 64. / pixels_per_point,
                    ),
                    64.,
                ),
            ] {
                let display_extent = [window[2] - window[0], window[3] - window[1]];
                let patch_extent = [coverage[2] - coverage[0], coverage[3] - coverage[1]];
                let viewport = Viewport {
                    scale: Some(zoom / pixels_per_point),
                    pan,
                    ..Default::default()
                };
                let image = viewport.image_rect(canvas, display_extent);
                let main_view = Viewport::layer_view(
                    canvas,
                    image,
                    [0, 0, display_extent[0], display_extent[1]],
                );
                let (visible, mut main_params, main_raster) = build_raster_params(
                    main_view,
                    [0, 0, display_extent[0], display_extent[1]],
                    display_extent,
                    Space::ToneMappedRgb(ColorSpace::Srgb),
                    canvas,
                    None,
                    photographic,
                    true,
                )
                .unwrap();
                main_raster.apply(&mut main_params, pixels_per_point, screen_size_px);

                // Snapped integer zooms >= 100% must leave display photo filtering off,
                // even when `(1. / ppp) * ppp < 1.` in f32 (e.g. 1.1 and 1.7 DPI).
                assert_eq!(
                    main_params.sampling[2], 0.,
                    "DPR {pixels_per_point}, zoom {zoom}: photo filter stayed active"
                );

                let detail_view = Viewport::layer_view(canvas, image, window);
                let (detail_visible, mut detail_params, detail_raster) = build_raster_params(
                    detail_view,
                    coverage,
                    patch_extent,
                    Space::ToneMappedRgb(ColorSpace::Srgb),
                    canvas,
                    None,
                    photographic,
                    true,
                )
                .unwrap();
                detail_raster.apply(&mut detail_params, pixels_per_point, screen_size_px);
                assert_eq!(detail_params.sampling[2], 0.);

                // Pick a physical pixel inside the overlapping patch.
                let (detail_min, detail_size, _) = detail_raster.physical_image(pixels_per_point);
                let px = (detail_min.x + detail_size.x * 0.5).floor() as i32;
                let py = (detail_min.y + detail_size.y * 0.5).floor() as i32;
                let main_p = sampled_texel(
                    visible,
                    &main_params,
                    display_extent,
                    pixels_per_point,
                    screen_size_px,
                    px,
                    py,
                );
                let detail_p = sampled_texel(
                    detail_visible,
                    &detail_params,
                    patch_extent,
                    pixels_per_point,
                    screen_size_px,
                    px,
                    py,
                );
                if zoom == 1. {
                    assert!(
                        (main_p.x - main_p.x.round()).abs() < 1e-3
                            && (main_p.y - main_p.y.round()).abs() < 1e-3,
                        "DPR {pixels_per_point}: 100% must hit texel centers, got ({:.6}, {:.6})",
                        main_p.x,
                        main_p.y,
                    );
                } else {
                    // Integer zoom N > 1 maps each texel to N physical pixels cleanly.
                    let main_next = sampled_texel(
                        visible,
                        &main_params,
                        display_extent,
                        pixels_per_point,
                        screen_size_px,
                        px + zoom as i32,
                        py + zoom as i32,
                    );
                    assert!(
                        ((main_next.x - main_p.x) - 1.).abs() < 1e-2
                            && ((main_next.y - main_p.y) - 1.).abs() < 1e-2,
                        "DPR {pixels_per_point}, zoom {zoom}: step was {:?}",
                        main_next - main_p
                    );
                }
                let main_native = main_p + egui::vec2(window[0] as f32, window[1] as f32);
                let detail_native = detail_p + egui::vec2(coverage[0] as f32, coverage[1] as f32);
                assert!(
                    (main_native - detail_native).length() < 1e-2,
                    "DPR {pixels_per_point}, zoom {zoom}: main {main_native:?} != detail {detail_native:?}"
                );
            }
        }
    }

    #[test]
    fn loupe_one_to_one_aligns_layers_and_circle_to_rounded_raster_viewport() {
        let screen_size_px = [1920, 1080];
        let lens = egui::Rect::from_min_max(egui::pos2(300.1, 200.3), egui::pos2(499.7, 399.9));
        let focus = [4650.37_f32, 3090.81];
        let overview = [0_u32, 0, 4704, 3136];
        let detail = [4300_u32, 2800, 4704, 3136];
        for pixels_per_point in [1.1_f32, 1.25, 1.7] {
            let view = loupe_view(lens, focus, 1. / pixels_per_point);
            let native_at = |coverage: [u32; 4], px: i32, py: i32| {
                let extent = [coverage[2] - coverage[0], coverage[3] - coverage[1]];
                let (visible, mut params, raster_view) = build_raster_params(
                    view,
                    coverage,
                    extent,
                    Space::ToneMappedRgb(ColorSpace::Srgb),
                    lens,
                    None,
                    Mapping {
                        photographic: true,
                        ..Mapping::normal(-1)
                    },
                    true,
                )
                .unwrap();
                raster_view.apply(&mut params, pixels_per_point, screen_size_px);
                assert_eq!(params.sampling, [0.; 4], "loupe keeps display filter off");
                let p = sampled_texel(
                    visible,
                    &params,
                    extent,
                    pixels_per_point,
                    screen_size_px,
                    px,
                    py,
                );
                (p, params)
            };
            let px = (lens.center().x * pixels_per_point).floor() as i32;
            let py = (lens.center().y * pixels_per_point).floor() as i32;
            let (p_ov, params) = native_at(overview, px, py);
            let (p_det, _) = native_at(detail, px, py);
            assert!(
                (p_ov.x - p_ov.x.round()).abs() < 1e-3 && (p_ov.y - p_ov.y.round()).abs() < 1e-3,
                "DPR {pixels_per_point}: loupe 100% must snap to texel centers, got ({:.6}, {:.6})",
                p_ov.x,
                p_ov.y,
            );
            let det_native = p_det + egui::vec2(detail[0] as f32, detail[1] as f32);
            assert!((p_ov - det_native).length() < 1e-3);
            let raster = egui::PaintCallbackInfo {
                viewport: lens,
                clip_rect: lens,
                pixels_per_point,
                screen_size_px,
            }
            .viewport_in_pixels();
            let center_uv = egui::vec2(
                (lens.center().x * pixels_per_point - raster.left_px as f32)
                    / raster.width_px as f32,
                (lens.center().y * pixels_per_point - raster.top_px as f32)
                    / raster.height_px as f32,
            );
            assert!((center_uv - egui::vec2(params.circle[0], params.circle[1])).length() < 1e-5);
        }
    }

    #[test]
    fn raster_alignment_eliminates_viewport_rounding_stretch_for_fractional_fit_and_framing() {
        let screen_size_px = [1920, 1080];
        let pixels_per_point = 1.25;
        let canvas = egui::Rect::from_min_max(egui::pos2(224.1, 116.7), egui::pos2(1228.3, 802.5));
        let extent = [4704_u32, 3136];
        let framing = crate::framing::Presentation {
            rotation: foveonic::rotation::Rotation {
                turns: 0,
                degrees: 0.,
            },
            native_extent: extent,
        };
        let photographic = Mapping {
            photographic: true,
            ..Mapping::normal(-1)
        };
        for (scale, framing_opt) in [(None, None), (Some(1. / pixels_per_point), Some(framing))] {
            let viewport = Viewport {
                scale,
                ..Default::default()
            };
            let image = viewport.image_rect(canvas, extent);
            let view = Viewport::layer_view(canvas, image, [0, 0, extent[0], extent[1]]);
            let (visible, mut params, raster_view) = build_raster_params(
                view,
                [0, 0, extent[0], extent[1]],
                extent,
                Space::ToneMappedRgb(ColorSpace::Srgb),
                canvas,
                framing_opt,
                photographic,
                true,
            )
            .unwrap();
            raster_view.apply(&mut params, pixels_per_point, screen_size_px);

            let p0 = sampled_texel(
                visible,
                &params,
                extent,
                pixels_per_point,
                screen_size_px,
                350,
                300,
            );
            let p1 = sampled_texel(
                visible,
                &params,
                extent,
                pixels_per_point,
                screen_size_px,
                1350,
                800,
            );
            let expected_step_x = extent[0] as f32 / (image.width() * pixels_per_point);
            let expected_step_y = extent[1] as f32 / (image.height() * pixels_per_point);
            assert!(((p1.x - p0.x) - 1000. * expected_step_x).abs() < 1e-3);
            assert!(((p1.y - p0.y) - 500. * expected_step_y).abs() < 1e-3);
            if framing_opt.is_some() {
                // Framing disables pixel snapping and photographic filtering.
                let expected_x0 = (350.5 - image.min.x * pixels_per_point) * expected_step_x - 0.5;
                assert!((p0.x - expected_x0).abs() < 1e-3);
                assert_eq!(params.sampling, [0.; 4]);
            } else {
                // Fractional Fit below 100% keeps photographic display filtering active.
                assert_eq!(params.sampling[2], 1.);
            }
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn one_to_one_shader_preserves_single_pixel_checkerboard_under_fractional_dpi() {
        use wgpu::util::DeviceExt;
        let (device, queue) = crate::display::tests::device();
        let extent = [64_u32, 64];
        let mut pixels = Vec::with_capacity((extent[0] * extent[1]) as usize);
        for y in 0..extent[1] {
            for x in 0..extent[0] {
                let v = if (x + y) % 2 == 0 { 1.0_f32 } else { 0.0_f32 };
                pixels.push([v, v, v, 1.0_f32]);
            }
        }
        let source = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("1px checkerboard"),
            size: wgpu::Extent3d {
                width: extent[0],
                height: extent[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        queue.write_texture(
            source.as_image_copy(),
            bytemuck::cast_slice(&pixels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(extent[0] * 16),
                rows_per_image: None,
            },
            source.size(),
        );

        // Odd 31x31 physical viewport from a fractional logical rect at 1.25 DPI
        // (unrounded physical size 31.25x31.25 != rounded 31x31), with fractional pan.
        let screen_size_px = [128_u32, 128];
        let pixels_per_point = 1.25_f32;
        let canvas = egui::Rect::from_min_max(egui::pos2(10.1, 10.3), egui::pos2(35.1, 35.3));
        let viewport = Viewport {
            scale: Some(1. / pixels_per_point),
            pan: egui::vec2(2.3, -1.7),
            ..Default::default()
        };
        let image = viewport.image_rect(canvas, extent);
        let view = Viewport::layer_view(canvas, image, [0, 0, extent[0], extent[1]]);
        let (visible, mut params, raster_view) = build_raster_params(
            view,
            [0, 0, extent[0], extent[1]],
            extent,
            Space::ToneMappedRgb(ColorSpace::Srgb),
            canvas,
            None,
            Mapping {
                photographic: true,
                ..Mapping::normal(-1)
            },
            false,
        )
        .unwrap();
        raster_view.apply(&mut params, pixels_per_point, screen_size_px);
        let raster = egui::PaintCallbackInfo {
            viewport: visible,
            clip_rect: visible,
            pixels_per_point,
            screen_size_px,
        }
        .viewport_in_pixels();

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Checkerboard render target"),
            size: wgpu::Extent3d {
                width: screen_size_px[0],
                height: screen_size_px[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Checkerboard presentation"),
            source: wgpu::ShaderSource::Wgsl(shader_source().into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&layout)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(&params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let source_view = source.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&source_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&source_view),
                },
            ],
        });
        let target_view = target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_viewport(
                raster.left_px as f32,
                raster.top_px as f32,
                raster.width_px as f32,
                raster.height_px as f32,
                0.,
                1.,
            );
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..6, 0..1);
        }
        let bytes_per_row = screen_size_px[0] * 4;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(bytes_per_row * screen_size_px[1]),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: None,
                },
            },
            target.size(),
        );
        queue.submit([encoder.finish()]);
        let (sender, receiver) = foveonic::platform::sync::mpsc::channel();
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| sender.send(r).unwrap());
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("GPU polling failed");
        receiver.recv().unwrap().unwrap();
        let data = readback.slice(..).get_mapped_range().expect("mapped");
        for y in raster.top_px..(raster.top_px + raster.height_px) {
            for x in raster.left_px..(raster.left_px + raster.width_px) {
                let offset = (y as u32 * bytes_per_row + x as u32 * 4) as usize;
                let r = data[offset];
                assert!(
                    r == 0 || r == 255,
                    "bilinear blend at ({x}, {y}): got {r} instead of pure 0 or 255"
                );
                if x + 1 < raster.left_px + raster.width_px {
                    let next = data[offset + 4];
                    assert_ne!(r, next, "checkerboard must alternate cleanly at ({x}, {y})");
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "viewport_group_test.rs"]
mod group_tests;
