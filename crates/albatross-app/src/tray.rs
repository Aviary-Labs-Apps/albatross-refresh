//! System tray (task 05).
//!
//! The tray is built from `tray-icon` (with the `ksni` feature on
//! Linux so it uses D-Bus StatusNotifierItem without GTK3). On
//! Windows, `TrayHandle` must be created and kept alive on the main
//! thread so the Slint/winit event loop pumps messages for the tray's
//! hidden Win32 window (right-click context menu, hover, etc.).
//!
//! Icons are embedded at compile time via `include_bytes!` and
//! decoded with the `image` crate, then downscaled to a 32x32 RGBA
//! buffer. The icon variant follows the OS theme (via `dark-light`),
//! not the app's internal Dark/Light setting.

use std::sync::Arc;

use albatross_core::state::DisplayInfo;
use tray_icon::menu::{
    CheckMenuItem, ContextMenu, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// Parsed action emitted from the tray context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Pause,
    OpenSettings,
    Quit,
    OverrideHz(u32),
    Unknown,
}

/// Model of the tray menu, derived from the current status and the
/// active display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenuModel {
    pub status_line: String,
    pub paused: bool,
    pub rates: Vec<u32>,
}

impl TrayMenuModel {
    pub fn from_status(status_line: String, paused: bool, display: Option<&DisplayInfo>) -> Self {
        let rates = match display {
            Some(display) => display
                .supported_modes
                .iter()
                .map(|m| m.refresh_rate.0)
                .collect(),
            None => Vec::new(),
        };
        Self {
            status_line,
            paused,
            rates,
        }
    }
}

/// A decoded tray icon (RGBA, 32x32).
pub struct TrayIconImage {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

const TRAY_ICON_SIZE: u32 = 32;
// Ignore stray near-invisible edge pixels (alpha 1..7) when trimming
// transparent padding around the brand PNGs.
const ALPHA_TRIM_THRESHOLD: u8 = 8;

/// Crop transparent padding and fit the image into a square canvas of
/// `size` pixels with zero margin on the limiting axis, preserving
/// aspect ratio.
fn trim_and_fit_square(img: &image::RgbaImage, size: u32) -> image::RgbaImage {
    let (w, h) = img.dimensions();
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0;
    let mut max_y = 0;
    let mut found = false;

    for (x, y, pixel) in img.enumerate_pixels() {
        if pixel[3] >= ALPHA_TRIM_THRESHOLD {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
            found = true;
        }
    }

    let cropped = if found {
        image::imageops::crop_imm(img, min_x, min_y, max_x - min_x + 1, max_y - min_y + 1)
            .to_image()
    } else {
        img.clone()
    };

    let (cw, ch) = cropped.dimensions();
    if cw == 0 || ch == 0 || size == 0 {
        return image::RgbaImage::new(size, size);
    }
    let (dst_w, dst_h) = if cw >= ch {
        let scaled_h = ((ch as f32 / cw as f32) * size as f32)
            .round()
            .clamp(1.0, size as f32) as u32;
        (size, scaled_h)
    } else {
        let scaled_w = ((cw as f32 / ch as f32) * size as f32)
            .round()
            .clamp(1.0, size as f32) as u32;
        (scaled_w, size)
    };

    let resized = image::imageops::resize(
        &cropped,
        dst_w,
        dst_h,
        image::imageops::FilterType::Lanczos3,
    );
    let mut canvas = image::RgbaImage::new(size, size);
    let offset_x = (size - dst_w) / 2;
    let offset_y = (size - dst_h) / 2;
    image::imageops::overlay(
        &mut canvas,
        &resized,
        i64::from(offset_x),
        i64::from(offset_y),
    );
    canvas
}

/// Decode the embedded dark or light PNG, trim transparent padding,
/// and fit it to a 32x32 RGBA canvas.
pub fn load_tray_icon_for_theme(dark: bool) -> Result<TrayIconImage, String> {
    let (label, bytes) = if dark {
        (
            "albatross-dark.png",
            include_bytes!("../../../assets/icons/albatross-dark.png").as_slice(),
        )
    } else {
        (
            "albatross-light.png",
            include_bytes!("../../../assets/icons/albatross-light.png").as_slice(),
        )
    };
    let img =
        image::load_from_memory(bytes).map_err(|err| format!("failed to decode {label}: {err}"))?;
    let rgba = trim_and_fit_square(&img.into_rgba8(), TRAY_ICON_SIZE);
    let (width, height) = rgba.dimensions();
    Ok(TrayIconImage {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

/// Parse a native menu item id into a [`TrayEvent`].
pub fn parse_menu_event_id(id: &str) -> TrayEvent {
    match id {
        "pause" => TrayEvent::Pause,
        "open_settings" => TrayEvent::OpenSettings,
        "quit" => TrayEvent::Quit,
        other => match other.parse::<u32>() {
            Ok(hz) => TrayEvent::OverrideHz(hz),
            Err(_) => TrayEvent::Unknown,
        },
    }
}

/// Live handle to the system tray icon and mutable menu items.
///
/// Must be created and dropped on the main thread (where the Slint
/// event loop pumps Win32 messages on Windows).
pub struct TrayHandle {
    tray: TrayIcon,
    status_item: MenuItem,
    pause_item: CheckMenuItem,
}

impl TrayHandle {
    /// Create the tray icon and context menu on the current thread.
    pub fn new(model: &TrayMenuModel, dark: bool) -> Result<Self, String> {
        let (menu, status_item, pause_item) = build_menu(model)?;
        let icon = build_icon(dark)?;
        let tray = TrayIconBuilder::new()
            .with_id("albatross")
            .with_menu(menu)
            .with_menu_on_right_click(true)
            .with_menu_on_left_click(true)
            .with_icon(icon)
            .with_tooltip("Albatross Refresh Control")
            .build()
            .map_err(|err| err.to_string())?;
        Ok(Self {
            tray,
            status_item,
            pause_item,
        })
    }

    /// Update the disabled status readout at the top of the menu.
    pub fn set_status(&self, text: &str) {
        self.status_item.set_text(text);
    }

    /// Return the current checked state of the pause toggle.
    pub fn is_paused(&self) -> bool {
        self.pause_item.is_checked()
    }

    /// Swap the tray icon to match the OS dark/light theme.
    pub fn set_icon_dark(&self, dark: bool) {
        if let Ok(icon) = build_icon(dark) {
            let _ = self.tray.set_icon(Some(icon));
        }
    }
}

/// Register the global menu event handler, forwarding parsed events
/// without blocking the tray window procedure.
pub fn install_menu_event_handler(on_event: impl Fn(TrayEvent) + Send + Sync + 'static) {
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        on_event(parse_menu_event_id(event.id.0.as_str()));
    })));
}

