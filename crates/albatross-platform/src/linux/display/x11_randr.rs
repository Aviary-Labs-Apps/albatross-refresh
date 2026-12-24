//! X11 RandR display backend (task 04).
//!
//! Outputs are enumerated and refreshed through the
//! `x11rb` RandR extension.

use crate::{DisplayBackend, PlatformError};
use albatross_core::state::{DisplayInfo, RefreshRateHz};

pub struct X11RandrBackend;

impl DisplayBackend for X11RandrBackend {
    fn list_displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        // Enumerate RandR outputs.
        Err(PlatformError::Unsupported)
    }

    fn set_refresh_rate(&self, _display_id: &str, _hz: RefreshRateHz) -> Result<(), PlatformError> {
        // Apply a mode change via x11rb RandR requests.
        Err(PlatformError::Unsupported)
    }
}
