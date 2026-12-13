//! Starts the interface in a native window, and asks for folders and files through native dialogs.

use crate::{display, preferences, smoke, startup, support, timing};
use eframe::{egui, egui_wgpu, wgpu};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Startup waits for the first present before preparing the engine.
pub const REPORTS_PRESENT: bool = true;

/// Where the application keeps its own files. Smoke runs use their own folder.
pub fn storage_directory() -> Option<PathBuf> {
    std::env::var_os("FOVEONIC_GUI_SMOKE_DIR")
        .map(PathBuf::from)
        .or_else(foveonic::shared_settings::storage_directory)
}

/// Native folders open from a dialog or the command line, never from a page.
pub fn take_chosen_folder() -> Option<PathBuf> {
    None
}

/// Choose a folder of photographs to open.
pub fn pick_folder(title: &str, start: Option<&Path>) -> Option<PathBuf> {
    dialog(title, start).pick_folder()
}

/// Choose a folder to write into.
pub fn pick_destination(title: &str, start: Option<&Path>) -> Option<PathBuf> {
    dialog(title, start).pick_folder()
}

pub fn pick_files(filter: &str, extensions: &[&str]) -> Option<Vec<PathBuf>> {
    rfd::FileDialog::new()
        .add_filter(filter, extensions)
        .pick_files()
}

pub fn pick_file(filter: &str, extensions: &[&str]) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(filter, extensions)
        .pick_file()
}

fn dialog(title: &str, start: Option<&Path>) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new().set_title(title);
    match start {
        Some(start) => dialog.set_directory(start),
        None => dialog,
    }
}

