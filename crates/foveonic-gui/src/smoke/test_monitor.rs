//! Moves the display check's window to the test monitor that the job names, such as a virtual monitor, switches that monitor's Advanced Color modes as a person would in Display settings and captures what Windows presents there, switching the modes off again afterwards, also after a run that was killed.

use eframe::egui;
use std::path::PathBuf;

/// The monitor, by the name the system's display settings show, that the
/// display check runs on. On Windows the check moves its window there and
/// switches the monitor's modes. Elsewhere the host places the window.
const MONITOR_VARIABLE: &str = "FOVEONIC_GUI_SMOKE_MONITOR";

fn named() -> Option<String> {
    std::env::var(MONITOR_VARIABLE).ok()
}

/// Names the monitor whose modes a check switched, from before the first
/// switch until they are off again, so the next run switches off what a
/// killed run left on.
fn record_path() -> PathBuf {
    super::display_profile::record_file("display-check-test-monitor.json")
}

/// The test monitor, which starts with every mode off. Dropping it switches
/// them off again, also when a failed check unwinds.
pub(super) struct TestMonitor {
    name: String,
    host: host::Monitor,
}

impl TestMonitor {
    /// Moves the window onto the named monitor. `None` when the job names no
    /// monitor, or the host places the window itself.
    pub(super) fn place(window: &eframe::Frame) -> Option<Self> {
        let name = named().filter(|_| cfg!(windows))?;
        let placed = (|| {
            let host = host::Monitor::find(&name)?;
            // A mode on here is not the check's, which `recover` has put back.
            if host.modes_on()? {
                return Err("a mode is on; switch it off in Display settings".to_string());
            }
            super::display_profile::write_file(&record_path(), name.as_bytes())?;
            host.move_window(window)?;
            Ok(host)
        })();
        let host = placed.unwrap_or_else(|error| panic!("placing the window on {name:?}: {error}"));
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
            "color-mode-wcg" | "color-mode-sdr" => self
                .host
                .set_mode(host::Mode::Wcg, step == "color-mode-wcg"),
            "color-mode-hdr" => self.host.set_mode(host::Mode::Hdr, true),
            "color-mode-restored" => self.host.switch_off(),
            _ => Ok(()),
        };
        switched.unwrap_or_else(|error| panic!("{step} on {:?}: {error}", self.name));
    }

    /// The window's client area as the monitor shows it, scaled so that SDR
    /// white is 1 and encoded as sRGB.
    pub(super) fn capture(&self, window: &eframe::Frame, sdr_white: f32) -> egui::ColorImage {
        self.host
            .capture(window, sdr_white)
            .unwrap_or_else(|error| panic!("capturing {:?}: {error}", self.name))
    }
}

impl Drop for TestMonitor {
    fn drop(&mut self) {
        if self.host.switch_off().is_ok() {
            let _ = std::fs::remove_file(record_path());
        }
    }
}

/// Switches off the modes of the monitor that a killed run left on. Whether
/// there was a record.
#[allow(clippy::disallowed_methods)]
pub(super) fn recover() -> Result<bool, String> {
    let Ok(name) = std::fs::read_to_string(record_path()) else {
        return Ok(false);
    };
    // A monitor that is gone, such as a removed virtual one, has no modes on.
    if let Ok(monitor) = host::Monitor::find(&name) {
        monitor.switch_off()?;
    }
    let _ = std::fs::remove_file(record_path());
    Ok(true)
}

/// Whether a record of modes possibly left on remains.
pub(super) fn pending() -> bool {
    record_path().exists()
}

#[cfg(windows)]
mod host {
    use crate::display::win32::{self, header, wide};
    use eframe::egui;
    use windows::{
        core::Interface,
        Win32::{
            Devices::Display::*,
            Foundation::{HMODULE, HWND, POINT, RECT},
            Graphics::{
                Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
                Direct3D11::*,
                Dxgi::{Common::*, *},
                Gdi::*,
            },
            UI::WindowsAndMessaging::{
                GetClientRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
            },
        },
    };

    /// HDR first: it overrides Auto Color Management.
    const MODES: [Mode; 2] = [Mode::Hdr, Mode::Wcg];
    /// How long one wait for a desktop frame may take.
    const FRAME_TIMEOUT_MS: u32 = 1000;
    /// How far inside the monitor's corner `move_window` puts the window's.
    const WINDOW_INSET_PIXELS: i32 = 40;
    /// `DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE` and `_SET_WCG_STATE`, from
    /// the Windows 11 24H2 SDK.
    const SET_HDR_STATE: i32 = 16;
    const SET_WCG_STATE: i32 = 17;
    /// The `highDynamicRangeUserEnabled` and `wideColorUserEnabled` bits of
    /// the Advanced Color flags.
    const HDR_USER_ENABLED: u32 = 1 << 5;
    const WCG_USER_ENABLED: u32 = 1 << 7;

    /// An Advanced Color mode a person switches on in Display settings.
    #[derive(Clone, Copy, Debug)]
    pub enum Mode {
        Hdr,
        /// Wide color gamut: Auto Color Management.
        Wcg,
    }

