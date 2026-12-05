//! Spike: runs the shared engine in a browser worker for one photograph chosen from a folder.
#![cfg(target_arch = "wasm32")]

use foveonic::{
    image::{RenderedImage, Space},
    inspection::Content,
    output::Format,
    profile::{Mode, Profile},
    render::{ControlCapabilities, Engine, NativePhoto, Scale, Settings, TiffColorSpace},
    source::Source,
};
use std::cell::RefCell;
use std::io::{BufReader, Read, Seek, SeekFrom};
use wasm_bindgen::prelude::*;
use web_time::Instant;

/// Longest side of a folder thumbnail, in pixels.
const THUMBNAIL_SIDE: u32 = 256;
/// Bytes fetched per file read, so the preview reader's small reads share a fetch.
const READ_CHUNK_BYTES: usize = 64 * 1024;
/// Bytes fetched per read while loading a whole original, which bounds the
/// browser-side copy that exists beside the engine's own.
const LOAD_CHUNK_BYTES: usize = 8 * 1024 * 1024;
/// Check-only operation that panics, to exercise how the worker reports a stopped engine.
const PANIC_CHECK: u32 = 4;
/// The coarsest working scale whose enlargement on screen stays within this
/// limit is used. This repeats the desktop app's Quality rule, which lives in
/// its GUI crate.
const MAX_DISPLAY_UPSCALE: f32 = 1.1;
const MAX_REPORTED_GPU_ERRORS: usize = 8;
/// `foveonic_op` result when another operation is still suspended.
const OPERATION_BUSY: u32 = 2;
const PRESENT_SHADER: &str = include_str!("present.wgsl");

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

struct App {
    engine: Engine,
    surface: wgpu::Surface<'static>,
    surface_format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    /// Keeps the decoded original and reusable checkpoints between edits.
    photo: Option<NativePhoto>,
}

#[derive(Default)]
struct Page {
    app: Option<App>,
    /// The loaded photograph's settings as the page last sent them.
    settings: Settings,
    input: Option<web_sys::Blob>,
    canvas: Option<web_sys::OffscreenCanvas>,
    /// Device pixels available to show the photograph.
    bounds: [u32; 2],
    /// The engine keeps one suspended call stack, so a second entry is refused.
    busy: bool,
    report: serde_json::Map<String, serde_json::Value>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::default();
    static PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
    static TASK_CHECK: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn note(key: &str, value: serde_json::Value) {
    PAGE.with_borrow_mut(|page| page.report.insert(key.into(), value));
}
fn milliseconds(start: Instant) -> serde_json::Value {
    (start.elapsed().as_secs_f64() * 1000.).into()
}
fn timings(profile: &Profile) -> serde_json::Value {
    profile
        .host
        .iter()
        .map(|timing| serde_json::json!([timing.stage, timing.milliseconds]))
        .collect()
}

#[wasm_bindgen]
pub fn set_input(file: web_sys::Blob) {
    PAGE.with_borrow_mut(|page| page.input = Some(file));
}
/// Check-only: start tasks that fill their own stacks, give way and verify the
/// contents on return. Read the outcome with `task_check_result` once they finish.
#[wasm_bindgen]
pub fn task_check() {
    use foveonic::cooperative;
    const TASKS: u8 = 4;
    const DEPTH: u32 = 6;
    const FRAME_BYTES: usize = 32 * 1024;
    fn descend(task: u8, depth: u32) -> bool {
        let frame = std::hint::black_box([task.wrapping_mul(depth as u8 + 1); FRAME_BYTES]);
        if depth == 0 {
            cooperative::yield_turn();
            cooperative::wait(Some(std::time::Duration::from_millis(u64::from(task))));
        } else if !descend(task, depth - 1) {
            return false;
        }
        cooperative::yield_turn();
        frame
            .iter()
            .all(|byte| *byte == task.wrapping_mul(depth as u8 + 1))
    }
    TASK_CHECK.set(Vec::new());
    for task in 1..=TASKS {
        cooperative::start(cooperative::DEFAULT_STACK_BYTES, move || {
            let intact = descend(task, DEPTH);
            TASK_CHECK.with_borrow_mut(|log| log.push(format!("{task}:{intact}")));
        });
    }
}
#[wasm_bindgen]
pub fn task_check_result() -> String {
    TASK_CHECK.with_borrow(|log| log.join(" "))
}
/// The message of the panic that stopped the engine, if one did.
#[wasm_bindgen]
pub fn panic_message() -> Option<String> {
    PANIC.with_borrow(Clone::clone)
}
fn record_panics() {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            console_error_panic_hook::hook(info);
            // The page state may be borrowed where the panic happened, so the
            // message has its own cell.
            PANIC.set(Some(info.to_string()));
        }))
    });
}
#[wasm_bindgen]
pub fn set_canvas(canvas: web_sys::OffscreenCanvas) {
    PAGE.with_borrow_mut(|page| page.canvas = Some(canvas));
}
#[wasm_bindgen]
pub fn set_bounds(width: u32, height: u32) {
    PAGE.with_borrow_mut(|page| page.bounds = [width.max(1), height.max(1)]);
}
#[wasm_bindgen]
pub fn settings() -> String {
    PAGE.with_borrow(|page| serde_json::to_string(&page.settings).unwrap())
}
#[wasm_bindgen]
pub fn set_settings(json: &str) -> std::result::Result<(), String> {
    let settings = serde_json::from_str(json).map_err(|error| error.to_string())?;
    PAGE.with_borrow_mut(|page| page.settings = settings);
    Ok(())
}
#[wasm_bindgen]
pub fn take_export() -> Option<Vec<u8>> {
    foveonic::output::take_browser_export()
}
#[wasm_bindgen]
pub fn report() -> String {
    PAGE.with_borrow(|page| serde_json::Value::Object(page.report.clone()).to_string())
}