pub fn main() -> std::process::ExitCode {
    support::initialize();
    let result = run();
    if let Err(error) = &result {
        foveonic::support::report_error("application.run", error, Default::default());
        let message = format!(
            "{error}\n\nSupport logs: {}",
            support::log_directory().display()
        );
        #[cfg(windows)]
        show_startup_error(&message);
        #[cfg(not(windows))]
        eprintln!("{message}");
    }
    let success = result.is_ok() && !support::startup_failed();
    support::shutdown(success);
    if success {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

#[cfg(windows)]
fn show_startup_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let text: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = "Foveonic".encode_utf16().chain(Some(0)).collect();
    // The pointers remain valid for the duration of this synchronous call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn run() -> eframe::Result {
    let startup_began = web_time::Instant::now();
    timing::configure().map_err(eframe::Error::AppCreation)?;
    let mut path = None;
    let mut display = None;
    let invalid = |message: String| {
        eframe::Error::AppCreation(
            std::io::Error::new(std::io::ErrorKind::InvalidInput, message).into(),
        )
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" => {
                println!("foveonic-gui [--display MONITOR] [X3F_OR_FOLDER]");
                return Ok(());
            }
            "--display" => {
                display = Some(
                    args.next()
                        .ok_or_else(|| invalid("--display needs a monitor name".into()))?,
                );
            }
            _ => {
                if path.is_some() || arg.starts_with('-') {
                    return Err(invalid(format!("Unexpected argument: {arg}")));
                }
                path = Some(PathBuf::from(arg));
            }
        }
    }
    super::monitor::request(display);
    let startup_observations = startup::Observations::new(startup_began);
    // Only test runs fail a slow startup: a person's slow first launch, such
    // as shader compiling on integrated graphics, must be allowed to finish.
    let _watch = std::env::var_os("FOVEONIC_GUI_SMOKE_DIR")
        .is_some()
        .then(|| startup::watch(startup_observations.clone()));
    foveonic::support::update_context(
        "startup_request",
        serde_json::json!({"source":path.as_deref().map(|path|path.to_string_lossy())}),
    );
    startup_observations.record(
        "startup.entry_to_arguments",
        startup_began,
        web_time::Instant::now(),
    );
    let startup_capture = startup::Capture::new(startup_observations.clone())
        .map_err(|error| eframe::Error::AppCreation(error.into()))?;
    let options_began = web_time::Instant::now();
    let setup = egui_wgpu::WgpuSetupCreateNew {
        #[cfg(windows)]
        instance_descriptor: foveonic::gpu_instance_descriptor(),
        device_descriptor: Arc::new(|adapter| wgpu::DeviceDescriptor {
            label: Some("Shared GUI/image device"),
            required_features: foveonic::gpu_device_features(adapter.features()),
            required_limits: adapter.limits(),
            memory_hints: foveonic::gpu_memory_hints(&adapter.get_info()),
            ..Default::default()
        }),
        ..egui_wgpu::WgpuSetupCreateNew::without_display_handle()
    };
    let background = std::env::var_os("FOVEONIC_GUI_SCENARIO_BACKGROUND").is_some();
    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id(preferences::DESKTOP_ID)
        .with_inner_size(if smoke::screenshot_active() {
            smoke::screenshot_recipe().window_size
        } else {
            [1440., 1000.]
        })
        .with_min_inner_size([1000., 600.]);
    // macOS takes the Dock icon, with its dark appearance, from the app bundle.
    // An empty icon tells eframe not to replace it with egui's own.
    #[cfg(macos)]
    {
        viewport = viewport.with_icon(egui::IconData::default());
    }
    #[cfg(not(macos))]
    {
        viewport = viewport.with_icon(crate::icon::window_icon());
    }
    if background {
        viewport = viewport
            .with_active(false)
            .with_window_level(egui::WindowLevel::AlwaysOnBottom);
    }
    #[cfg(macos)]
    let event_loop_builder = background.then(|| {
        Box::new(|builder: &mut eframe::EventLoopBuilder<_>| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_activate_ignoring_other_apps(false);
        }) as eframe::EventLoopBuilderHook
    });
    #[cfg(not(macos))]
    let event_loop_builder = None;
    let workspace_viewport = Arc::new(foveonic::platform::sync::Mutex::new(None));
    let queue_order = display::QueueOrder::default();
    let final_pass = display::FinalPass::default();
    let smoke = smoke::Smoke::from_env();
    // Reused slider correctness sessions do not measure display cadence.
    // Skipping vsync removes idle wait between injected drag and UI-transition
    // frames while still running every frame's render and surface presentation.
    let present_mode = if smoke.as_ref().is_some_and(smoke::Smoke::is_reused_session) {
        wgpu::PresentMode::AutoNoVsync
    } else {
        wgpu::PresentMode::AutoVsync
    };
    let options = eframe::NativeOptions {
        window_builder: Some({
            let workspace = workspace_viewport.clone();
            Box::new(move |viewport| {
                *workspace.lock().unwrap() = Some(viewport.clone());
                // A window on a requested monitor fills it from its first
                // frame, which the compact window's fixed size would prevent.
                if super::monitor::requested().is_some() {
                    viewport
                } else {
                    startup::compact_window(viewport)
                }
            })
        }),
        renderer: eframe::Renderer::Wgpu,
        // eframe would otherwise name its storage folder after the window ID.
        persistence_path: storage_directory().map(|d| d.join("app.ron")),
        viewport,
        event_loop_builder,
        wgpu_options: display::configure(
            egui_wgpu::WgpuConfiguration {
                surface: egui_wgpu::SurfaceConfig {
                    present_mode,
                    ..egui_wgpu::WgpuConfiguration::default().surface
                },
                wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(setup),
                on_paint_stage: Some({
                    let observations = startup_observations.clone();
                    Arc::new(move |value| observations.paint(value))
                }),
                on_surface_status: {
                    let observations = startup_observations.clone();
                    let upstream = egui_wgpu::WgpuConfiguration::default().on_surface_status;
                    Arc::new(move |status| {
                        observations.surface_status(status);
                        upstream(status)
                    })
                },
                on_setup_stage: timing::requested_mode().map(|_| {
                    let observations = startup_observations.clone();
                    Arc::new(move |value| observations.setup(value))
                        as Arc<dyn Fn(egui_wgpu::SetupTiming) + Send + Sync>
                }),
                ..Default::default()
            },
            &queue_order,
            &final_pass,
        ),
        ..Default::default()
    };
    startup_observations.record(
        "startup.window_options",
        options_began,
        web_time::Instant::now(),
    );
    foveonic::support::event(
        foveonic::support::Level::Info,
        "startup.graphics",
        "Creating native window and GPU device",
        serde_json::Value::Null,
    );
    eframe::run_native(
        preferences::APP_NAME,
        options,
        Box::new(move |cc| {
            let workspace = workspace_viewport
                .lock()
                .unwrap()
                .take()
                .expect("native workspace viewport");
            Ok(Box::new(startup::Startup::new(
                cc,
                path,
                startup_capture,
                startup_observations,
                workspace,
                queue_order,
                final_pass,
                smoke,
            )?))
        }),
    )
}
