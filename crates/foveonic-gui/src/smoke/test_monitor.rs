//! Moves the display check's window to the test monitor that the job names, such as a virtual monitor, and switches that monitor's Advanced Color modes as a person would in Display settings, switching them off again afterwards.

/// The monitor, by the name the system's display settings show, that the
/// display check runs on. Unset, the window stays where it opens and no mode
/// switches.
const MONITOR_VARIABLE: &str = "FOVEONIC_GUI_SMOKE_MONITOR";

/// The test monitor, which starts with every mode off. Dropping it switches
/// them off again, also when a failed check unwinds. A process killed from
/// outside leaves them, and the next check refuses to start.
pub(super) struct TestMonitor {
    name: String,
    host: host::Monitor,
}

impl TestMonitor {
    /// Moves the window onto the named monitor. `None` when the job names no
    /// monitor.
    pub(super) fn place(window: &eframe::Frame) -> Option<Self> {
        let name = std::env::var(MONITOR_VARIABLE).ok()?;
        let host = host::Monitor::place(window, &name)
            .unwrap_or_else(|error| panic!("placing the window on {name:?}: {error}"));
        Some(Self { name, host })
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn holds(&self, window: &eframe::Frame) -> bool {
        self.host.holds(window)
    }

    /// Switches the mode that `step` names, if any.
    pub(super) fn apply(&mut self, step: &str) {
        let switched = match step {
            "color-mode-wcg" => self.host.set_mode(host::Mode::Wcg, true),
            "color-mode-sdr" => self.host.set_mode(host::Mode::Wcg, false),
            "color-mode-hdr" => self.host.set_mode(host::Mode::Hdr, true),
            "color-mode-restored" => self.host.switch_off(),
            _ => Ok(()),
        };
        switched.unwrap_or_else(|error| panic!("{step} on {:?}: {error}", self.name));
    }
}

impl Drop for TestMonitor {
    fn drop(&mut self) {
        let _ = self.host.switch_off();
    }
}

#[cfg(windows)]
mod host {
    use crate::display::win32;
    pub use win32::ColorMode as Mode;

    /// HDR first: it overrides Auto Color Management.
    const MODES: [Mode; 2] = [Mode::Hdr, Mode::Wcg];

    pub struct Monitor {
        monitor: isize,
    }

    impl Monitor {
        /// Refuses a monitor with a mode on, which the check could not tell
        /// from its own switch and would leave off.
        pub fn place(window: &eframe::Frame, name: &str) -> Result<Self, String> {
            let monitor = win32::monitor_named(name).map_err(|error| {
                format!("{error}; scripts/setup_tests.py --virtual-display installs one")
            })?;
            for mode in MODES {
                if win32::color_mode_enabled(monitor, mode)? {
                    return Err(format!("{mode:?} is on; switch it off in Display settings"));
                }
            }
            crate::display::move_window(window, monitor).map_err(|error| error.to_string())?;
            Ok(Self { monitor })
        }

        pub fn holds(&self, window: &eframe::Frame) -> bool {
            crate::display::window_monitor(window).is_ok_and(|monitor| monitor == self.monitor)
        }

        pub fn set_mode(&self, mode: Mode, enabled: bool) -> Result<(), String> {
            win32::set_color_mode(self.monitor, mode, enabled)
        }

        pub fn switch_off(&self) -> Result<(), String> {
            // Both are attempted, even when the first fails.
            let switched: Vec<_> = MODES
                .into_iter()
                .map(|mode| self.set_mode(mode, false))
                .collect();
            switched.into_iter().collect()
        }
    }
}

#[cfg(not(windows))]
mod host {
    #[derive(Clone, Copy)]
    pub enum Mode {
        Hdr,
        Wcg,
    }

    pub struct Monitor;

    impl Monitor {
        pub fn place(_: &eframe::Frame, _: &str) -> Result<Self, String> {
            Err("test monitors are Windows-only".into())
        }

        pub fn holds(&self, _: &eframe::Frame) -> bool {
            false
        }

        pub fn set_mode(&self, _: Mode, _: bool) -> Result<(), String> {
            Ok(())
        }

        pub fn switch_off(&self) -> Result<(), String> {
            Ok(())
        }
    }
}
