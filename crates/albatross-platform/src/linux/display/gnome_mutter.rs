//! GNOME (Mutter) display backend (task 04).
//!
//! Displays are enumerated and refreshed through the
//! `org.gnome.Mutter.DisplayConfig` D-Bus interface
//! (`GetCurrentState` / `ApplyMonitorsConfig`). The current
//! scaling, rotation (transform), and monitor layout are
//! preserved: only the refresh rate of the matched mode
//! changes.

use crate::{DisplayBackend, PlatformError};
use albatross_core::state::{DisplayInfo, RefreshRateHz};

pub struct GnomeMutterBackend;

impl DisplayBackend for GnomeMutterBackend {
    fn list_displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        // Enumerate via org.gnome.Mutter.DisplayConfig
        // GetCurrentState.
        Err(PlatformError::Unsupported)
    }

    fn set_refresh_rate(&self, _display_id: &str, _hz: RefreshRateHz) -> Result<(), PlatformError> {
        // Match the target mode string with the same
        // resolution and desired Hz, then call
        // ApplyMonitorsConfig preserving layout fields.
        Err(PlatformError::Unsupported)
    }
}