/// The page calls this export through `WebAssembly.promising`, so GPU waits
/// inside the engine can suspend the whole call stack. Returns 0 on success
/// and 1 on failure, with the message in the report.
#[no_mangle]
pub extern "C" fn foveonic_op(op: u32) -> u32 {
    record_panics();
    // Suspended calls share one stack in linear memory. Two of them resuming
    // out of order would corrupt it, so overlapping operations are refused.
    if PAGE.with_borrow_mut(|page| std::mem::replace(&mut page.busy, true)) {
        return OPERATION_BUSY;
    }
    let result = match op {
        0 => start(),
        1 => load(),
        2 => render(),
        3 => export(),
        PANIC_CHECK => panic!("panic requested by the check"),
        _ => Err("unknown operation".into()),
    };
    // The browser reports validation failures later, from its event loop.
    // Any seen since the last check fail this operation, so a late one from
    // presentation fails the next operation instead of being lost.
    let result =
        result.and_then(
            |()| match PAGE.with_borrow_mut(|page| page.report.remove("gpu_errors")) {
                Some(errors) => Err(format!("GPU validation failed: {errors}").into()),
                None => Ok(()),
            },
        );
    PAGE.with_borrow_mut(|page| page.busy = false);
    match result {
        Ok(()) => {
            note("error", serde_json::Value::Null);
            0
        }
        Err(error) => {
            note("error", error.to_string().into());
            1
        }
    }
}

// The page runs one operation at a time, so taking the app out of the shared
// cell keeps no borrow alive across a suspension.
fn with_app(work: impl FnOnce(&mut App) -> Result<()>) -> Result<()> {
    let mut app = PAGE
        .with_borrow_mut(|page| page.app.take())
        .ok_or("engine not started")?;
    let result = work(&mut app);
    PAGE.with_borrow_mut(|page| page.app = Some(app));
    result
}

