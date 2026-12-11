//! Starts the interface in a browser page, and receives the files and folders the page chose.

use eframe::{egui, egui_wgpu, wgpu};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use wasm_bindgen::prelude::*;

const CANVAS_ID: &str = "foveonic";
/// The page function that opens its folder picker.
const PAGE_PICKER: &str = "foveonicPickFolder";
/// eframe's browser painter reports no paint stages. The page placed the
/// canvas before starting the module, so startup need not wait for a present.
pub const REPORTS_PRESENT: bool = false;

thread_local! {
    static CHOSEN: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    // The interface draws only on demand, so a choice from the page asks for a frame.
    static CONTEXT: RefCell<Option<egui::Context>> = const { RefCell::new(None) };
}

/// The page registers each chosen file before announcing its folder.
#[wasm_bindgen]
pub fn register_file(path: String, file: JsValue, length: f64, modified_milliseconds: f64) {
    foveonic::platform::page::register(
        PathBuf::from(path),
        foveonic::platform::page::Chosen {
            handle: foveonic::platform::page::add_file(file),
            length: length as u64,
            modified_milliseconds: modified_milliseconds as u64,
        },
    );
}
#[wasm_bindgen]
pub fn folder_chosen(path: String) {
    let path = PathBuf::from(path);
    foveonic::platform::page::register_folder(path.clone());
    CHOSEN.set(Some(path));
    CONTEXT.with_borrow(|context| {
        if let Some(context) = context {
            context.request_repaint();
        }
    });
}
pub fn take_chosen_folder() -> Option<PathBuf> {
    CHOSEN.take()
}

/// Where the page keeps recipes and ratings, which it tells when files are chosen.
#[wasm_bindgen]
pub fn records() -> JsValue {
    foveonic::platform::page::RECORDS.with(JsValue::clone)
}

/// The version with its commit, which the page shows in its title.
#[wasm_bindgen]
pub fn version() -> String {
    foveonic::support::version_label()
}

/// Checks drive the page through the controls the interface observes.
#[wasm_bindgen]
pub fn observe_controls() {
    crate::automation::enable();
}
/// The controls drawn in the last frame, as JSON, once `observe_controls` has run.
#[wasm_bindgen]
pub fn controls() -> Option<String> {
    crate::automation::snapshot().map(|snapshot| serde_json::to_string(&snapshot).unwrap())
}
/// The most system memory the build may use, which a check compares with the heap.
#[wasm_bindgen]
pub fn memory_limit_bytes() -> Option<f64> {
    foveonic::platform::CAPABILITIES
        .cpu_memory_bytes
        .map(|bytes| bytes as f64)
}

/// Page storage is keyed by path, so any stable folder name serves.
pub fn storage_directory() -> Option<PathBuf> {
    Some(Path::new("/").join(crate::preferences::APP_ID))
}

/// The page answers later, so this returns nothing and the choice arrives
/// through `take_chosen_folder`.
pub fn pick_folder(_title: &str, _start: Option<&Path>) -> Option<PathBuf> {
    let picker = js_sys::Reflect::get(&js_sys::global(), &PAGE_PICKER.into())
        .ok()
        .and_then(|value| value.dyn_into::<js_sys::Function>().ok());
    if let Some(picker) = picker {
        let _ = picker.call0(&JsValue::NULL);
    }
    None
}

/// Exports go to the browser's downloads, which a page cannot choose a folder within.
pub fn pick_destination(_title: &str, _start: Option<&Path>) -> Option<PathBuf> {
    Some(PathBuf::from(foveonic::platform::files::DOWNLOADS))
}

/// Noise calibration chooses files natively only.
pub fn pick_files(_filter: &str, _extensions: &[&str]) -> Option<Vec<PathBuf>> {
    None
}

/// The browser converts the canvas itself, so it has no display profile to choose.
pub fn pick_file(_filter: &str, _extensions: &[&str]) -> Option<PathBuf> {
    None
}

pub fn main() {
    foveonic::platform::page::attach_page();
    console_error_panic_hook::set_once();
    let began = web_time::Instant::now();
    let observations = crate::startup::Observations::new(began);
    let setup = egui_wgpu::WgpuSetupCreateNew {
        instance_descriptor: foveonic::gpu_instance_descriptor(),
        device_descriptor: Arc::new(|adapter| wgpu::DeviceDescriptor {
            label: Some("Shared GUI/image device"),
            required_features: foveonic::gpu_device_features(adapter.features()),
            required_limits: adapter.limits(),
            ..Default::default()
        }),
        ..egui_wgpu::WgpuSetupCreateNew::without_display_handle()
    };
    let queue_order = crate::display::QueueOrder::default();
    let final_pass = crate::display::FinalPass::default();
    let options = eframe::WebOptions {
        wgpu_options: crate::display::configure(
            egui_wgpu::WgpuConfiguration {
                wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(setup),
                ..Default::default()
            },
            &queue_order,
            &final_pass,
        ),
        ..Default::default()
    };
    wasm_bindgen_futures::spawn_local(async move {
        let canvas = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.get_element_by_id(CANVAS_ID))
            .and_then(|element| element.dyn_into::<web_sys::HtmlCanvasElement>().ok())
            .expect("the page has no interface canvas");
        let started = eframe::WebRunner::new()
            .start(
                canvas,
                options,
                Box::new(move |creation| {
                    CONTEXT.set(Some(creation.egui_ctx.clone()));
                    let capture = crate::startup::Capture::new(observations.clone())?;
                    Ok(Box::new(crate::startup::Startup::new(
                        creation,
                        None,
                        capture,
                        observations,
                        egui::ViewportBuilder::default(),
                        queue_order,
                        final_pass,
                        crate::smoke::Smoke::from_env(),
                    )?))
                }),
            )
            .await;
        if let Err(error) = started {
            web_sys::console::error_1(&error);
        }
    });
}
