//! Windows display backend (task 03).
//!
//! Displays are enumerated via `EnumDisplayDevicesW` + `EnumDisplaySettingsW`.
//! Applying a mode clones the active `DEVMODEW`, sets only
//! `dmDisplayFrequency` (and `dmFields |= DM_DISPLAYFREQUENCY`),
//! tests with `CDS_TEST`, then applies with `ChangeDisplaySettingsExW`.
//! Built-in (laptop) panel identification via `QueryDisplayConfig` /
//! `DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL` is not available in
//! windows-sys 0.52 bindings and falls back to treating all
//! enumerated devices as external.

use crate::{DisplayBackend, PlatformError};
use albatross_core::state::{DisplayInfo, DisplayMode, RefreshRateHz};

use windows_sys::core::PCWSTR;
use windows_sys::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsW, CDS_TEST, DEVMODEW,
    DISPLAY_DEVICEW, DISP_CHANGE, DISP_CHANGE_BADMODE, DISP_CHANGE_FAILED, DISP_CHANGE_SUCCESSFUL,
    DM_DISPLAYFREQUENCY, ENUM_CURRENT_SETTINGS,
};

pub struct DisplayBackendWindows;

impl DisplayBackend for DisplayBackendWindows {
    fn list_displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        let devices = enumerate_display_devices()?;
        let mut infos = Vec::new();
        for dev in devices {
            let id = wide_to_string(&dev.DeviceName);
            let devmode = current_devmode(&id)?;
            let display = DisplayInfo {
                id: id.clone(),
                name: wide_to_string(&dev.DeviceString),
                // Built-in laptop panel detection is not available
                // through the windows-sys 0.52 bindings; see module
                // docs.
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

/// Enumerate display devices via `EnumDisplayDevicesW`.
fn enumerate_display_devices() -> Result<Vec<DISPLAY_DEVICEW>, PlatformError> {
    let mut devices = Vec::new();
    let mut index: u32 = 0;
    loop {
        // SAFETY: `dev` is a valid, zeroed DISPLAY_DEVICEW; the
        // call only writes into it.
        let mut dev: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        // SAFETY: the arguments are valid for the duration of the call.
        let ok = unsafe { EnumDisplayDevicesW(std::ptr::null(), index, &mut dev, 0) };
        if ok == 0 {
            break;
        }
        devices.push(dev);
        index += 1;
    }
    Ok(devices)
}

/// Get the current display settings (DEVMODEW) for a device.
fn current_devmode(device_name: &str) -> Result<DEVMODEW, PlatformError> {
    let name_ptr = wide_ptr(device_name);
    // SAFETY: `mode` is a valid, zeroed DEVMODEW; the call only
    // writes into it.
    let mut mode: DEVMODEW = unsafe { std::mem::zeroed() };
    // SAFETY: the arguments are valid for the duration of the call.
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