    impl Mode {
        fn user_enabled_flag(self) -> u32 {
            match self {
                Self::Hdr => HDR_USER_ENABLED,
                Self::Wcg => WCG_USER_ENABLED,
            }
        }

        fn set_request(self) -> i32 {
            match self {
                Self::Hdr => SET_HDR_STATE,
                Self::Wcg => SET_WCG_STATE,
            }
        }
    }

    pub struct Monitor {
        monitor: isize,
    }

    fn error(error: windows::core::Error) -> String {
        error.to_string()
    }

    impl Monitor {
        pub fn find(name: &str) -> Result<Self, String> {
            let monitor = monitor_named(name).map_err(|error| {
                format!("{error}; scripts/setup_tests.py --virtual-display installs one")
            })?;
            Ok(Self { monitor })
        }

        pub fn modes_on(&self) -> Result<bool, String> {
            let info = win32::advanced_color_info(&self.path()?)
                .ok_or("the monitor's Advanced Color modes are unavailable")?;
            Ok(MODES
                .iter()
                .any(|mode| info.flags & mode.user_enabled_flag() != 0))
        }

        /// Moves the window's corner just inside the monitor's top-left corner.
        pub fn move_window(&self, window: &eframe::Frame) -> Result<(), String> {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: `info` declares its size.
            if !unsafe { GetMonitorInfoW(HMONITOR(self.monitor as *mut _), &mut info) }.as_bool() {
                return Err("the monitor has no desktop area".into());
            }
            // SAFETY: the handle is this process's live top-level window.
            unsafe {
                SetWindowPos(
                    window_handle(window)?,
                    None,
                    info.rcMonitor.left + WINDOW_INSET_PIXELS,
                    info.rcMonitor.top + WINDOW_INSET_PIXELS,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            }
            .map_err(error)
        }

        pub fn holds(&self, window: &eframe::Frame) -> bool {
            crate::display::window_monitor(window).is_ok_and(|monitor| monitor == self.monitor)
        }

        /// Switches `mode` as Display settings does. Windows refuses while
        /// another desktop, such as the screen saver's, has the input.
        pub fn set_mode(&self, mode: Mode, enabled: bool) -> Result<(), String> {
            /// `DISPLAYCONFIG_SET_HDR_STATE` and `DISPLAYCONFIG_SET_WCG_STATE`.
            #[repr(C)]
            struct SetState {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
                enabled: u32,
            }
            let path = self.path()?;
            let mut state = SetState {
                header: header(
                    mode.set_request(),
                    size_of::<SetState>(),
                    path.adapter,
                    path.target,
                ),
                enabled: enabled.into(),
            };
            // SAFETY: the packet's header names its own type and size.
            match unsafe { DisplayConfigSetDeviceInfo(&mut state.header) } {
                0 => Ok(()),
                code => Err(format!(
                    "switching {mode:?} {}: {}",
                    if enabled { "on" } else { "off" },
                    windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(
                        code as u32
                    ))
                )),
            }
        }

        pub fn switch_off(&self) -> Result<(), String> {
            // Both are attempted, even when the first fails.
            let switched: Vec<_> = MODES
                .into_iter()
                .map(|mode| self.set_mode(mode, false))
                .collect();
            switched.into_iter().collect()
        }

        fn path(&self) -> Result<win32::Path, String> {
            win32::gdi_device(self.monitor)
                .and_then(|device| win32::display_path(&device))
                .ok_or_else(|| "the monitor's display path is unavailable".into())
        }

