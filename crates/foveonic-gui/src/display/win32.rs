//! Answers, for the window's monitor, whether Windows converts it (Advanced Color) and which ICC profile Windows assigns the monitor otherwise.

use super::monitor::HostAnswer;
use windows::{
    core::{BOOL, PCWSTR, PWSTR},
    Win32::{
        Devices::Display::*,
        Foundation::{ERROR_FILE_NOT_FOUND, HWND, LUID, POINT},
        Graphics::Gdi::*,
        UI::{
            ColorSystem::*,
            WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER},
        },
    },
};

/// `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2`, from the Windows 11
/// 24H2 SDK, which the `windows` crate does not yet name.
const GET_ADVANCED_COLOR_INFO_2: i32 = 15;
/// `DISPLAYCONFIG_ADVANCED_COLOR_MODE` values. Windows converts in WCG (Auto
/// Color Management) and HDR modes.
const ADVANCED_COLOR_MODE_SDR: i32 = 0;
const ADVANCED_COLOR_MODE_HDR: i32 = 2;
/// The `advancedColorEnabled` bit of the older query, which is HDR on Windows 10.
const ADVANCED_COLOR_ENABLED: u32 = 1 << 1;
/// `SDRWhiteLevel` units per scRGB 1.0, which is 80 nits.
const SDR_WHITE_LEVEL_UNIT: f32 = 1000.;
/// `CLASS_MONITOR` from icm.h, the FOURCC 'mntr'.
pub const CLASS_MONITOR: u32 = u32::from_be_bytes(*b"mntr");
/// Characters in the profile-name and path buffers, more than `MAX_PATH`.
const NAME_CHARACTERS: usize = 1024;
/// `DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE` and `_SET_WCG_STATE`, from the
/// Windows 11 24H2 SDK.
const SET_HDR_STATE: i32 = 16;
const SET_WCG_STATE: i32 = 17;
/// The `highDynamicRangeUserEnabled` and `wideColorUserEnabled` bits of
/// `AdvancedColorInfo2::flags`.
const HDR_USER_ENABLED: u32 = 1 << 5;
const WCG_USER_ENABLED: u32 = 1 << 7;
/// How far inside a monitor's corner `move_window` puts the window's.
const WINDOW_INSET_PIXELS: i32 = 40;

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2` from wingdi.h.
#[repr(C)]
struct AdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    color_encoding: i32,
    bits_per_color_channel: u32,
    active_color_mode: i32,
}

/// The window's monitor, as a value that may cross threads.
pub fn monitor(window: isize) -> isize {
    // SAFETY: MonitorFromWindow accepts any window handle and falls back to
    // the nearest monitor.
    unsafe { MonitorFromWindow(HWND(window as *mut _), MONITOR_DEFAULTTONEAREST).0 as isize }
}

pub fn query(monitor: isize) -> HostAnswer {
    let Some(device) = gdi_device(monitor) else {
        return HostAnswer::failed("the window's monitor is unavailable");
    };
    // Without the path the Advanced Color state is unknown. Converting then
    // could convert twice, so nothing is converted and the reason is shown.
    let Some(path) = display_path(&device) else {
        return HostAnswer::failed("the monitor's Advanced Color state is unavailable");
    };
    match advanced_color_mode(&path) {
        ADVANCED_COLOR_MODE_SDR => (),
        mode => {
            return HostAnswer {
                system_converts: true,
                // In HDR, scRGB 1.0 is 80 nits, not the user's SDR white.
                sdr_white: if mode == ADVANCED_COLOR_MODE_HDR {
                    sdr_white(&path)
                } else {
                    1.
                },
                profile: Ok(None),
            };
        }
    }
    let profile = match device_key(&device).and_then(|key| wcs_default(&key)) {
        Ok(profile) => Ok(profile),
        // WCS answers for each monitor in the scope the user chose. The legacy
        // GDI answer can name another monitor's profile, so it only stands in
        // when WCS cannot answer at all.
        Err(_) => icm_profile(&device),
    };
    HostAnswer {
        system_converts: false,
        sdr_white: 1.,
        profile: profile.and_then(|name| name.map(|name| read(&name)).transpose()),
    }
}

/// The monitor's GDI device name, such as `\\.\DISPLAY1`.
fn gdi_device(monitor: isize) -> Option<[u16; 32]> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a MONITORINFOEXW whose size field says so.
    unsafe { GetMonitorInfoW(HMONITOR(monitor as *mut _), (&raw mut info).cast()) }
        .as_bool()
        .then_some(info.szDevice)
}

/// The NUL-terminated key that WCS names the monitor's profile associations by.
pub fn monitor_key(monitor: isize) -> Result<[u16; 128], String> {
    device_key(&gdi_device(monitor).ok_or("the window's monitor is unavailable")?)
}

fn device_key(device: &[u16; 32]) -> Result<[u16; 128], String> {
    let mut monitor = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    // SAFETY: `monitor` declares its size. The device name is NUL-terminated.
    if !unsafe { EnumDisplayDevicesW(PCWSTR(device.as_ptr()), 0, &mut monitor, 0) }.as_bool() {
        return Err("EnumDisplayDevicesW failed".into());
    }
    Ok(monitor.DeviceKey)
}

/// The display-configuration path whose source is the GDI device `device`.
struct Path {
    adapter: LUID,
    target: u32,
}

fn display_path(device: &[u16; 32]) -> Option<Path> {
    let (paths, _) = active_paths()?;
    paths
        .into_iter()
        .find(|path| source_device(path).is_some_and(|name| name == wide(device)))
        .map(|path| Path {
            adapter: path.sourceInfo.adapterId,
            target: path.targetInfo.id,
        })
}

fn active_paths() -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>)> {
    let (mut path_count, mut mode_count) = (0, 0);
    // SAFETY: the buffers are sized by GetDisplayConfigBufferSizes.
    unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            .ok()
            .ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .ok()
        .ok()?;
        paths.truncate(path_count as usize);
        modes.truncate(mode_count as usize);
        Some((paths, modes))
    }
}

/// The GDI device name of the path's source, such as `\\.\DISPLAY1`.
fn source_device(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
    name.header = header(
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME.0,
        size_of_val(&name),
        path.sourceInfo.adapterId,
        path.sourceInfo.id,
    );
    // SAFETY: the packet's header names its own type and size.
    (unsafe { DisplayConfigGetDeviceInfo(&mut name.header) } == 0)
        .then(|| wide(&name.viewGdiDeviceName))
}

/// The monitor that Display settings names `name`, such as a virtual test
/// monitor.
pub fn monitor_named(name: &str) -> Result<isize, String> {
    let (paths, modes) = active_paths().ok_or("QueryDisplayConfig failed")?;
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

/// Moves the window's corner just inside the monitor's top-left corner.
pub fn move_window(window: isize, monitor: isize) -> Result<(), String> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` declares its size.
    if !unsafe { GetMonitorInfoW(HMONITOR(monitor as *mut _), &mut info) }.as_bool() {
        return Err("the monitor has no desktop area".into());
    }
    // SAFETY: the handle is this process's live top-level window.
    unsafe {
        SetWindowPos(
            HWND(window as *mut _),
            None,
            info.rcMonitor.left + WINDOW_INSET_PIXELS,
            info.rcMonitor.top + WINDOW_INSET_PIXELS,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .map_err(|error| error.to_string())
}

fn header(kind: i32, size: usize, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(kind),
        size: size as u32,
        adapterId: adapter,
        id,
    }
}

