//! OS-specific platform integration.
//!
//! This crate defines the platform traits (`PowerMonitor`, `DisplayBackend`)
//! that the Albatross daemon and app use to talk to OS-specific backends.
//! The concrete backends live behind `#[cfg(target_os = "windows")]`
//! (task 03) or `#[cfg(target_os = "linux")]` (task 04) modules.
//!
//! Domain types (`PowerState`, `DisplayInfo`, `DisplayMode`, `RefreshRateHz`)
//! are re-exported from `albatross-core`.

pub use albatross_core::state::{DisplayInfo, DisplayMode, PowerState, RefreshRateHz};

use std::sync::mpsc::Sender;

/// An event emitted by a power monitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PowerEvent {
    /// The power state changed (AC/battery/lid/display state).
    StateChanged(PowerState),
    /// The system resumed from a sleep/hibernate state.
    SystemResumed,
}

/// Errors returned by platform backends.
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    /// The operation is not supported on the current platform.
    #[error("operation not supported on this platform")]
    Unsupported,
    /// A Win32 API call failed (or returned a failure code).
    #[error("win32 api call failed: {0}")]
    Win32(String),
    /// An invalid argument was supplied.
    #[error("invalid argument: {0}")]
    Invalid(String),
}

/// Handle to a background monitor thread created via `PowerMonitor::subscribe`.
///
/// The handle keeps the monitor thread's `JoinHandle` alive and allows the
/// caller to stop the monitor on shutdown.
///
/// Note: the monitor thread blocks on `GetMessageW`, so a `stop()`
/// signal is only observed between messages unless the OS posts a
/// message in the meantime.
pub struct MonitorHandle {
    thread: std::thread::JoinHandle<()>,
    stop: std::sync::mpsc::Sender<()>,
}

impl MonitorHandle {
    /// Signal the monitor thread to stop and wait for it to exit.
    pub fn stop(self) -> Result<(), PlatformError> {
        let _ = self.stop.send(());
        self.thread
            .join()
            .map_err(|_| PlatformError::Win32("monitor thread panicked".to_string()))
    }
}

/// Platform power monitor: reports the current power state and exposes
/// power-event subscriptions.
pub trait PowerMonitor {
    /// Return the current power state.
    fn current_state(&self) -> Result<PowerState, PlatformError>;
    /// Subscribe to power events.
    ///
    /// The monitor spawns a background thread (a hidden message-only
    /// window) that owns the OS power notifications. Events are pushed
    /// to `tx`; the returned `MonitorHandle` can be used to stop the
    /// monitor thread.
    fn subscribe(&self, tx: Sender<PowerEvent>) -> Result<MonitorHandle, PlatformError>;
}

/// Platform display backend: enumerate displays and apply refresh rates.
pub trait DisplayBackend {
    /// List the detected displays and their supported refresh modes.
    fn list_displays(&self) -> Result<Vec<DisplayInfo>, PlatformError>;
    /// Set the refresh rate of the display with the given id.
    ///
    /// The requested rate must already be reported as supported by the
    /// display (safe-mode rule: never apply a rate that the backend did
    /// not report as supported at the current resolution).
    fn set_refresh_rate(&self, display_id: &str, hz: RefreshRateHz) -> Result<(), PlatformError>;
}

#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "linux")]
pub mod linux;

pub mod single_instance;
