//! KDE Plasma (kscreen-doctor) display backend (task 04).
//!
//! `kscreen-doctor` is invoked directly (never via
//! `sh -c`) to inspect and apply mode changes.

use crate::{DisplayBackend, PlatformError};
use albatross_core::state::{DisplayInfo, RefreshRateHz};

pub struct KdeKscreenBackend;

impl DisplayBackend for KdeKscreenBackend {
    fn list_displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        // Run `kscreen-doctor` to inspect current modes.
        Err(PlatformError::Unsupported)
    }

    fn set_refresh_rate(&self, _display_id: &str, _hz: RefreshRateHz) -> Result<(), PlatformError> {
        // Apply the target mode via kscreen-doctor.
        Err(PlatformError::Unsupported)
    }
}
