//! Opens the window in borderless fullscreen on the monitor a launch names, before it first shows, and reports the monitor it is on.

use foveonic::platform::sync::OnceLock;

/// Names the monitor to open on, as `--display` does, for launches whose
/// command line a test runner builds: a host's test wrapper sets it.
const VARIABLE: &str = "FOVEONIC_DISPLAY";

static REQUESTED: OnceLock<Option<String>> = OnceLock::new();

/// Takes the monitor that `--display` named, before the window opens.
pub(super) fn request(name: Option<String>) {
    REQUESTED
        .set(name.or_else(|| std::env::var(VARIABLE).ok()))
        .expect("the monitor is requested once");
}

/// The monitor the launch named, by the name the system gives it.
pub fn requested() -> Option<&'static str> {
    REQUESTED.get().and_then(Option::as_deref)
}

/// Puts the window in borderless fullscreen on the requested monitor. Called
/// before the first paint: eframe shows the window only after it, and Wayland
/// maps a window with its first buffer, so the window never shows elsewhere.
/// Wayland gives clients no position, but it places fullscreen windows on the
/// output they ask for, so this is the one way that works everywhere.
pub fn open_on_requested(frame: &eframe::Frame) -> Result<(), String> {
    let Some(name) = requested() else {
        return Ok(());
    };
    let window = frame.winit_window().ok_or("no native window")?;
    let monitor = named(window, name).ok_or_else(|| {
        // Wayland lists an output once for each time it was announced.
        let names: std::collections::BTreeSet<_> = window
            .available_monitors()
            .filter_map(|monitor| monitor.name())
            .collect();
        let names: Vec<_> = names.into_iter().collect();
        format!("no monitor named {name:?}; monitors: {}", names.join(", "))
    })?;
    window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(Some(monitor))));
    Ok(())
}

/// The monitor the window is on and its outer position and size in physical
/// pixels. Wayland tells clients no position, which is then null.
pub fn current(frame: &eframe::Frame) -> serde_json::Value {
    let Some(window) = frame.winit_window() else {
        return serde_json::Value::Null;
    };
    let position = window.outer_position().ok();
    let size = window.outer_size();
    serde_json::json!({
        "monitor": window.current_monitor().and_then(|monitor| monitor.name()),
        "outer_position": position.map(|position| [position.x, position.y]),
        "outer_size": [size.width, size.height],
    })
}

/// Whether the window is on the requested monitor, where one was requested.
pub fn on_requested(frame: &eframe::Frame) -> Result<(), String> {
    let Some(name) = requested() else {
        return Ok(());
    };
    let window = frame.winit_window().ok_or("no native window")?;
    let current = window.current_monitor();
    if current.is_some() && current == named(window, name) {
        return Ok(());
    }
    let current = current.and_then(|monitor| monitor.name());
    Err(format!("the window is on {current:?}, not {name:?}"))
}

/// The monitor with the system's name `name`. Windows names monitors
/// `\\.\DISPLAYn`, numbered as they were connected, so the friendly name
/// that Display settings shows is matched as well.
fn named(window: &winit::window::Window, name: &str) -> Option<winit::monitor::MonitorHandle> {
    #[cfg(windows)]
    let friendly = crate::display::win32::monitor_named(name).ok();
    window.available_monitors().find(|monitor| {
        #[cfg(windows)]
        {
            use winit::platform::windows::MonitorHandleExtWindows;
            if friendly == Some(monitor.hmonitor()) {
                return true;
            }
        }
        monitor.name().as_deref() == Some(name)
    })
}
