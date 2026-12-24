//! System tray (task 05).
//!
//! The tray is built from `tray-icon` (with the `ksni` feature on
//! Linux so it uses D-Bus StatusNotifierItem without GTK3). Icons
//! are embedded at compile time via `include_bytes!` and decoded
//! with the `image` crate, then downscaled to a 32x32 RGBA buffer.
//! The icon variant is selected from the OS theme (via
//! `dark-light`), not from the app's internal Dark/Light setting.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use crate::daemon::{is_quit, lock_state, select_active_display, RuntimeState, TrayAction};
use albatross_core::state::DisplayInfo;
use albatross_platform::PlatformError;

use tray_icon::menu::{
    CheckMenuItem, ContextMenu, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// Model of the tray menu, derived from the shared runtime state
/// and the active display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenuModel {
    pub status_line: String,
    pub paused: bool,
    pub rates: Vec<u32>,
}

impl TrayMenuModel {
    pub fn from(state: &RuntimeState, display: &DisplayInfo) -> Self {
        Self {
            status_line: state.status_line.clone(),
            paused: state.paused,
            rates: display
                .supported_modes
                .iter()
                .map(|m| m.refresh_rate.0)
                .collect(),
        }
    }
}

/// A decoded tray icon (RGBA, 32x32).
pub struct TrayIconImage {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Decode an embedded PNG and downscale it to a 32x32 RGBA buffer.
pub fn load_tray_icon(path: &str) -> Result<TrayIconImage, String> {
    let img = match path {
        "../../../assets/icons/albatross-dark.png" => {
            let bytes = include_bytes!("../../../assets/icons/albatross-dark.png");
            image::load_from_memory(bytes)
                .map_err(|err| format!("failed to decode {path}: {err}"))?
        }
        _ => {
            let bytes = include_bytes!("../../../assets/icons/albatross-light.png");
            image::load_from_memory(bytes)
                .map_err(|err| format!("failed to decode {path}: {err}"))?
        }
    };
    // Downscale to a crisp tray size.
    let img = img.thumbnail(32, 32);
    let rgba = img.into_rgba8();
    Ok(TrayIconImage {
        rgba: rgba.into_raw(),
        width: 32,
        height: 32,
    })
}

/// Build the tray menu (status line, separator, pause toggle,
/// override submenu, separator, open settings, quit).
///
/// Also returns the `CheckMenuItem` handle for the pause toggle so
/// the checked state can be observed after clicks.
fn build_menu(model: &TrayMenuModel) -> Result<(Box<dyn ContextMenu>, CheckMenuItem), String> {
    let menu = Menu::new();

    // Disabled status line.
    let status = MenuItem::new(model.status_line.clone(), false, None);
    menu.append(&status).map_err(|err| err.to_string())?;
    // Separator.
    menu.append(&PredefinedMenuItem::separator())
        .map_err(|err| err.to_string())?;

    // Pause Automatic Switching (checkmark toggle).
    let pause = CheckMenuItem::with_id(
        "pause",
        "Pause Automatic Switching",
        true,
        model.paused,
        None,
    );
    menu.append(&pause).map_err(|err| err.to_string())?;

    // Override Refresh Rate submenu, populated with the active
    // panel's supported Hz.
    let rate_items: Vec<MenuItem> = model
        .rates
        .iter()
        .map(|&hz| MenuItem::with_id(hz.to_string(), format!("Override {hz} Hz"), true, None))
        .collect();
    let mut rate_refs: Vec<&dyn IsMenuItem> = Vec::new();
    for item in &rate_items {
        rate_refs.push(item);
    }
    let submenu = match Submenu::with_items("Override Refresh Rate", true, &rate_refs) {
        Ok(submenu) => submenu,
        Err(err) => return Err(err.to_string()),
    };
    menu.append(&submenu).map_err(|err| err.to_string())?;

    // Separator.
    menu.append(&PredefinedMenuItem::separator())
        .map_err(|err| err.to_string())?;

    // Open Settings…
    let open = MenuItem::with_id("open_settings", "Open Settings…", true, None);
    menu.append(&open).map_err(|err| err.to_string())?;

    // Quit Albatross.
    let quit = MenuItem::with_id("quit", "Quit Albatross", true, None);
    menu.append(&quit).map_err(|err| err.to_string())?;

    Ok((Box::new(menu), pause))
}

/// Create a tray icon for the given menu and OS theme.
fn create_tray(menu: Box<dyn ContextMenu>, dark: bool) -> Result<TrayIcon, String> {
    let path = if dark {
        "../../../assets/icons/albatross-dark.png"
    } else {
        "../../../assets/icons/albatross-light.png"
    };
    let icon_img = load_tray_icon(path)?;
    let icon = Icon::from_rgba(icon_img.rgba, icon_img.width, icon_img.height)
        .map_err(|err| err.to_string())?;
    TrayIconBuilder::new()
        .with_id("albatross")
        .with_menu(menu)
        .with_icon(icon)
        .with_tooltip("Albatross Refresh Control")
        .build()
        .map_err(|err| err.to_string())
}

/// Run the tray until a quit is requested.
///
/// Menu events are drained; the quit action sets `state.quit`.
pub fn run(
    state: Arc<Mutex<RuntimeState>>,
    displays: Vec<DisplayInfo>,
    apply_rate: Arc<dyn Fn(u32) -> Result<(), PlatformError> + Send + Sync>,
    open_tx: Sender<TrayAction>,
) -> Result<(), String> {
    // Build the model from the current state and the active display.
    let model = {
        let state_guard = lock_state(&state);
        match select_active_display(&displays) {
            Some(display) => TrayMenuModel::from(&state_guard, display),
            None => TrayMenuModel {
                status_line: "unknown".to_string(),
                paused: false,
                rates: Vec::new(),
            },
        }
    };
    let (menu_box, pause) = build_menu(&model)?;
    // Detect the OS theme (dark-light), not the app setting.
    let dark = os_theme_is_dark();
    let tray = create_tray(menu_box, dark)?;

    // Channel for OS theme changes (event-driven, not polling).
    let (dark_tx, dark_rx) = std::sync::mpsc::channel::<bool>();
    spawn_theme_watcher(dark_tx);

    // Drain menu events.
    loop {
        // Check for a quit request.
        if is_quit(&state) {
            break;
        }
        // Apply any OS theme change.
        while let Ok(dark_now) = dark_rx.try_recv() {
            let path = if dark_now {
                "../../../assets/icons/albatross-dark.png"
            } else {
                "../../../assets/icons/albatross-light.png"
            };
            if let Ok(img) = load_tray_icon(path) {
                if let Ok(icon) = Icon::from_rgba(img.rgba, img.width, img.height) {
                    let _ = tray.set_icon(Some(icon));
                }
            }
        }
        let event = match MenuEvent::receiver().recv() {
            Ok(event) => event,
            Err(_) => break,
        };
        match event.id.0.as_str() {
            "pause" => {
                // The native menu toggled the check; sync our
                // runtime state.
                let checked = pause.is_checked();
                if let Ok(mut st) = state.lock() {
                    st.paused = checked;
                }
            }
            "open_settings" => {
                // Clean event hook for task 06 (Slint UI).
                let _ = open_tx.send(TrayAction::OpenSettings);
            }
            "quit" => {
                if let Ok(mut st) = state.lock() {
                    st.quit = true;
                }
                break;
            }
            id => {
                // An override rate item: the id is the hz.
                if let Ok(hz) = id.parse::<u32>() {
                    if let Err(err) = apply_rate(hz) {
                        eprintln!("albatross: failed to apply {hz} Hz: {err}");
                    }
                }
            }
        }
    }
    Ok(())
}

fn os_theme_is_dark() -> bool {
    matches!(dark_light::detect(), Ok(dark_light::Mode::Dark))
}

fn spawn_theme_watcher(dark_tx: std::sync::mpsc::Sender<bool>) {
    std::thread::spawn(move || {
        let watcher = match dark_light::subscribe() {
            Ok(watcher) => watcher,
            Err(_) => return,
        };
        for mode in watcher.iter() {
            // Event-driven: the watcher only yields when the OS
            // theme changes.
            let is_dark = matches!(mode, dark_light::Mode::Dark);
            let _ = dark_tx.send(is_dark);
        }
    });
}
