//! Runtime display-backend selection for Linux (task 04).
//!
//! The session environment (`XDG_CURRENT_DESKTOP`,
//! `XDG_SESSION_TYPE`, `WAYLAND_DISPLAY`) is inspected to
//! select one of the available backends: GNOME (Mutter),
//! KDE Plasma (kscreen-doctor), wlroots (Sway/Hyprland/...),
//! or the X11 RandR fallback.

use crate::DisplayBackend;
use albatross_core::state::DisplayMode;

pub mod gnome_mutter;
pub mod kde_kscreen;
pub mod wlroots;
pub mod x11_randr;

/// Which Linux display backend the runtime environment selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendKind {
    GnomeMutter,
    KdeKscreen,
    Wlroots,
    X11Randr,
    #[default]
    Unsupported,
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

/// Inspect the session environment to select the backend.
pub fn detect_backend_kind() -> BackendKind {
    if env_non_empty("XDG_CURRENT_DESKTOP")
        .as_deref()
        .is_some_and(|d| d.contains("GNOME"))
    {
        return BackendKind::GnomeMutter;
    }
    if env_non_empty("XDG_CURRENT_DESKTOP")
        .as_deref()
        .is_some_and(|d| d.contains("KDE"))
        || env_non_empty("XDG_SESSION_TYPE").as_deref() == Some("plasma")
    {
        return BackendKind::KdeKscreen;
    }
    if env_non_empty("WAYLAND_DISPLAY").is_some() {
        return BackendKind::Wlroots;
    }
    if env_non_empty("DISPLAY").is_some()
        || env_non_empty("XDG_SESSION_TYPE").as_deref() == Some("x11")
    {
        return BackendKind::X11Randr;
    }
    BackendKind::Unsupported
}

/// Detect internal (laptop) panels by connector name prefix.
pub fn is_internal_panel(name: &str) -> bool {
    let name = name.trim();
    name.starts_with("eDP-") || name.starts_with("LVDS-") || name.starts_with("DSI-")
}

/// Find a mode that matches the target resolution and desired
/// refresh rate.
pub fn find_mode_with_target_resolution<'a>(
    modes: &'a [DisplayMode],
    target: &DisplayMode,
) -> Option<&'a DisplayMode> {
    modes.iter().find(|m| {
        m.width == target.width
            && m.height == target.height
            && m.refresh_rate.0 == target.refresh_rate.0
    })
}

/// Create the display backend selected by the runtime environment.
pub fn create_backend() -> Result<Box<dyn DisplayBackend + Send + Sync>, crate::PlatformError> {
    match detect_backend_kind() {
        BackendKind::GnomeMutter => {
            Ok(Box::new(gnome_mutter::GnomeMutterBackend) as Box<dyn DisplayBackend + Send + Sync>)
        }
        BackendKind::KdeKscreen => {
            Ok(Box::new(kde_kscreen::KdeKscreenBackend) as Box<dyn DisplayBackend + Send + Sync>)
        }
        BackendKind::Wlroots => {
            Ok(Box::new(wlroots::WlrootsBackend) as Box<dyn DisplayBackend + Send + Sync>)
        }
        BackendKind::X11Randr => {
            Ok(Box::new(x11_randr::X11RandrBackend) as Box<dyn DisplayBackend + Send + Sync>)
        }
        BackendKind::Unsupported => Err(crate::PlatformError::Unsupported),
    }
}
