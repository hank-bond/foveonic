//! Reports how this host can present a window's colors and shows saturated test patches, independently of photographic processing.

#[cfg(any(linux, windows))]
mod profile;
#[cfg(linux)]
mod wayland;
#[cfg(windows)]
mod win32;
#[cfg(linux)]
mod x11;

use eframe::{egui, egui_wgpu, wgpu};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};
use serde_json::{json, Value};

/// Surface choice: unset keeps egui's default sRGB surface, `scrgb` asks for
/// RGBA16Float in linear extended sRGB and `extended-srgb` for RGBA16Float in
/// encoded extended sRGB.
const SURFACE: &str = "FOVEONIC_PROBE_SURFACE";
/// Wayland only: `scrgb` or `srgb` attaches that description to the window
/// after the report.
#[cfg(linux)]
const WAYLAND_TAG: &str = "FOVEONIC_PROBE_WAYLAND_TAG";
/// A file that receives the JSON report.
const REPORT_FILE: &str = "FOVEONIC_PROBE_REPORT";
/// Closes the window after this many milliseconds.
const EXIT_MS: &str = "FOVEONIC_DISPLAY_PROBE_EXIT_MS";
const ROWS: &str = "Rows: sRGB colors, Adobe RGB colors kept, the same Adobe RGB colors clipped to sRGB, neutral ramp.";
const READING: &str = "Rows 2 and 3 differ only where presentation keeps colors outside sRGB and the display shows them. \
    Compare row 1 with the same sRGB colors in a color-managed viewer. \
    If it looks more saturated here, nothing converts this window to the monitor profile.";
/// The window is mapped and placed on its monitor by then.
const REPORT_DELAY: std::time::Duration = std::time::Duration::from_secs(1);
const REDRAW: std::time::Duration = std::time::Duration::from_millis(50);

struct Probe {
    began: web_time::Instant,
    exit_after: Option<std::time::Duration>,
    presentation: Value,
    report: Option<String>,
    #[cfg(linux)]
    wayland: Option<Result<wayland::Session, String>>,
}
struct Paint;
struct Resources(wgpu::RenderPipeline);
impl egui_wgpu::CallbackTrait for Paint {
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        pass.set_pipeline(&resources.get::<Resources>().unwrap().0);
        pass.draw(0..3, 0..1);
    }
}

impl Probe {
    fn new(
        cc: &eframe::CreationContext<'_>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let rs = cc
            .wgpu_render_state
            .as_ref()
            .ok_or("missing display device")?;
        // scRGB takes linear values, and wgpu's Auto picks it for RGBA16Float.
        let linear_space = match rs.surface_color_space {
            wgpu::SurfaceColorSpace::ExtendedSrgbLinear => true,
            wgpu::SurfaceColorSpace::Auto => rs.target_format == wgpu::TextureFormat::Rgba16Float,
            _ => false,
        };
        // An sRGB attachment encodes in hardware.
        let encoded = !rs.target_format.has_srgb_suffix() && !linear_space;
        let shader = rs
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Presentation probe"),
                source: wgpu::ShaderSource::Wgsl(include_str!("patches.wgsl").into()),
            });
        let constants = [("encoded", if encoded { 1.0 } else { 0.0 })];
        let pipeline = rs
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Presentation probe"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    targets: &[Some(rs.target_format.into())],
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &constants,
                        ..Default::default()
                    },
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        rs.renderer
            .write()
            .callback_resources
            .insert(Resources(pipeline));
        Ok(Self {
            began: web_time::Instant::now(),
            exit_after: std::env::var(EXIT_MS)
                .ok()
                .and_then(|s| s.parse().ok())
                .map(std::time::Duration::from_millis),
            presentation: presentation(rs, cc, encoded),
            report: None,
            #[cfg(linux)]
            wayland: None,
        })
    }

    fn report(&mut self, frame: &eframe::Frame) -> Value {
        let window = frame.window_handle().map(|h| h.as_raw());
        let windowing = match &window {
            Ok(RawWindowHandle::Wayland(_)) => "wayland",
            Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) => "x11",
            Ok(RawWindowHandle::Win32(_)) => "win32",
            Ok(RawWindowHandle::AppKit(_)) => "appkit",
            _ => "other",
        };
        let environment: serde_json::Map<String, Value> = [
            "XDG_SESSION_TYPE",
            "XDG_CURRENT_DESKTOP",
            "WAYLAND_DISPLAY",
            "DISPLAY",
        ]
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), std::env::var(name).ok()?.into())))
        .collect();
        json!({
            "target": target(),
            "windowing": windowing,
            "environment": environment,
            "presentation": self.presentation,
            "host": self.host(window.ok()),
        })
    }

    #[cfg(windows)]
    fn host(&mut self, window: Option<RawWindowHandle>) -> Value {
        match window {
            Some(RawWindowHandle::Win32(handle)) => win32::report(handle.hwnd.get()),
            _ => Value::Null,
        }
    }

    #[cfg(linux)]
    fn host(&mut self, _: Option<RawWindowHandle>) -> Value {
        let wayland = self.wayland.as_mut().map(|session| match session {
            Ok(session) => session.report(),
            Err(error) => json!({"error": error}),
        });
        json!({
            "wayland": wayland,
            "x11": std::env::var_os("DISPLAY").map(|_| x11::report()),
        })
    }

    #[cfg(not(any(windows, linux)))]
    fn host(&mut self, _: Option<RawWindowHandle>) -> Value {
        Value::Null
    }

    fn publish(&mut self, report: &Value) {
        let text = serde_json::to_string_pretty(report).unwrap_or_default();
        println!("{text}");
        if let Some(path) = std::env::var_os(REPORT_FILE) {
            if let Err(error) = std::fs::write(&path, &text) {
                eprintln!("presentation probe: cannot write the report: {error}");
            }
        }
        self.report = Some(text);
    }
}