/// Reads byte ranges of a browser file on demand. Workers may read files synchronously.
struct FileRanges {
    file: web_sys::Blob,
    reader: web_sys::FileReaderSync,
    position: u64,
    length: u64,
    fetches: u32,
    fetched_bytes: u64,
}
fn script_error(error: JsValue) -> std::io::Error {
    std::io::Error::other(format!("{error:?}"))
}
impl FileRanges {
    fn open(file: web_sys::Blob) -> Result<Self> {
        Ok(Self {
            length: file.size() as u64,
            reader: web_sys::FileReaderSync::new().map_err(script_error)?,
            file,
            position: 0,
            fetches: 0,
            fetched_bytes: 0,
        })
    }
}
impl Read for FileRanges {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let end = (self.position + buffer.len() as u64).min(self.length);
        if end <= self.position {
            return Ok(0);
        }
        let range = self
            .file
            .slice_with_f64_and_f64(self.position as f64, end as f64)
            .map_err(script_error)?;
        let fetched = self
            .reader
            .read_as_array_buffer(&range)
            .map_err(script_error)?;
        let bytes = js_sys::Uint8Array::new(&fetched);
        let count = bytes.length() as usize;
        bytes.copy_to(&mut buffer[..count]);
        self.position += count as u64;
        self.fetches += 1;
        self.fetched_bytes += count as u64;
        Ok(count)
    }
}
impl Seek for FileRanges {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let position = match to {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(offset) => self.length.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        };
        self.position = position.ok_or_else(|| std::io::Error::other("seek before file start"))?;
        Ok(self.position)
    }
}

/// An embedded preview as display-ready sRGB, not yet turned to its recorded rotation.
#[wasm_bindgen(getter_with_clone)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    /// Clockwise degrees the page turns the pixels by.
    pub rotation: u32,
    pub rgba: Vec<u8>,
    pub fetches: u32,
    pub fetched_bytes: f64,
}

/// Decode a file's embedded preview without reading the whole file. It uses no
/// GPU, so it never suspends, but it must not run inside a suspended operation.
#[wasm_bindgen]
pub fn thumbnail(file: web_sys::Blob) -> std::result::Result<Thumbnail, String> {
    record_panics();
    if PAGE.with_borrow(|page| page.busy) {
        return Err("an operation is still running".into());
    }
    decode_thumbnail(file).map_err(|error| error.to_string())
}

fn decode_thumbnail(file: web_sys::Blob) -> Result<Thumbnail> {
    let mut ranges = BufReader::with_capacity(READ_CHUNK_BYTES, FileRanges::open(file)?);
    let preview = foveonic::preview::read_from(&mut ranges)?;
    let linear = preview.linear_resized(THUMBNAIL_SIDE)?;
    let to_srgb = TiffColorSpace::Srgb.transform(preview.color_space.into());
    let mut rgba = Vec::with_capacity(linear.as_raw().len() / 3 * 4);
    for pixel in linear.as_raw().as_chunks::<3>().0 {
        for row in to_srgb {
            let value = row[0] * pixel[0] + row[1] * pixel[1] + row[2] * pixel[2];
            rgba.push((foveonic::preview::encode_sample(TiffColorSpace::Srgb, value) >> 8) as u8);
        }
        rgba.push(u8::MAX);
    }
    let ranges = ranges.get_ref();
    Ok(Thumbnail {
        width: linear.width(),
        height: linear.height(),
        rotation: preview.rotation,
        rgba,
        fetches: ranges.fetches,
        fetched_bytes: ranges.fetched_bytes as f64,
    })
}