/// Clear the global menu event handler during shutdown.
pub fn clear_menu_event_handler() {
    MenuEvent::set_event_handler(None);
}

/// Detect whether the OS theme is currently dark.
pub fn os_theme_is_dark() -> bool {
    matches!(dark_light::detect(), Ok(dark_light::Mode::Dark))
}

/// Spawn an event-driven watcher for OS dark/light theme changes.
pub fn spawn_theme_watcher(on_change: impl Fn(bool) + Send + 'static) {
    std::thread::spawn(move || {
        let watcher = match dark_light::subscribe() {
            Ok(watcher) => watcher,
            Err(_) => return,
        };
        for mode in watcher.iter() {
            let is_dark = matches!(mode, dark_light::Mode::Dark);
            on_change(is_dark);
        }
    });
}

fn build_icon(dark: bool) -> Result<Icon, String> {
    let icon_img = load_tray_icon_for_theme(dark)?;
    Icon::from_rgba(icon_img.rgba, icon_img.width, icon_img.height).map_err(|err| err.to_string())
}

/// Build the tray menu (status line, separator, pause toggle,
/// override submenu, separator, open settings, quit).
fn build_menu(
    model: &TrayMenuModel,
) -> Result<(Box<dyn ContextMenu>, MenuItem, CheckMenuItem), String> {
    let menu = Menu::new();

    // Disabled status line.
    let status = MenuItem::new(model.status_line.clone(), false, None);
    menu.append(&status).map_err(|err| err.to_string())?;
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
    let mut rate_refs: Vec<&dyn IsMenuItem> = Vec::with_capacity(rate_items.len());
    for item in &rate_items {
        rate_refs.push(item);
    }
    let submenu = Submenu::with_items("Override Refresh Rate", true, &rate_refs)
        .map_err(|err| err.to_string())?;
    menu.append(&submenu).map_err(|err| err.to_string())?;

    menu.append(&PredefinedMenuItem::separator())
        .map_err(|err| err.to_string())?;

    let open = MenuItem::with_id("open_settings", "Open Settings…", true, None);
    menu.append(&open).map_err(|err| err.to_string())?;

    let quit = MenuItem::with_id("quit", "Quit Albatross", true, None);
    menu.append(&quit).map_err(|err| err.to_string())?;

    Ok((Box::new(menu), status, pause))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_menu_event_id_handles_known_and_override_ids() {
        assert_eq!(parse_menu_event_id("pause"), TrayEvent::Pause);
        assert_eq!(
            parse_menu_event_id("open_settings"),
            TrayEvent::OpenSettings
        );
        assert_eq!(parse_menu_event_id("quit"), TrayEvent::Quit);
        assert_eq!(parse_menu_event_id("144"), TrayEvent::OverrideHz(144));
        assert_eq!(parse_menu_event_id("invalid"), TrayEvent::Unknown);
    }

    #[test]
    fn load_tray_icon_decodes_both_theme_variants_without_horizontal_padding() {
        for dark in [true, false] {
            let icon = load_tray_icon_for_theme(dark).expect("decode tray icon");
            assert_eq!(icon.width, 32);
            assert_eq!(icon.height, 32);
            assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);

            let has_alpha_at_col =
                |x: usize| (0..icon.height as usize).any(|y| icon.rgba[(y * 32 + x) * 4 + 3] > 0);
            assert!(
                has_alpha_at_col(0),
                "expected trimmed icon to touch left edge (dark={dark})"
            );
            assert!(
                has_alpha_at_col(31),
                "expected trimmed icon to touch right edge (dark={dark})"
            );
        }
    }

    #[test]
    fn trim_and_fit_square_ignores_faint_edge_specks() {
        let mut img = image::RgbaImage::new(100, 100);
        // Faint speck outside the real mark.
        img.put_pixel(0, 0, image::Rgba([255, 255, 255, 1]));
        // Solid 20x10 rectangle in the center.
        for y in 45..55 {
            for x in 40..60 {
                img.put_pixel(x, y, image::Rgba([100, 180, 170, 255]));
            }
        }
        let fitted = trim_and_fit_square(&img, 32);
        assert_eq!(fitted.dimensions(), (32, 32));
        // Full 32px width filled; height scales proportionally to 16px centered vertically.
        assert!(fitted.get_pixel(0, 16)[3] > 0);
        assert!(fitted.get_pixel(31, 16)[3] > 0);
        assert_eq!(fitted.get_pixel(16, 0)[3], 0);
        assert_eq!(fitted.get_pixel(16, 31)[3], 0);
    }
}
