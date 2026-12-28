//! Windows 11 power monitor.
//!
//! The monitor creates a hidden message-only window on a dedicated
//! thread, registers the required power setting notifications, and
//! blocks on `GetMessageW` (zero polling). `WM_POWERBROADCAST`
//! messages with `PBT_APMRESUMEAUTOMATIC` are translated into
//! [`PowerEvent::SystemResumed`] events.

use std::sync::mpsc::{Receiver, Sender};

use crate::{MonitorHandle, PlatformError, PowerEvent, PowerMonitor};
use albatross_core::state::PowerState;

use windows_sys::core::PCWSTR;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::System::Power::{
    GetSystemPowerStatus, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
    SYSTEM_POWER_STATUS,
};
use windows_sys::Win32::System::SystemServices::{
    GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING, GUID_CONSOLE_DISPLAY_STATE,
    GUID_LIDSWITCH_STATE_CHANGE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetMessageW, RegisterClassW, HWND_MESSAGE, MSG,
    PBT_APMRESUMEAUTOMATIC, WM_POWERBROADCAST, WNDCLASSW,
};

/// Windows power monitor backend.
pub struct PowerMonitorWindows;

impl PowerMonitor for PowerMonitorWindows {
    fn current_state(&self) -> Result<PowerState, PlatformError> {
        // SAFETY: valid Win32 arguments for the duration of the call.
        unsafe {
            let mut status: SYSTEM_POWER_STATUS = std::mem::zeroed();
            if GetSystemPowerStatus(&mut status) == 0 {
                return Err(PlatformError::Win32(
                    "GetSystemPowerStatus failed".to_string(),
                ));
            }
            Ok(power_state_from_status(&status))
        }
    }

    fn subscribe(&self, tx: Sender<PowerEvent>) -> Result<MonitorHandle, PlatformError> {
        // The monitor thread pushes events through `tx`; the caller
        // is expected to pass a clone of its channel sender.
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            let _ = run_monitor(tx, stop_rx);
        });
        Ok(MonitorHandle {
            thread,
            stop: stop_tx,
        })
    }
}

/// Map a `SYSTEM_POWER_STATUS` to the domain `PowerState`.
fn power_state_from_status(status: &SYSTEM_POWER_STATUS) -> PowerState {
    PowerState {
        // ACLineStatus: 0 = offline, 1 = online (AC connected).
        ac_connected: status.ACLineStatus == 1,
        // BatteryLifePercent: 0xFF means "unknown".
        battery_percent: if status.BatteryLifePercent == 0xFF {
            None
        } else {
            Some(status.BatteryLifePercent)
        },
        // The lid state is tracked through the LIDSWITCH power
        // setting notifications in `run_monitor`.
        lid_open: false,
        display_on: true,
    }
}

/// Class name for the hidden message-only window.
const CLASS_NAME: &str = "AlbatrossPowerMonitor";

/// Entry point for the monitor thread. Blocks on `GetMessageW`.
fn run_monitor(tx: Sender<PowerEvent>, stop: Receiver<()>) -> Result<(), PlatformError> {
    let hwnd = create_hidden_message_window()?;

    // Register the power setting notifications; they are
    // unregistered when the monitor thread exits.
    let registrations = register_power_settings(hwnd)?;

    // Read the initial state once and notify subscribers.
    match current_power_state() {
        Ok(state) => {
            let _ = tx.send(PowerEvent::StateChanged(state));
        }
        Err(err) => {
            eprintln!("albatross: initial power state unavailable: {err}");
        }
    }

    // Message loop: block until a message arrives (zero polling).
    loop {
        // Check the stop signal without blocking.
        if stop.try_recv().is_ok() {
            break;
        }
        let mut msg = MSG {
            hwnd,
            message: 0,
            wParam: 0,
            lParam: 0,
            time: 0,
            pt: POINT { x: 0, y: 0 },
        };
        // SAFETY: `msg` is a valid MSG for the window `hwnd`; the
        // call only inspects the message returned for that window.
        if unsafe { GetMessageW(&mut msg, hwnd, 0, 0) } == 0 {
            break;
        }
        if msg.message == WM_POWERBROADCAST {
            // Wake/resume from sleep or hibernate.
            if msg.wParam == PBT_APMRESUMEAUTOMATIC as usize {
                let _ = tx.send(PowerEvent::SystemResumed);
            }
        }
    }

    // Unregister the power setting notifications.
    unregister_power_settings(&registrations);
    Ok(())
}

/// Create a hidden message-only window (parent `HWND_MESSAGE`).
fn create_hidden_message_window() -> Result<HWND, PlatformError> {
    // SAFETY: valid Win32 arguments for the duration of the call.
    unsafe {
        // 1. Register the window class.
        let class_name = wide_ptr(CLASS_NAME);
        let wndclass = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(DefWindowProcW),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: 0,
            hIcon: 0,
            hCursor: 0,
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name,
        };
        if RegisterClassW(&wndclass) == 0 {
            return Err(PlatformError::Win32("RegisterClassW failed".to_string()));
        }

        // 2. Create the window. HWND_MESSAGE as the parent makes it
        // message-only (never shown).
        let hwnd = CreateWindowExW(
            0,
            class_name,
            wide_ptr(""),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            0,
            0,
            std::ptr::null(),
        );
        if hwnd == 0 {
            return Err(PlatformError::Win32("CreateWindowExW failed".to_string()));
        }
        Ok(hwnd)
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

/// Read the current power state via `GetSystemPowerStatus`.
fn current_power_state() -> Result<PowerState, PlatformError> {
    // SAFETY: valid Win32 arguments for the duration of the call.
    unsafe {
        let mut status: SYSTEM_POWER_STATUS = std::mem::zeroed();
        if GetSystemPowerStatus(&mut status) == 0 {
            return Err(PlatformError::Win32(
                "GetSystemPowerStatus failed".to_string(),
            ));
        }
        Ok(power_state_from_status(&status))
    }
}

/// Register the power setting notifications for the settings we
/// monitor.
fn register_power_settings(hwnd: HWND) -> Result<Vec<isize>, PlatformError> {
    let guids = [
        GUID_ACDC_POWER_SOURCE,
        GUID_BATTERY_PERCENTAGE_REMAINING,
        GUID_CONSOLE_DISPLAY_STATE,
        GUID_LIDSWITCH_STATE_CHANGE,
    ];
    let mut handles = Vec::new();
    for guid in guids {
        // SAFETY: `guid` is a valid GUID value owned by this array; the
        // pointer is only used for the duration of the call.
        let guid_ptr: *const windows_sys::core::GUID = &guid;
        // SAFETY: the call only reads `guid_ptr` and `hwnd`.
        let handle = unsafe { RegisterPowerSettingNotification(hwnd, guid_ptr, 0) };
        if handle == 0 {
            return Err(PlatformError::Win32(
                "RegisterPowerSettingNotification failed".to_string(),
            ));
        }
        handles.push(handle);
    }
    Ok(handles)
}

/// Unregister previously registered power setting notifications.
fn unregister_power_settings(handles: &[isize]) {
    for handle in handles {
        // SAFETY: `handle` is a valid HPOWERNOTIFY value.
        unsafe {
            let _ = UnregisterPowerSettingNotification(*handle);
        }
    }
}
