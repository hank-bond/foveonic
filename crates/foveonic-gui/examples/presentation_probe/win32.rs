//! Reports the window's monitor: its DXGI color space, Advanced Color state and the ICC profile each Windows profile API returns.

use serde_json::{json, Value};
use windows::{
    core::{Interface, PCWSTR, PWSTR},
    Win32::{
        Devices::Display::*,
        Foundation::{LocalFree, HLOCAL, HWND, LUID},
        Graphics::{Dxgi::*, Gdi::*},
        UI::ColorSystem::*,
    },
};

/// `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2`, from the Windows 11
/// 24H2 SDK, which the `windows` crate does not yet name.
const GET_ADVANCED_COLOR_INFO_2: i32 = 15;

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2` from wingdi.h.
#[repr(C)]
struct AdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    color_encoding: i32,
    bits_per_color_channel: u32,
    active_color_mode: i32,
}

/// Flag bits of `AdvancedColorInfo2::flags`, in wingdi.h order.
const ADVANCED_COLOR_FLAGS: [&str; 8] = [
    "advancedColorSupported",
    "advancedColorActive",
    "reserved1",
    "advancedColorLimitedByPolicy",
    "highDynamicRangeSupported",
    "highDynamicRangeUserEnabled",
    "wideColorSupported",
    "wideColorUserEnabled",
];

pub fn report(window: isize) -> Value {
    let window = HWND(window as *mut _);
    // SAFETY: `window` is this process's live top-level window.
    let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a MONITORINFOEXW whose size field says so.
    if !unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) }.as_bool() {
        return json!({"error": "GetMonitorInfoW failed"});
    }
    let device = wide(&info.szDevice);
    let path = display_path(&device);
    // The user's own associations apply only once they choose per-user
    // profiles for this display. Otherwise the system-wide ones do.
    // SAFETY: plain query with values from QueryDisplayConfig.
    let scope = path
        .as_ref()
        .map(|p| unsafe { ColorProfileGetDisplayUserScope(p.adapter, p.source) });
    let (scope_name, defaults) = match (&path, scope) {
        (Some(path), Some(Ok(scope))) => (
            json!(if scope == WCS_PROFILE_MANAGEMENT_SCOPE_SYSTEM_WIDE {
                "system"
            } else {
                "user"
            }),
            json!({
                "WcsGetDefaultColorProfile": wcs_default(&info.szDevice, scope),
                "ColorProfileGetDisplayDefault": display_default(path, scope),
            }),
        ),
        (_, Some(Err(error))) => (json!({"error": error.to_string()}), Value::Null),
        _ => (json!({"error": "no display path"}), Value::Null),
    };
    json!({
        "gdi_device": device,
        "profile_scope": scope_name,
        "dxgi_output": dxgi_output(monitor),
        "display_config": path.as_ref().map(display_config),
        "icc": {
            "GetICMProfileW": icm_profile(&info.szDevice),
            "scoped": defaults,
        },
    })
}

/// The DXGI output showing `monitor`. Its color space is HDR10 while HDR is
/// on and sRGB otherwise, also under Auto Color Management.
fn dxgi_output(monitor: HMONITOR) -> Value {
    let lookup = || -> windows::core::Result<Option<Value>> {
        // SAFETY: plain COM calls on interfaces this function owns.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut adapter_index = 0;
            while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
                adapter_index += 1;
                let mut output_index = 0;
                while let Ok(output) = adapter.EnumOutputs(output_index) {
                    output_index += 1;
                    let Ok(description) = output.GetDesc() else {
                        continue;
                    };
                    if description.Monitor != monitor {
                        continue;
                    }
                    let description = output.cast::<IDXGIOutput6>()?.GetDesc1()?;
                    let d = &description;
                    let primaries = [d.RedPrimary, d.GreenPrimary, d.BluePrimary];
                    let luminance = [d.MinLuminance, d.MaxLuminance, d.MaxFullFrameLuminance];
                    return Ok(Some(json!({
                        "adapter": wide(&adapter.GetDesc1()?.Description),
                        "color_space": color_space_name(description.ColorSpace.0),
                        "bits_per_color": description.BitsPerColor,
                        "primaries_xy": primaries,
                        "white_xy": description.WhitePoint,
                        "luminance": luminance,
                    })));
                }
            }
            Ok(None)
        }
    };
    lookup()
        .unwrap_or_else(|error| Some(json!({"error": error.to_string()})))
        .into()
}

fn color_space_name(value: i32) -> String {
    use windows::Win32::Graphics::Dxgi::Common::*;
    match DXGI_COLOR_SPACE_TYPE(value) {
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709 => "sRGB (RGB_FULL_G22_NONE_P709)".into(),
        DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709 => "scRGB (RGB_FULL_G10_NONE_P709)".into(),
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 => "HDR10 (RGB_FULL_G2084_NONE_P2020)".into(),
        _ => format!("DXGI color space {value}"),
    }
}

/// The display-configuration path whose source is the GDI device `device`.
struct Path {
    adapter: LUID,
    source: u32,
    target: u32,
}

fn display_path(device: &str) -> Option<Path> {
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
                && wide(&name.viewGdiDeviceName) == device)
                .then_some(Path {
                    adapter: path.sourceInfo.adapterId,
                    source: path.sourceInfo.id,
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

/// The monitor's name and Advanced Color state. Under the newer query,
/// `active_color_mode` 1 (WCG) is Auto Color Management on an SDR display
/// and 2 is HDR.
fn display_config(path: &Path) -> Value {
    let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    name.header = header(
        DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME.0,
        size_of_val(&name),
        path.adapter,
        path.target,
    );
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
        active_color_mode: 0,
    };
    // SAFETY: each packet's header names its own type and size.
    let (name_status, color_status) = unsafe {
        (
            DisplayConfigGetDeviceInfo(&mut name.header),
            DisplayConfigGetDeviceInfo(&mut color.header),
        )
    };
    let flags: Vec<&str> = ADVANCED_COLOR_FLAGS
        .iter()
        .enumerate()
        .filter(|(bit, _)| color.flags & (1 << bit) != 0)
        .map(|(_, name)| *name)
        .collect();
    let mode = match color.active_color_mode {
        0 => "SDR",
        1 => "WCG",
        2 => "HDR",
        _ => "unknown",
    };
    json!({
        "monitor": (name_status == 0).then(|| wide(&name.monitorFriendlyDeviceName)),
        "monitor_path": (name_status == 0).then(|| wide(&name.monitorDevicePath)),
        "source_id": path.source,
        "advanced_color_info_2": if color_status == 0 {
            json!({
                "flags": flags,
                "color_encoding": color.color_encoding,
                "bits_per_color_channel": color.bits_per_color_channel,
                "active_color_mode": mode,
            })
        } else {
            json!({"error": color_status})
        },
    })
}

/// The legacy GDI answer for the monitor's device context.
fn icm_profile(device: &[u16; 32]) -> Value {
    // SAFETY: the device name is NUL-terminated and the DC is deleted here.
    unsafe {
        let dc = CreateDCW(
            PCWSTR(device.as_ptr()),
            PCWSTR(device.as_ptr()),
            PCWSTR::null(),
            None,
        );
        if dc.is_invalid() {
            return json!({"error": "CreateDCW failed"});
        }
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let found = GetICMProfileW(dc, &mut length, Some(PWSTR(buffer.as_mut_ptr()))).as_bool();
        let _ = DeleteDC(dc);
        if found {
            profile_file(&wide(&buffer))
        } else {
            json!({"error": "GetICMProfileW failed"})
        }
    }
}

/// The WCS default in `scope`, keyed by the monitor's device key.
fn wcs_default(device: &[u16; 32], scope: WCS_PROFILE_MANAGEMENT_SCOPE) -> Value {
    let mut monitor = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    // SAFETY: `monitor` declares its size. The buffers are NUL-terminated.
    unsafe {
        if !EnumDisplayDevicesW(PCWSTR(device.as_ptr()), 0, &mut monitor, 0).as_bool() {
            return json!({"error": "EnumDisplayDevicesW failed"});
        }
        let mut buffer = [0u16; 1024];
        let found = WcsGetDefaultColorProfile(
            scope,
            PCWSTR(monitor.DeviceKey.as_ptr()),
            CPT_ICC,
            CPST_NONE,
            0,
            size_of_val(&buffer) as u32,
            PWSTR(buffer.as_mut_ptr()),
        )
        .as_bool();
        if found {
            profile_file(&wide(&buffer))
        } else {
            let error = windows::core::Error::from_thread().to_string();
            json!({"error": error, "device_key": wide(&monitor.DeviceKey)})
        }
    }
}

/// The Windows 11 per-mode defaults. The extended mode applies while
/// Advanced Color is active.
fn display_default(path: &Path, scope: WCS_PROFILE_MANAGEMENT_SCOPE) -> Value {
    let query = |subtype| {
        // SAFETY: the returned string is owned by the caller and freed here.
        unsafe {
            match ColorProfileGetDisplayDefault(scope, path.adapter, path.source, CPT_ICC, subtype)
            {
                Ok(name) => {
                    let text = name.to_string().unwrap_or_default();
                    LocalFree(Some(HLOCAL(name.0.cast())));
                    profile_file(&text)
                }
                Err(error) => json!({"error": error.to_string()}),
            }
        }
    };
    json!({
        "standard": query(CPST_STANDARD_DISPLAY_COLOR_MODE),
        "extended": query(CPST_EXTENDED_DISPLAY_COLOR_MODE),
    })
}

/// Resolves a profile name against the color directory and summarizes it.
fn profile_file(name: &str) -> Value {
    let path = if std::path::Path::new(name).is_absolute() {
        std::path::PathBuf::from(name)
    } else {
        let mut buffer = [0u16; 512];
        let mut size = size_of_val(&buffer) as u32;
        // SAFETY: `size` is the buffer's size in bytes.
        let _ = unsafe {
            GetColorDirectoryW(PCWSTR::null(), Some(PWSTR(buffer.as_mut_ptr())), &mut size)
        };
        std::path::Path::new(&wide(&buffer)).join(name)
    };
    match std::fs::read(&path) {
        Ok(bytes) => json!({"path": path, "profile": super::profile::summary(&bytes)}),
        Err(error) => json!({"path": path, "error": error.to_string()}),
    }
}

fn wide(text: &[u16]) -> String {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}
