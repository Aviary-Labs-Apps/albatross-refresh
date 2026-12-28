//! Windows display backend (task 03).
//!
//! Displays are enumerated via `EnumDisplayDevicesW` + `EnumDisplaySettingsW`,
//! with human-readable monitor names queried from Win32 DisplayConfig
//! (`GetDisplayConfigBufferSizes` / `QueryDisplayConfig` /
//! `DisplayConfigGetDeviceInfo`).
//! Applying a mode clones the active `DEVMODEW`, sets only
//! `dmDisplayFrequency` (and `dmFields |= DM_DISPLAYFREQUENCY`),
//! tests with `CDS_TEST`, then applies with `ChangeDisplaySettingsExW`.

use std::collections::HashMap;

use crate::{DisplayBackend, PlatformError};
use albatross_core::state::{DisplayInfo, DisplayMode, RefreshRateHz};

use windows_sys::core::PCWSTR;
use windows_sys::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY, QDC_ONLY_ACTIVE_PATHS,
};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
use windows_sys::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsW, CDS_TEST, DEVMODEW,
    DISPLAY_DEVICEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISP_CHANGE, DISP_CHANGE_BADMODE,
    DISP_CHANGE_FAILED, DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, ENUM_CURRENT_SETTINGS,
};

pub struct DisplayBackendWindows;

impl DisplayBackend for DisplayBackendWindows {
    fn list_displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        let devices = enumerate_display_devices()?;
        let target_names = query_display_config_targets();
        let mut infos = Vec::new();
        for dev in devices {
            let id = wide_to_string(&dev.DeviceName);
            let adapter_name = wide_to_string(&dev.DeviceString);
            let monitor_name = query_monitor_device_string(&id);
            let targets = target_names.get(&id).map(Vec::as_slice).unwrap_or(&[]);
            let name = resolve_display_name(&id, targets, &monitor_name, &adapter_name);
            let devmode = current_devmode(&id)?;
            let display = DisplayInfo {
                id,
                name,
                // Built-in laptop panel targeting flag is intentionally
                // unchanged here until internal panel selection is wired.
                is_internal: false,
                current_mode: mode_from_devmode(&devmode),
                supported_modes: vec![mode_from_devmode(&devmode)],
            };
            infos.push(display);
        }
        Ok(infos)
    }

    fn set_refresh_rate(&self, display_id: &str, hz: RefreshRateHz) -> Result<(), PlatformError> {
        // Resolve the display's active DEVMODE.
        let devmode = current_devmode(display_id)?;
        // Clone the active DEVMODEW and set only dmDisplayFrequency.
        let mut new_mode = devmode;
        new_mode.dmDisplayFrequency = hz.0;
        new_mode.dmFields |= DM_DISPLAYFREQUENCY;

        let name_ptr = wide_ptr(display_id);

        // Test the new mode with CDS_TEST.
        // SAFETY: `new_mode` is a valid, owned DEVMODEW value; the
        // pointer arguments are valid for the duration of the call.
        let test_result =
            unsafe { ChangeDisplaySettingsExW(name_ptr, &new_mode, 0, CDS_TEST, std::ptr::null()) };
        if test_result != DISP_CHANGE_SUCCESSFUL {
            return Err(disp_change_error(test_result));
        }

        // Apply the new mode.
        // SAFETY: same as the test call; `new_mode` outlives it and
        // the other pointer arguments are null.
        let apply_result =
            unsafe { ChangeDisplaySettingsExW(name_ptr, &new_mode, 0, 0, std::ptr::null()) };
        if apply_result != DISP_CHANGE_SUCCESSFUL {
            return Err(disp_change_error(apply_result));
        }
        Ok(())
    }
}

/// Convert a `DISP_CHANGE` result into a structured `PlatformError`.
fn disp_change_error(result: DISP_CHANGE) -> PlatformError {
    match result {
        DISP_CHANGE_BADMODE => {
            PlatformError::Invalid("display mode change rejected: DISP_CHANGE_BADMODE".to_string())
        }
        DISP_CHANGE_FAILED => {
            PlatformError::Win32("display mode change rejected: DISP_CHANGE_FAILED".to_string())
        }
        _ => PlatformError::Win32(format!("ChangeDisplaySettingsExW failed: {result}")),
    }
}