fn advanced_color_info(path: &Path) -> Option<AdvancedColorInfo2> {
    let mut color = AdvancedColorInfo2 {
        header: header(
            GET_ADVANCED_COLOR_INFO_2,
            size_of::<AdvancedColorInfo2>(),
            path.adapter,
            path.target,
        ),
        flags: 0,
        color_encoding: 0,
        bits_per_color_channel: 0,
        active_color_mode: ADVANCED_COLOR_MODE_SDR,
    };
    // SAFETY: the packet's header names its own type and size.
    (unsafe { DisplayConfigGetDeviceInfo(&mut color.header) } == 0).then_some(color)
}

/// Windows 11 reports Auto Color Management and HDR through the newer query.
/// Windows 10 answers only the older one, where Advanced Color means HDR.
fn advanced_color_mode(path: &Path) -> i32 {
    if let Some(color) = advanced_color_info(path) {
        return color.active_color_mode;
    }
    let mut older = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
        header: header(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO.0,
            size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(),
            path.adapter,
            path.target,
        ),
        ..Default::default()
    };
    // SAFETY: as above. The union's flag view is always initialized.
    let hdr = unsafe {
        DisplayConfigGetDeviceInfo(&mut older.header) == 0
            && older.Anonymous.value & ADVANCED_COLOR_ENABLED != 0
    };
    if hdr {
        ADVANCED_COLOR_MODE_HDR
    } else {
        ADVANCED_COLOR_MODE_SDR
    }
}

/// An Advanced Color mode a person switches on in Display settings.
#[derive(Clone, Copy, Debug)]
pub enum ColorMode {
    /// HDR.
    Hdr,
    /// Wide color gamut: Auto Color Management.
    Wcg,
}

