//! Answers, for the window's monitor, whether Windows converts it (Advanced Color) and which ICC profile Windows assigns the monitor otherwise.

use super::monitor::HostAnswer;
use windows::{
    core::{BOOL, PCWSTR, PWSTR},
    Win32::{
        Devices::Display::*,
        Foundation::{ERROR_FILE_NOT_FOUND, HWND, LUID},
        Graphics::Gdi::*,
        UI::ColorSystem::*,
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
const CLASS_MONITOR: u32 = u32::from_be_bytes(*b"mntr");
/// Characters in the profile-name and path buffers, more than `MAX_PATH`.
const NAME_CHARACTERS: usize = 1024;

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
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a MONITORINFOEXW whose size field says so.
    if !unsafe { GetMonitorInfoW(HMONITOR(monitor as *mut _), (&raw mut info).cast()) }.as_bool() {
        return HostAnswer::failed("the window's monitor is unavailable");
    }
    // Without the path the Advanced Color state is unknown. Converting then
    // could convert twice, so nothing is converted and the reason is shown.
    let Some(path) = display_path(&info.szDevice) else {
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
    let profile = match wcs_default(&info.szDevice) {
        Ok(profile) => Ok(profile),
        // WCS answers for each monitor in the scope the user chose. The legacy
        // GDI answer can name another monitor's profile, so it only stands in
        // when WCS cannot answer at all.
        Err(_) => icm_profile(&info.szDevice),
    };
    HostAnswer {
        system_converts: false,
        sdr_white: 1.,
        profile: profile.and_then(|name| name.map(|name| read(&name)).transpose()),
    }
}

/// The display-configuration path whose source is the GDI device `device`.
struct Path {
    adapter: LUID,
    target: u32,
}

fn display_path(device: &[u16; 32]) -> Option<Path> {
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
        paths.into_iter().find_map(|path| {
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            name.header = header(
                DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME.0,
                size_of_val(&name),
                path.sourceInfo.adapterId,
                path.sourceInfo.id,
            );
            (DisplayConfigGetDeviceInfo(&mut name.header) == 0
                && wide(&name.viewGdiDeviceName) == wide(device))
            .then_some(Path {
                adapter: path.sourceInfo.adapterId,
                target: path.targetInfo.id,
            })
        })
    }
}

fn header(kind: i32, size: usize, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(kind),
        size: size as u32,
        adapterId: adapter,
        id,
    }
}

/// Windows 11 reports Auto Color Management and HDR through the newer query.
/// Windows 10 answers only the older one, where Advanced Color means HDR.
fn advanced_color_mode(path: &Path) -> i32 {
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
    if unsafe { DisplayConfigGetDeviceInfo(&mut color.header) } == 0 {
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
fn wcs_default(device: &[u16; 32]) -> Result<Option<String>, String> {
    let mut monitor = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    // SAFETY: `monitor` declares its size. The buffers are NUL-terminated.
    unsafe {
        if !EnumDisplayDevicesW(PCWSTR(device.as_ptr()), 0, &mut monitor, 0).as_bool() {
            return Err("EnumDisplayDevicesW failed".into());
        }
        let key = PCWSTR(monitor.DeviceKey.as_ptr());
        let mut per_user = BOOL(0);
        if !WcsGetUsePerUserProfiles(key, CLASS_MONITOR, &mut per_user).as_bool() {
            return Err(windows::core::Error::from_thread().to_string());
        }
        let scope = if per_user.as_bool() {
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER
        } else {
            WCS_PROFILE_MANAGEMENT_SCOPE_SYSTEM_WIDE
        };
        let mut buffer = [0u16; NAME_CHARACTERS];
        if WcsGetDefaultColorProfile(
            scope,
            key,
            CPT_ICC,
            CPST_NONE,
            0,
            size_of_val(&buffer) as u32,
            PWSTR(buffer.as_mut_ptr()),
        )
        .as_bool()
        {
            return Ok(Some(wide(&buffer)));
        }
        let error = windows::core::Error::from_thread();
        if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() {
            Ok(None)
        } else {
            Err(error.to_string())
        }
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
        let mut buffer = [0u16; NAME_CHARACTERS];
        let mut size = size_of_val(&buffer) as u32;
        // SAFETY: `size` is the buffer's size in bytes.
        if !unsafe {
            GetColorDirectoryW(PCWSTR::null(), Some(PWSTR(buffer.as_mut_ptr())), &mut size)
        }
        .as_bool()
        {
            return Err("GetColorDirectoryW failed".into());
        }
        std::path::Path::new(&wide(&buffer)).join(name)
    };
    super::monitor::read(&path).map(|bytes| (path.display().to_string(), bytes))
}

fn wide(text: &[u16]) -> String {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}
