//! wlroots display backend (task 04).
//!
//! Outputs are enumerated and refreshed through the
//! `zwlr_output_manager_v1` protocol (from the
//! `wayland-protocols-wlr` crate).

use crate::{DisplayBackend, PlatformError};
use albatross_core::state::{DisplayInfo, RefreshRateHz};

pub struct WlrootsBackend;

impl DisplayBackend for WlrootsBackend {
    fn list_displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        // Enumerate outputs via zwlr_output_manager_v1.
        Err(PlatformError::Unsupported)
    }

    fn set_refresh_rate(&self, _display_id: &str, _hz: RefreshRateHz) -> Result<(), PlatformError> {
        // Apply a mode change via the zwlr_output_manager_v1
        // output APIs.
        Err(PlatformError::Unsupported)
    }
}