/// Convert a WTF-16 buffer to a Rust string (stops at the first null).
fn wide_to_string(buf: &[u16]) -> String {
    let mut s = String::new();
    for &unit in buf.iter() {
        if unit == 0 {
            break;
        }
        s.push(char::from_u32(unit as u32).unwrap_or('\u{FFFD}'));
    }
    s
}

/// Allocate a zeroed `DISPLAY_DEVICEW` with `cb` initialized as Win32 requires.
fn init_display_device() -> DISPLAY_DEVICEW {
    // SAFETY: DISPLAY_DEVICEW is a plain Win32 C struct for which all-zeros is valid.
    let mut dev: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
    dev.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
    dev
}

/// Allocate a zeroed `DEVMODEW` with `dmSize` initialized as Win32 requires.
fn init_devmode() -> DEVMODEW {
    // SAFETY: DEVMODEW is a plain Win32 C struct for which all-zeros is valid.
    let mut mode: DEVMODEW = unsafe { std::mem::zeroed() };
    mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    mode
}

/// Return true when a `DISPLAY_DEVICEW.StateFlags` value marks an active desktop output.
fn is_attached_to_desktop(state_flags: u32) -> bool {
    (state_flags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) != 0
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TargetNameInfo {
    friendly_name: String,
    is_internal: bool,
}

fn is_internal_output_technology(tech: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> bool {
    matches!(
        tech,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
    )
}

fn is_generic_monitor_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.is_empty()
        || matches!(
            lower.as_str(),
            "generic pnp monitor" | "generic non-pnp monitor" | "generic monitor"
        )
}

fn is_integrated_monitor_placeholder(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case("integrated monitor")
}

/// Choose the most helpful human-readable label for a Windows display.
fn resolve_display_name(
    id: &str,
    targets: &[TargetNameInfo],
    monitor_string: &str,
    adapter_string: &str,
) -> String {
    let monitor_trimmed = monitor_string.trim();
    let monitor_is_specific = !is_generic_monitor_name(monitor_trimmed);

    let mut labels: Vec<String> = Vec::new();
    for target in targets {
        let friendly = target.friendly_name.trim();
        let candidate = if !friendly.is_empty() {
            Some(friendly.to_string())
        } else if target.is_internal
            && (!monitor_is_specific || is_integrated_monitor_placeholder(monitor_trimmed))
        {
            Some("Built-in Display".to_string())
        } else if monitor_is_specific {
            Some(monitor_trimmed.to_string())
        } else if target.is_internal {
            Some("Built-in Display".to_string())
        } else {
            None
        };
        if let Some(label) = candidate {
            if !labels.iter().any(|existing| existing == &label) {
                labels.push(label);
            }
        }
    }

    if !labels.is_empty() {
        return labels.join(" / ");
    }
    if monitor_is_specific {
        return monitor_trimmed.to_string();
    }
    let adapter_trimmed = adapter_string.trim();
    if !adapter_trimmed.is_empty() {
        return adapter_trimmed.to_string();
    }
    id.to_string()
}

/// Query active DisplayConfig paths and map GDI device names
/// (e.g. `\\.\DISPLAY1`) to their target monitor metadata.
fn query_display_config_targets() -> HashMap<String, Vec<TargetNameInfo>> {
    let mut map: HashMap<String, Vec<TargetNameInfo>> = HashMap::new();
    let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();

    // Retry briefly if the display topology changes between sizing and querying.
    for _ in 0..4 {
        let mut path_count: u32 = 0;
        let mut mode_count: u32 = 0;
        // SAFETY: `path_count` and `mode_count` are valid writable pointers.
        let size_status = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        };
        if size_status != ERROR_SUCCESS || path_count == 0 {
            return map;
        }

        // SAFETY: Both DisplayConfig structs are plain C structs for which zeroing is valid.
        paths = vec![unsafe { std::mem::zeroed() }; path_count as usize];
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> =
            vec![unsafe { std::mem::zeroed() }; mode_count as usize];

        // SAFETY: `paths` and `modes` are allocated with the exact counts passed to
        // `QueryDisplayConfig`; `currenttopologyid` is allowed to be null for
        // `QDC_ONLY_ACTIVE_PATHS`.
        let query_status = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        if query_status == ERROR_SUCCESS {
            paths.truncate(path_count as usize);
            break;
        }
        paths.clear();
        if query_status != ERROR_INSUFFICIENT_BUFFER {
            return map;
        }
    }

    for path in &paths {
        // SAFETY: DISPLAYCONFIG_SOURCE_DEVICE_NAME is a plain Win32 C struct.
        let mut source_name: DISPLAYCONFIG_SOURCE_DEVICE_NAME = unsafe { std::mem::zeroed() };
        source_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        source_name.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        source_name.header.adapterId = path.sourceInfo.adapterId;
        source_name.header.id = path.sourceInfo.id;
        // SAFETY: `source_name` starts with a properly sized and typed header.
        let source_status = unsafe { DisplayConfigGetDeviceInfo(&mut source_name.header) };
        if source_status != ERROR_SUCCESS as i32 {
            continue;
        }
        let gdi_name = wide_to_string(&source_name.viewGdiDeviceName);
        if gdi_name.is_empty() {
            continue;
        }

        // SAFETY: DISPLAYCONFIG_TARGET_DEVICE_NAME is a plain Win32 C struct.
        let mut target_name: DISPLAYCONFIG_TARGET_DEVICE_NAME = unsafe { std::mem::zeroed() };
        target_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
        target_name.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
        target_name.header.adapterId = path.targetInfo.adapterId;
        target_name.header.id = path.targetInfo.id;
        // SAFETY: `target_name` starts with a properly sized and typed header.
        let target_status = unsafe { DisplayConfigGetDeviceInfo(&mut target_name.header) };
        if target_status != ERROR_SUCCESS as i32 {
            continue;
        }

        map.entry(gdi_name).or_default().push(TargetNameInfo {
            friendly_name: wide_to_string(&target_name.monitorFriendlyDeviceName),
            is_internal: is_internal_output_technology(target_name.outputTechnology),
        });
    }
    map
}