impl ColorMode {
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

fn monitor_path(monitor: isize) -> Result<Path, String> {
    gdi_device(monitor)
        .and_then(|device| display_path(&device))
        .ok_or_else(|| "the monitor's display path is unavailable".into())
}

/// Whether the person switched `mode` on for the monitor. Windows 11 24H2.
pub fn color_mode_enabled(monitor: isize, mode: ColorMode) -> Result<bool, String> {
    let info = advanced_color_info(&monitor_path(monitor)?)
        .ok_or("the monitor's Advanced Color modes are unavailable")?;
    Ok(info.flags & mode.user_enabled_flag() != 0)
}

/// Switches `mode` as Display settings does. Windows refuses while another
/// desktop, such as the screen saver's, has the input.
pub fn set_color_mode(monitor: isize, mode: ColorMode, enabled: bool) -> Result<(), String> {
    /// `DISPLAYCONFIG_SET_HDR_STATE` and `DISPLAYCONFIG_SET_WCG_STATE`.
    #[repr(C)]
    struct SetState {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
        enabled: u32,
    }
    let path = monitor_path(monitor)?;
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
        error => Err(format!(
            "switching {mode:?} {}: {}",
            if enabled { "on" } else { "off" },
            windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(error as u32))
        )),
    }
}

/// The scRGB value of the user's SDR white while HDR is on.
fn sdr_white(path: &Path) -> f32 {
    let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
        header: header(
            DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL.0,
            size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(),
            path.adapter,
            path.target,
        ),
        SDRWhiteLevel: SDR_WHITE_LEVEL_UNIT as u32,
    };
    // SAFETY: the packet's header names its own type and size.
    if unsafe { DisplayConfigGetDeviceInfo(&mut white.header) } != 0 {
        return 1.;
    }
    white.SDRWhiteLevel as f32 / SDR_WHITE_LEVEL_UNIT
}

/// The monitor's default WCS profile in the scope the user chose for it.
/// `Ok(None)` when the monitor has no profile, which Windows treats as sRGB.
fn wcs_default(key: &[u16; 128]) -> Result<Option<String>, String> {
    default_profile(key, uses_per_user_profiles(key)?)
}

/// Whether the person chose their own profiles for the monitor, rather than
/// the system-wide ones.
pub fn uses_per_user_profiles(key: &[u16; 128]) -> Result<bool, String> {
    let mut per_user = BOOL(0);
    // SAFETY: the key is NUL-terminated.
    unsafe { WcsGetUsePerUserProfiles(PCWSTR(key.as_ptr()), CLASS_MONITOR, &mut per_user) }
        .ok()
        .map_err(|error| error.to_string())?;
    Ok(per_user.as_bool())
}

/// The monitor's default profile in the user's or the system-wide scope.
pub fn default_profile(key: &[u16; 128], per_user: bool) -> Result<Option<String>, String> {
    let scope = if per_user {
        WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER
    } else {
        WCS_PROFILE_MANAGEMENT_SCOPE_SYSTEM_WIDE
    };
    let mut buffer = [0u16; NAME_CHARACTERS];
    // SAFETY: the key is NUL-terminated and the size is the buffer's in bytes.
    let found = unsafe {
        WcsGetDefaultColorProfile(
            scope,
            PCWSTR(key.as_ptr()),
            CPT_ICC,
            CPST_NONE,
            0,
            size_of_val(&buffer) as u32,
            PWSTR(buffer.as_mut_ptr()),
        )
    };
    match found.ok() {
        Ok(()) => Ok(Some(wide(&buffer))),
        Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

/// The legacy GDI answer for the monitor's device context.
fn icm_profile(device: &[u16; 32]) -> Result<Option<String>, String> {
    // SAFETY: the device name is NUL-terminated and the DC is deleted here.
    unsafe {
        let dc = CreateDCW(
            PCWSTR(device.as_ptr()),
            PCWSTR(device.as_ptr()),
            PCWSTR::null(),
            None,
        );
        if dc.is_invalid() {
            return Err("CreateDCW failed".into());
        }
        let mut buffer = [0u16; NAME_CHARACTERS];
        let mut length = buffer.len() as u32;
        let found = GetICMProfileW(dc, &mut length, Some(PWSTR(buffer.as_mut_ptr()))).as_bool();
        let _ = DeleteDC(dc);
        Ok(found.then(|| wide(&buffer)))
    }
}

/// Reads a profile named relative to the color directory, or by full path.
fn read(name: &str) -> Result<(String, Vec<u8>), String> {
    let path = if std::path::Path::new(name).is_absolute() {
        std::path::PathBuf::from(name)
    } else {
        color_directory()?.join(name)
    };
    super::monitor::read(&path).map(|bytes| (path.display().to_string(), bytes))
}

/// The folder that holds installed profiles, which WCS names by file name.
pub fn color_directory() -> Result<std::path::PathBuf, String> {
    let mut buffer = [0u16; NAME_CHARACTERS];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: `size` is the buffer's size in bytes.
    if !unsafe { GetColorDirectoryW(PCWSTR::null(), Some(PWSTR(buffer.as_mut_ptr())), &mut size) }
        .as_bool()
    {
        return Err("GetColorDirectoryW failed".into());
    }
    Ok(wide(&buffer).into())
}

fn wide(text: &[u16]) -> String {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}