        /// Desktop duplication in half floats gives what the desktop composes
        /// for the monitor in linear scRGB, after Windows' own conversion:
        /// SDR, Auto Color Management and HDR alike.
        pub fn capture(
            &self,
            window: &eframe::Frame,
            sdr_white: f32,
        ) -> Result<egui::ColorImage, String> {
            let window = window_handle(window)?;
            // SAFETY: COM objects are released when dropped; the buffers and
            // structures passed are sized as each call requires.
            unsafe {
                let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(error)?;
                let (adapter, output, description) = (0..)
                    .map_while(|index| factory.EnumAdapters1(index).ok())
                    .find_map(|adapter| {
                        (0..)
                            .map_while(|index| adapter.EnumOutputs(index).ok())
                            .find_map(|output| {
                                let description = output.GetDesc().ok()?;
                                (description.Monitor.0 as isize == self.monitor)
                                    .then_some((output, description))
                            })
                            .map(|(output, description)| (adapter, output, description))
                    })
                    .ok_or("DXGI has no output for the monitor")?;
                let (mut device, mut context) = (None, None);
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_FLAG(0),
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .map_err(error)?;
                let (device, context) = (device.unwrap(), context.unwrap());
                let duplication = output
                    .cast::<IDXGIOutput5>()
                    .map_err(error)?
                    .DuplicateOutput1(&device, 0, &[DXGI_FORMAT_R16G16B16A16_FLOAT])
                    .map_err(error)?;
                let mut frame = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut resource = None;
                duplication
                    .AcquireNextFrame(FRAME_TIMEOUT_MS, &mut frame, &mut resource)
                    .map_err(error)?;
                let texture: ID3D11Texture2D = resource.unwrap().cast().map_err(error)?;
                let mut layout = D3D11_TEXTURE2D_DESC::default();
                texture.GetDesc(&mut layout);
                if layout.Format != DXGI_FORMAT_R16G16B16A16_FLOAT {
                    return Err(format!("the desktop arrived as {:?}", layout.Format));
                }
                let staging_layout = D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                    ..layout
                };
                let mut staging = None;
                device
                    .CreateTexture2D(&staging_layout, None, Some(&mut staging))
                    .map_err(error)?;
                let staging = staging.unwrap();
                context.CopyResource(&staging, &texture);
                let _ = duplication.ReleaseFrame();
                let mut client = RECT::default();
                GetClientRect(window, &mut client).map_err(error)?;
                let mut corner = POINT::default();
                if !ClientToScreen(window, &mut corner).as_bool() {
                    return Err("ClientToScreen failed".into());
                }
                let output = description.DesktopCoordinates;
                let (left, top) = (corner.x - output.left, corner.y - output.top);
                if left < 0
                    || top < 0
                    || left + client.right > layout.Width as i32
                    || top + client.bottom > layout.Height as i32
                {
                    return Err("the window is not wholly on the monitor".into());
                }
                let [left, top, width, height] =
                    [left, top, client.right, client.bottom].map(|value| value as usize);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                context
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(error)?;
                let mut pixels = Vec::with_capacity(width * height);
                for row in top..top + height {
                    let line = std::slice::from_raw_parts(
                        mapped
                            .pData
                            .cast::<u16>()
                            .add(row * mapped.RowPitch as usize / 2 + left * 4),
                        width * 4,
                    );
                    for pixel in line.chunks_exact(4) {
                        let [r, g, b] = [0, 1, 2].map(|channel| {
                            let linear = half::f16::from_bits(pixel[channel]).to_f32() / sdr_white;
                            egui::ecolor::gamma_u8_from_linear_f32(linear)
                        });
                        pixels.push(egui::Color32::from_rgb(r, g, b));
                    }
                }
                context.Unmap(&staging, 0);
                Ok(egui::ColorImage::new([width, height], pixels))
            }
        }
    }

    fn window_handle(window: &eframe::Frame) -> Result<HWND, String> {
        match raw_window_handle::HasWindowHandle::window_handle(window)
            .map_err(|error| error.to_string())?
            .as_raw()
        {
            raw_window_handle::RawWindowHandle::Win32(handle) => {
                Ok(HWND(handle.hwnd.get() as *mut _))
            }
            _ => Err("Win32 window required".into()),
        }
    }

    /// The monitor that Display settings names `name`, such as a virtual
    /// test monitor.
    fn monitor_named(name: &str) -> Result<isize, String> {
        let (paths, modes) = win32::active_paths().ok_or("QueryDisplayConfig failed")?;
        let path = paths
            .iter()
            .find(|path| {
                let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
                target.header = header(
                    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME.0,
                    size_of_val(&target),
                    path.targetInfo.adapterId,
                    path.targetInfo.id,
                );
                // SAFETY: the packet's header names its own type and size.
                let found = unsafe { DisplayConfigGetDeviceInfo(&mut target.header) };
                found == 0 && wide(&target.monitorFriendlyDeviceName) == name
            })
            .ok_or_else(|| format!("no active monitor is named {name:?}"))?;
        // SAFETY: an active path's source names its source mode.
        let mode = modes
            .get(unsafe { path.sourceInfo.Anonymous.modeInfoIdx } as usize)
            .filter(|mode| mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE)
            .ok_or("the monitor has no source mode")?;
        // SAFETY: a source mode's union holds the source mode.
        let origin = unsafe { mode.Anonymous.sourceMode.position };
        // SAFETY: MonitorFromPoint accepts any point.
        let monitor = unsafe {
            MonitorFromPoint(
                POINT {
                    x: origin.x,
                    y: origin.y,
                },
                MONITOR_DEFAULTTONULL,
            )
        };
        (!monitor.is_invalid())
            .then_some(monitor.0 as isize)
            .ok_or_else(|| format!("{name:?} has no desktop area"))
    }
}

#[cfg(not(windows))]
mod host {
    use eframe::egui;

    #[derive(Clone, Copy)]
    pub enum Mode {
        Hdr,
        Wcg,
    }

    pub struct Monitor;

    impl Monitor {
        pub fn find(_: &str) -> Result<Self, String> {
            Err("test monitors are placed on Windows only".into())
        }

        pub fn modes_on(&self) -> Result<bool, String> {
            Ok(false)
        }

        pub fn move_window(&self, _: &eframe::Frame) -> Result<(), String> {
            Ok(())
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

        pub fn capture(&self, _: &eframe::Frame, _: f32) -> Result<egui::ColorImage, String> {
            Err("desktop capture is Windows-only".into())
        }
    }
}