fn start() -> Result<()> {
    let began = Instant::now();
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::BROWSER_WEBGPU,
        ..Default::default()
    });
    let canvas = PAGE
        .with_borrow_mut(|page| page.canvas.take())
        .ok_or("no canvas")?;
    let surface = instance.create_surface(wgpu::SurfaceTarget::OffscreenCanvas(canvas))?;
    let adapter = foveonic::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: Some(&surface),
        force_fallback_adapter: false,
    }))?;
    let limits = adapter.limits();
    note(
        "limits",
        serde_json::json!({
            "max_storage_buffer_binding_size": limits.max_storage_buffer_binding_size,
            "max_buffer_size": limits.max_buffer_size,
            "max_storage_buffers_per_shader_stage": limits.max_storage_buffers_per_shader_stage,
            "max_texture_dimension_2d": limits.max_texture_dimension_2d,
            "max_compute_workgroups_per_dimension": limits.max_compute_workgroups_per_dimension,
            "max_bindings_per_bind_group": limits.max_bindings_per_bind_group,
        }),
    );
    let (device, queue) = foveonic::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("Foveonic web spike"),
        required_limits: limits,
        ..Default::default()
    }))?;
    note("device_ms", milliseconds(began));
    // Validation failures otherwise leave silent, wrong pixels.
    device.on_uncaptured_error(Box::new(|error| {
        PAGE.with_borrow_mut(|page| {
            let errors = page
                .report
                .entry("gpu_errors")
                .or_insert_with(|| serde_json::Value::Array(Vec::new()));
            if let Some(errors) = errors.as_array_mut() {
                if errors.len() < MAX_REPORTED_GPU_ERRORS {
                    errors.push(error.to_string().into());
                }
            }
        })
    }));
    let surface_format = surface.get_capabilities(&adapter).formats[0];
    let pipeline = present_pipeline(&device, surface_format);
    let info = adapter.get_info();
    note(
        "adapter",
        format!("{} ({:?})", info.name, info.backend).into(),
    );

    let kernels = Instant::now();
    let mut profile = Profile::new(Mode::Wall);
    let engine =
        Engine::from_device_with_progress(device, queue, info.name, &mut profile, |_, _| {})?;
    note("engine_ms", milliseconds(kernels));
    note("engine_timings", timings(&profile));
    PAGE.with_borrow_mut(|page| {
        page.app = Some(App {
            engine,
            surface,
            surface_format,
            pipeline,
            photo: None,
        })
    });
    Ok(())
}

fn load() -> Result<()> {
    let file = PAGE
        .with_borrow_mut(|page| page.input.take())
        .ok_or("no input file")?;
    with_app(|app| {
        // Release the previous photograph before reading the next one.
        app.photo = None;
        let began = Instant::now();
        let mut ranges = FileRanges::open(file)?;
        let mut bytes = vec![0; ranges.length as usize];
        for chunk in bytes.chunks_mut(LOAD_CHUNK_BYTES) {
            ranges.read_exact(chunk)?;
        }
        note("read_ms", milliseconds(began));
        let began = Instant::now();
        let source = Source::from_bytes(bytes)?;
        note("decode_ms", milliseconds(began));
        note(
            "decode_timings",
            source
                .load_timings()
                .iter()
                .map(|timing| serde_json::json!([timing.stage, timing.milliseconds]))
                .collect(),
        );
        let metadata = &source.metadata;
        let settings = Settings::new(
            &metadata.recorded_white_balance()?,
            &metadata.recorded_color_mode()?,
        );
        PAGE.with_borrow_mut(|page| page.settings = settings);
        note(
            "photo",
            serde_json::json!({
                "model": metadata.properties.get("CAMMODEL"),
                "extent": [metadata.width, metadata.height],
                "white_balance_presets": metadata.white_balance_presets(),
                "color_mode_presets": metadata.color_mode_presets(),
                "source_bytes": source.retained_source_bytes(),
            }),
        );
        app.photo = Some(NativePhoto::new(source));
        Ok(())
    })
}

/// The working scale that fills the available pixels without visible enlargement.
fn display_scale(photo: &NativePhoto, settings: &Settings, bounds: [u32; 2]) -> Result<Scale> {
    let metadata = photo.metadata();
    let native = foveonic::render::native_extent(metadata)?;
    let [left, top, right, bottom] = settings.crop.pixels(settings.rotation.extent(native));
    let shown = [(right - left).max(1), (bottom - top).max(1)];
    let density = (bounds[0] as f32 / shown[0] as f32).min(bounds[1] as f32 / shown[1] as f32);
    // Classic's coarsest grid is a quarter.
    let smallest = ControlCapabilities::from_family(metadata.processing_family()?).thumb_scale();
    Ok([8, 4, 2]
        .into_iter()
        .find(|divisor| density * *divisor as f32 <= MAX_DISPLAY_UPSCALE)
        .map_or(Scale::NATIVE, |divisor| {
            Scale::new(divisor.min(smallest.divisor())).unwrap()
        }))
}