fn target() -> &'static str {
    if cfg!(macos) {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else if cfg!(linux) {
        "linux"
    } else {
        "other"
    }
}

/// A guest session on the window's Wayland connection, or None on other
/// windowing systems.
#[cfg(linux)]
fn wayland_session(frame: &eframe::Frame) -> Option<Result<wayland::Session, String>> {
    let window = frame.window_handle().ok()?.as_raw();
    let display = frame.display_handle().ok()?.as_raw();
    let (RawWindowHandle::Wayland(w), raw_window_handle::RawDisplayHandle::Wayland(d)) =
        (window, display)
    else {
        return None;
    };
    // SAFETY: eframe drops the app, and with it this session, inside its
    // event loop, while the window's wl_display and wl_surface still exist.
    Some(
        unsafe { wayland::Session::new(d.display.as_ptr(), w.surface.as_ptr()) }
            .map_err(|e| e.to_string()),
    )
}

/// The adapter, the surface configuration egui chose, and every format and
/// color space the window's surface offers.
fn presentation(
    rs: &egui_wgpu::RenderState,
    window: &(impl HasWindowHandle + HasDisplayHandle),
    encoded: bool,
) -> Value {
    let info = rs.adapter.get_info();
    // A second surface for the same macOS view would add another Metal layer.
    let capabilities = (!cfg!(macos)).then(|| {
        // SAFETY: the window outlives this surface, which is dropped here.
        let surface = unsafe {
            rs.instance
                .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::from_window(window).ok()?)
                .ok()?
        };
        Some(surface.get_capabilities(&rs.adapter))
    });
    let formats = capabilities.flatten().map(|c| {
        c.format_capabilities
            .iter()
            .map(|f| {
                let spaces = format!("{:?}", f.color_spaces);
                json!({"format": format!("{:?}", f.format), "color_spaces": spaces})
            })
            .collect::<Vec<_>>()
    });
    json!({
        "adapter": {
            "name": info.name,
            "backend": format!("{:?}", info.backend),
            "device_type": format!("{:?}", info.device_type),
            "driver": info.driver,
            "driver_info": info.driver_info,
        },
        "requested": std::env::var(SURFACE).unwrap_or_else(|_| "default".into()),
        "format": format!("{:?}", rs.target_format),
        "color_space": format!("{:?}", rs.surface_color_space),
        "shader_encodes_srgb": encoded,
        "surface_formats": formats,
    })
}

impl eframe::App for Probe {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if self.report.is_none() && self.began.elapsed() >= REPORT_DELAY {
            #[cfg(linux)]
            {
                self.wayland = wayland_session(frame);
            }
            let report = self.report(frame);
            self.publish(&report);
            // Tagging can end the window's connection, so the report above is
            // published first and this second document follows it.
            #[cfg(linux)]
            if let Ok(tag) = std::env::var(WAYLAND_TAG) {
                let tagged = match self.wayland.as_mut() {
                    Some(Ok(session)) => session.tag(&tag),
                    _ => json!({"error": "no Wayland session"}),
                };
                self.publish(&json!({"report": report, "tagged": tagged}));
            }
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Presentation probe");
            ui.label(ROWS);
            ui.label(READING);
            let height = ui.available_height() * 0.5;
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), height),
                egui::Sense::hover(),
            );
            ui.painter()
                .add(egui_wgpu::Callback::new_paint_callback(rect, Paint));
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.monospace(self.report.as_deref().unwrap_or("Collecting report..."));
            });
        });
        if self
            .exit_after
            .is_some_and(|after| self.began.elapsed() >= after)
        {
            ui.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.exit_after.is_some() || self.report.is_none() {
            ui.request_repaint_after(REDRAW);
        }
    }
}

fn main() -> eframe::Result {
    let isolation =
        tempfile::tempdir().map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
    let mut wgpu_options = egui_wgpu::WgpuConfiguration::default();
    match std::env::var(SURFACE).as_deref() {
        Ok("scrgb") => {
            wgpu_options.preferred_framebuffer_format = Some(wgpu::TextureFormat::Rgba16Float);
            wgpu_options.preferred_color_space = wgpu::SurfaceColorSpace::ExtendedSrgbLinear;
        }
        Ok("extended-srgb") => {
            wgpu_options.preferred_framebuffer_format = Some(wgpu::TextureFormat::Rgba16Float);
            wgpu_options.preferred_color_space = wgpu::SurfaceColorSpace::ExtendedSrgb;
        }
        Ok(other) => {
            return Err(eframe::Error::AppCreation(
                format!("{SURFACE}={other}: use scrgb or extended-srgb").into(),
            ))
        }
        Err(_) => {}
    }
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        persistence_path: Some(isolation.path().join("app.ron")),
        viewport: egui::ViewportBuilder::default()
            .with_app_id("foveonic-presentation-probe")
            .with_inner_size([1000., 700.]),
        wgpu_options: egui_wgpu::WgpuConfiguration {
            // The app's own instance: DX12 with its packaged compiler on Windows.
            wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(egui_wgpu::WgpuSetupCreateNew {
                #[cfg(windows)]
                instance_descriptor: foveonic::gpu_instance_descriptor(),
                ..egui_wgpu::WgpuSetupCreateNew::without_display_handle()
            }),
            ..wgpu_options
        },
        ..Default::default()
    };
    eframe::run_native(
        "Foveonic presentation probe",
        options,
        Box::new(|cc| Ok(Box::new(Probe::new(cc)?))),
    )
}