/// Query the monitor `DeviceString` for a GDI display device (e.g. `\\.\DISPLAY1`).
fn query_monitor_device_string(device_name: &str) -> String {
    let wide_name: Vec<u16> = device_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut monitor = init_display_device();
    // SAFETY: `wide_name` is null-terminated and lives across the call, and
    // `monitor` is initialized with the correct `cb` size.
    let ok = unsafe { EnumDisplayDevicesW(wide_name.as_ptr(), 0, &mut monitor, 0) };
    if ok == 0 {
        return String::new();
    }
    wide_to_string(&monitor.DeviceString)
}

/// Enumerate display devices attached to the desktop via `EnumDisplayDevicesW`.
fn enumerate_display_devices() -> Result<Vec<DISPLAY_DEVICEW>, PlatformError> {
    let mut devices = Vec::new();
    let mut index: u32 = 0;
    loop {
        let mut dev = init_display_device();
        // SAFETY: `dev` is initialized with the correct `cb` size and
        // remains valid for the duration of the call.
        let ok = unsafe { EnumDisplayDevicesW(std::ptr::null(), index, &mut dev, 0) };
        if ok == 0 {
            break;
        }
        if is_attached_to_desktop(dev.StateFlags) {
            devices.push(dev);
        }
        index += 1;
    }
    Ok(devices)
}

/// Get the current display settings (DEVMODEW) for a device.
fn current_devmode(device_name: &str) -> Result<DEVMODEW, PlatformError> {
    let name_ptr = wide_ptr(device_name);
    let mut mode = init_devmode();
    // SAFETY: `mode` is initialized with the correct `dmSize` and
    // remains valid for the duration of the call.
    let ok = unsafe { EnumDisplaySettingsW(name_ptr, ENUM_CURRENT_SETTINGS, &mut mode) };
    if ok == 0 {
        return Err(PlatformError::Win32(format!(
            "EnumDisplaySettingsW failed for device {device_name}"
        )));
    }
    Ok(mode)
}