/// Render the final image at one working scale, reusing the photo's checkpoints.
fn render_final(
    app: &mut App,
    mut settings: Settings,
    scale: Scale,
    profile: &mut Profile,
) -> Result<RenderedImage> {
    let photo = app.photo.as_mut().ok_or("no photograph loaded")?;
    settings.working_scale = scale;
    let artifact = app
        .engine
        .render_native_photo(photo, &settings, &["final"], || false, profile)?
        .and_then(|mut artifacts| artifacts.pop())
        .ok_or("missing final image")?;
    let Content::Image(image) = artifact.content else {
        return Err("final output is not an image".into());
    };
    Ok(*image)
}

fn render() -> Result<()> {
    with_app(|app| {
        let began = Instant::now();
        let mut profile = Profile::new(Mode::Wall);
        let (settings, bounds) = PAGE.with_borrow(|page| (page.settings.clone(), page.bounds));
        let scale = display_scale(
            app.photo.as_ref().ok_or("no photograph loaded")?,
            &settings,
            bounds,
        )?;
        let image = render_final(app, settings, scale, &mut profile)?;
        note("render_ms", milliseconds(began));
        note("render_timings", timings(&profile));
        note("working_scale", scale.divisor().into());
        note("image_extent", serde_json::json!(image.view().extent));
        present(app, &image)
    })
}

fn present(app: &App, image: &RenderedImage) -> Result<()> {
    let began = Instant::now();
    let [width, height] = image.view().extent;
    let bounds = PAGE.with_borrow(|page| page.bounds);
    let scale = (bounds[0] as f32 / width as f32).min(bounds[1] as f32 / height as f32);
    let extent = [
        ((width as f32 * scale) as u32).max(1),
        ((height as f32 * scale) as u32).max(1),
    ];
    let device = app.engine.device();
    // Configuring resizes and clears the canvas. Nothing below waits, so the
    // new frame replaces the old one without a blank between them.
    app.surface.configure(
        device,
        &wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: app.surface_format,
            width: extent[0],
            height: extent[1],
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            view_formats: vec![],
        },
    );
    let view = app
        .engine
        .view_texture(image, Some(extent), &mut Profile::default())?;
    let Space::ToneMappedRgb(space) = image.description().space else {
        return Err("presentation requires tone-mapped RGB".into());
    };
    let matrix = TiffColorSpace::Srgb.transform(space);
    let uniform = wgpu::util::DeviceExt::create_buffer_init(
        device,
        &wgpu::util::BufferInitDescriptor {
            label: Some("Display transform"),
            contents: bytemuck::cast_slice(&matrix),
            usage: wgpu::BufferUsages::UNIFORM,
        },
    );
    let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Present"),
        layout: &app.pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &view.texture().create_view(&Default::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: uniform.as_entire_binding(),
            },
        ],
    });
    let frame = app.surface.get_current_texture()?;
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Present"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &frame.texture.create_view(&Default::default()),
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&app.pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..3, 0..1);
    }
    app.engine.queue().submit([encoder.finish()]);
    frame.present();
    note("present_ms", milliseconds(began));
    note("view_extent", serde_json::json!(extent));
    Ok(())
}

fn export() -> Result<()> {
    with_app(|app| {
        let began = Instant::now();
        let mut profile = Profile::new(Mode::Wall);
        // The displayed image may be reduced, so the export renders at full size.
        let settings = PAGE.with_borrow(|page| page.settings.clone());
        let image = render_final(app, settings, Scale::NATIVE, &mut profile)?;
        note("export_render_ms", milliseconds(began));
        // The browser sink ignores this name; the page chooses the download name.
        app.engine.write_image(
            &image,
            std::path::Path::new("export.jpg"),
            Format::Jpeg,
            Default::default(),
            &mut profile,
        )?;
        note("export_ms", milliseconds(began));
        note("export_timings", timings(&profile));
        Ok(())
    })
}

fn present_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Present"),
        source: wgpu::ShaderSource::Wgsl(PRESENT_SHADER.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Present"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertex"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment"),
            targets: &[Some(format.into())],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}
