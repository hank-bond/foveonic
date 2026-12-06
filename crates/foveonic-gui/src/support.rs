//! Starts support reporting before graphics, forwards dependency warnings into the same history and saves it once at exit.

use foveonic::support;
#[cfg(not(target_arch = "wasm32"))]
use foveonic::support::Config;
use serde_json::json;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

static STARTUP_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn startup_failure(message: &str) {
    if !STARTUP_FAILED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        foveonic::support::event(
            foveonic::support::Level::Error,
            "startup.failed",
            message,
            json!({"capture_site":"startup result delivery","origin_details":"See worker failure report or panic record"}),
        );
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub fn startup_failed() -> bool {
    STARTUP_FAILED.load(std::sync::atomic::Ordering::Relaxed)
}

// The startup watch can end the process, so it shuts support down here too.
#[cfg(not(target_arch = "wasm32"))]
static RUNTIME: foveonic::platform::sync::Mutex<Option<foveonic::support::Application>> =
    foveonic::platform::sync::Mutex::new(None);

#[cfg(not(target_arch = "wasm32"))]
pub fn initialize() {
    let runtime = foveonic::support::start_application(Config {
        directory: directory(),
        application: crate::preferences::APP_NAME.into(),
        version: foveonic::support::version_label(),
        initial_context: json!({"application_kind":"gui","build":foveonic::support::build_identity(),
            "system":{"status":"pending","os_family":std::env::consts::OS,"architecture":std::env::consts::ARCH},
            "gpu":{"status":"not selected"},"preferences":{"status":"not loaded"}}),
    });
    *RUNTIME.lock().unwrap() = Some(runtime);
}

/// Valid until shutdown, which only the end of `main` or a failing startup reaches.
#[cfg(not(target_arch = "wasm32"))]
pub fn log_directory() -> PathBuf {
    RUNTIME
        .lock()
        .unwrap()
        .as_ref()
        .map(|runtime| runtime.log_directory())
        .unwrap_or_default()
}

pub fn operation_id(component: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("{component}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Logging must not make a valid native filename fail JSON serialization.
pub fn path(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn directory() -> PathBuf {
    // Automation keeps reports with its isolated, explicitly requested evidence.
    if let Some(path) = std::env::var_os("FOVEONIC_GUI_SMOKE_DIR") {
        return PathBuf::from(path).join("support-logs");
    }
    foveonic::support::default_directory(crate::preferences::APP_ID)
}

pub fn selected_gpu(state: &eframe::egui_wgpu::RenderState) {
    let info = state.adapter.get_info();
    support::update_context(
        "gpu",
        json!({"status":"selected", "name":info.name,
        "vendor":info.vendor,"device":info.device,"device_type":format!("{:?}",info.device_type),
        "backend":format!("{:?}",info.backend),"driver":info.driver,"driver_info":info.driver_info,
        "features":format!("{:?}",state.device.features()), "limits":format!("{:?}",state.device.limits()),
        "shader_compiler":if cfg!(target_os="windows") {"DXC (packaged dynamic libraries)"} else {"backend default"},
        "capacity_source":"See system.gpu_inventory. API allocation limits are separate from physical capacity."}),
    );
}

/// Saves the support history. The lock stays held so a failing startup cannot exit midway.
#[cfg(not(target_arch = "wasm32"))]
pub fn shutdown(success: bool) {
    let mut runtime = RUNTIME.lock().unwrap();
    if let Some(runtime) = runtime.take() {
        runtime.shutdown(success);
    }
}

/// Logs through `report`, saves the support history and exits with a failure,
/// unless `main` is already saving it on its way out.
#[cfg(not(target_arch = "wasm32"))]
pub fn fail_and_exit(report: impl FnOnce()) {
    let mut runtime = RUNTIME.lock().unwrap();
    if let Some(runtime) = runtime.take() {
        report();
        runtime.shutdown(false);
        std::process::exit(1);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn logging_a_non_utf8_path_keeps_the_report_serializable() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        let source = PathBuf::from(OsString::from_vec(b"photo-\xff.x3f".to_vec()));
        let report = json!({"source":path(&source),"operation":"open"});
        assert_eq!(report["source"], "photo-\u{fffd}.x3f");
        assert!(serde_json::to_vec(&report).is_ok());
    }
}