/// Convert a DEVMODEW to a domain DisplayMode (active resolution and
/// refresh rate).
fn mode_from_devmode(mode: &DEVMODEW) -> DisplayMode {
    DisplayMode {
        width: mode.dmPelsWidth,
        height: mode.dmPelsHeight,
        refresh_rate: RefreshRateHz(mode.dmDisplayFrequency),
    }
}

/// Convert a `&str` to a `PCWSTR` (leaks the buffer).
fn wide_ptr(s: &str) -> PCWSTR {
    let mut buf: Vec<u16> = s.encode_utf16().collect();
    buf.push(0);
    let ptr: *const u16 = buf.as_ptr();
    std::mem::forget(buf);
    ptr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_display_device_sets_cb_size() {
        let dev = init_display_device();
        assert_eq!(dev.cb, std::mem::size_of::<DISPLAY_DEVICEW>() as u32);
    }

    #[test]
    fn init_devmode_sets_dm_size() {
        let mode = init_devmode();
        assert_eq!(mode.dmSize, std::mem::size_of::<DEVMODEW>() as u16);
    }

    #[test]
    fn is_attached_to_desktop_filters_unattached_outputs() {
        assert!(!is_attached_to_desktop(0));
        assert!(is_attached_to_desktop(DISPLAY_DEVICE_ATTACHED_TO_DESKTOP));
        assert!(is_attached_to_desktop(
            DISPLAY_DEVICE_ATTACHED_TO_DESKTOP | 0x4
        ));
    }

    #[test]
    fn resolve_display_name_prefers_friendly_target_name() {
        let targets = vec![TargetNameInfo {
            friendly_name: "G27Q".to_string(),
            is_internal: false,
        }];
        assert_eq!(
            resolve_display_name(
                r"\\.\DISPLAY1",
                &targets,
                "Generic PnP Monitor",
                "NVIDIA GeForce RTX 5080"
            ),
            "G27Q"
        );
    }

    #[test]
    fn resolve_display_name_labels_empty_internal_panel() {
        let targets = vec![TargetNameInfo {
            friendly_name: String::new(),
            is_internal: true,
        }];
        assert_eq!(
            resolve_display_name(
                r"\\.\DISPLAY1",
                &targets,
                "Integrated Monitor",
                "Intel(R) Arc(TM) Graphics"
            ),
            "Built-in Display"
        );
        assert_eq!(
            resolve_display_name(
                r"\\.\DISPLAY1",
                &targets,
                "Generic PnP Monitor",
                "Intel(R) Arc(TM) Graphics"
            ),
            "Built-in Display"
        );
    }

    #[test]
    fn resolve_display_name_joins_unique_cloned_targets_and_falls_back() {
        let cloned = vec![
            TargetNameInfo {
                friendly_name: String::new(),
                is_internal: true,
            },
            TargetNameInfo {
                friendly_name: "XB271HU A".to_string(),
                is_internal: false,
            },
            TargetNameInfo {
                friendly_name: "XB271HU A".to_string(),
                is_internal: false,
            },
        ];
        assert_eq!(
            resolve_display_name(r"\\.\DISPLAY1", &cloned, "Generic PnP Monitor", "GPU"),
            "Built-in Display / XB271HU A"
        );
        assert_eq!(
            resolve_display_name(r"\\.\DISPLAY2", &[], "DELL U2723QE", "GPU"),
            "DELL U2723QE"
        );
        assert_eq!(
            resolve_display_name(r"\\.\DISPLAY2", &[], "Generic PnP Monitor", "GPU"),
            "GPU"
        );
        assert_eq!(
            resolve_display_name(r"\\.\DISPLAY2", &[], "", ""),
            r"\\.\DISPLAY2"
        );
    }
}
