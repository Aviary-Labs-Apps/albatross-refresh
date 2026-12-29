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
// 2x resolution for the 80x80 logical logo in the About modal.
const ABOUT_LOGO_SIZE: u32 = 160;
const SUPERSAMPLE: u32 = 4;
// Ignore stray near-invisible edge pixels (alpha 1..7) when trimming
// transparent padding around the brand assets.
const ALPHA_TRIM_THRESHOLD: u8 = 8;

/// Find the tight bounding box of pixels with alpha >= `ALPHA_TRIM_THRESHOLD`.
fn trim_transparent_bounds(img: &image::RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }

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

    found.then_some((min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
}

/// Bilinearly sample `img` in premultiplied RGBA space to avoid dark fringes
/// around transparent edges.
fn sample_premultiplied_bilinear(img: &image::RgbaImage, x: f64, y: f64) -> [f64; 4] {
    let (w, h) = img.dimensions();
    if x < -0.5 || y < -0.5 || x > (w as f64 - 0.5) || y > (h as f64 - 0.5) {
        return [0.0; 4];
    }
    let cx = x.clamp(0.0, (w - 1) as f64);
    let cy = y.clamp(0.0, (h - 1) as f64);
    let x0 = cx.floor() as u32;
    let y0 = cy.floor() as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = cx - x0 as f64;
    let fy = cy - y0 as f64;

    let premul = |px: u32, py: u32| -> [f64; 4] {
        let p = img.get_pixel(px, py);
        let a = f64::from(p[3]) / 255.0;
        [
            f64::from(p[0]) / 255.0 * a,
            f64::from(p[1]) / 255.0 * a,
            f64::from(p[2]) / 255.0 * a,
            a,
        ]
    };

    let p00 = premul(x0, y0);
    let p10 = premul(x1, y0);
    let p01 = premul(x0, y1);
    let p11 = premul(x1, y1);

    let mut out = [0.0; 4];
    for c in 0..4 {
        let top = p00[c] * (1.0 - fx) + p10[c] * fx;
        let bot = p01[c] * (1.0 - fx) + p11[c] * fx;
        out[c] = top * (1.0 - fy) + bot * fy;
    }
    out
}

/// Trim transparent padding and fit the image into a square canvas of
/// `size` pixels using 4x4 supersampled premultiplied-alpha resampling,
/// preserving aspect ratio with zero margin on the limiting axis.
fn render_tray_icon(img: &image::RgbaImage, size: u32) -> image::RgbaImage {
    if size == 0 {
        return image::RgbaImage::new(0, 0);
    }
    let Some((min_x, min_y, trim_w_u32, trim_h_u32)) = trim_transparent_bounds(img) else {
        return image::RgbaImage::new(size, size);
    };

    let max_x = min_x + trim_w_u32 - 1;
    let max_y = min_y + trim_h_u32 - 1;
    let trim_w = trim_w_u32 as f64;
    let trim_h = trim_h_u32 as f64;
    let trim_cx = (min_x as f64 + max_x as f64) * 0.5;
    let trim_cy = (min_y as f64 + max_y as f64) * 0.5;
    let inv_scale = trim_w.max(trim_h) / size as f64;
    let out_center = size as f64 * 0.5;
    let samples_per_axis = SUPERSAMPLE as f64;
    let total_samples = (SUPERSAMPLE * SUPERSAMPLE) as f64;

    let mut canvas = image::RgbaImage::new(size, size);
    for oy in 0..size {
        for ox in 0..size {
            let mut acc = [0.0f64; 4];
            for sy in 0..SUPERSAMPLE {
                let py = oy as f64 + (sy as f64 + 0.5) / samples_per_axis;
                let src_y = (py - out_center) * inv_scale + trim_cy;
                for sx in 0..SUPERSAMPLE {
                    let px = ox as f64 + (sx as f64 + 0.5) / samples_per_axis;
                    let src_x = (px - out_center) * inv_scale + trim_cx;
                    let sample = sample_premultiplied_bilinear(img, src_x, src_y);
                    for c in 0..4 {
                        acc[c] += sample[c];
                    }
                }
            }

            let a = (acc[3] / total_samples).clamp(0.0, 1.0);
            if a > 0.0 {
                let r = ((acc[0] / total_samples) / a).clamp(0.0, 1.0);
                let g = ((acc[1] / total_samples) / a).clamp(0.0, 1.0);
                let b = ((acc[2] / total_samples) / a).clamp(0.0, 1.0);
                canvas.put_pixel(
                    ox,
                    oy,
                    image::Rgba([
                        (r * 255.0).round() as u8,
                        (g * 255.0).round() as u8,
                        (b * 255.0).round() as u8,
                        (a * 255.0).round() as u8,
                    ]),
                );
            }
        }
    }
    canvas
}

/// Trim transparent padding and resize the logo cleanly into a square
/// canvas of `size` pixels using premultiplied-alpha Lanczos3 resampling.
fn render_about_logo(img: &image::RgbaImage, size: u32) -> image::RgbaImage {
    if size == 0 {
        return image::RgbaImage::new(0, 0);
    }
    let Some((min_x, min_y, trim_w, trim_h)) = trim_transparent_bounds(img) else {
        return image::RgbaImage::new(size, size);
    };

    let mut premul = image::Rgba32FImage::new(trim_w, trim_h);
    for y in 0..trim_h {
        for x in 0..trim_w {
            let p = img.get_pixel(min_x + x, min_y + y);
            let a = f32::from(p[3]) / 255.0;
            premul.put_pixel(
                x,
                y,
                image::Rgba([
                    f32::from(p[0]) / 255.0 * a,
                    f32::from(p[1]) / 255.0 * a,
                    f32::from(p[2]) / 255.0 * a,
                    a,
                ]),
            );
        }
    }

    let (dst_w, dst_h) = if trim_w >= trim_h {
        let h = ((u64::from(size) * u64::from(trim_h) + u64::from(trim_w) / 2) / u64::from(trim_w))
            .clamp(1, u64::from(size)) as u32;
        (size, h)
    } else {
        let w = ((u64::from(size) * u64::from(trim_w) + u64::from(trim_h) / 2) / u64::from(trim_h))
            .clamp(1, u64::from(size)) as u32;
        (w, size)
    };

    let resized =
        image::imageops::resize(&premul, dst_w, dst_h, image::imageops::FilterType::Lanczos3);
    let mut canvas = image::RgbaImage::new(size, size);
    let offset_x = (size - dst_w) / 2;
    let offset_y = (size - dst_h) / 2;
    for y in 0..dst_h {
        for x in 0..dst_w {
            let p = resized.get_pixel(x, y);
            let a = p[3].clamp(0.0, 1.0);
            if a > 0.0 {
                let r = (p[0] / a).clamp(0.0, 1.0);
                let g = (p[1] / a).clamp(0.0, 1.0);
                let b = (p[2] / a).clamp(0.0, 1.0);
                canvas.put_pixel(
                    offset_x + x,
                    offset_y + y,
                    image::Rgba([
                        (r * 255.0).round() as u8,
                        (g * 255.0).round() as u8,
                        (b * 255.0).round() as u8,
                        (a * 255.0).round() as u8,
                    ]),
                );
            }
        }
    }
    canvas
}

fn decode_theme_logo(dark: bool) -> Result<image::RgbaImage, String> {
    let (label, bytes) = if dark {
        (
            "albatross-dark-square.webp",
            include_bytes!("../../../assets/icons/albatross-dark-square.webp").as_slice(),
        )
    } else {
        (
            "albatross-light-square.webp",
            include_bytes!("../../../assets/icons/albatross-light-square.webp").as_slice(),
        )
    };
    let img =
        image::load_from_memory(bytes).map_err(|err| format!("failed to decode {label}: {err}"))?;
    Ok(img.into_rgba8())
}

/// Decode the embedded dark or light WebP logo, trim transparent padding,
/// and fit it to a 32x32 RGBA canvas.
pub fn load_tray_icon_for_theme(dark: bool) -> Result<TrayIconImage, String> {
    let img = decode_theme_logo(dark)?;
    let rgba = render_tray_icon(&img, TRAY_ICON_SIZE);
    let (width, height) = rgba.dimensions();
    Ok(TrayIconImage {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

/// Decode the embedded dark or light WebP logo, trim transparent padding,
/// and fit it to a 160x160 RGBA canvas for the About modal.
pub fn load_about_logo_for_theme(dark: bool) -> Result<TrayIconImage, String> {
    let img = decode_theme_logo(dark)?;
    let rgba = render_about_logo(&img, ABOUT_LOGO_SIZE);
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
                "expected icon to touch left edge (dark={dark})"
            );
            assert!(
                has_alpha_at_col(31),
                "expected icon to touch right edge (dark={dark})"
            );
        }
    }

    #[test]
    fn render_tray_icon_ignores_faint_edge_specks() {
        let mut img = image::RgbaImage::new(100, 100);
        // Faint speck outside the real mark.
        img.put_pixel(0, 0, image::Rgba([255, 255, 255, 1]));
        // Solid 20x10 rectangle in the center.
        for y in 45..55 {
            for x in 40..60 {
                img.put_pixel(x, y, image::Rgba([100, 180, 170, 255]));
            }
        }
        let fitted = render_tray_icon(&img, 32);
        assert_eq!(fitted.dimensions(), (32, 32));
        // Full 32px width filled; height scales proportionally to 16px centered vertically.
        assert!(fitted.get_pixel(0, 16)[3] > 0);
        assert!(fitted.get_pixel(31, 16)[3] > 0);
        assert_eq!(fitted.get_pixel(16, 0)[3], 0);
        assert_eq!(fitted.get_pixel(16, 31)[3], 0);
    }

    #[test]
    fn load_about_logo_decodes_both_theme_variants_at_160px() {
        for dark in [true, false] {
            let logo = load_about_logo_for_theme(dark).expect("decode about logo");
            assert_eq!(logo.width, ABOUT_LOGO_SIZE);
            assert_eq!(logo.height, ABOUT_LOGO_SIZE);
            assert_eq!(logo.rgba.len(), (logo.width * logo.height * 4) as usize);

            let has_alpha_at_col = |x: usize| {
                (0..logo.height as usize)
                    .any(|y| logo.rgba[(y * logo.width as usize + x) * 4 + 3] > 0)
            };
            assert!(
                has_alpha_at_col(0),
                "expected about logo to touch left edge (dark={dark})"
            );
            assert!(
                has_alpha_at_col((logo.width - 1) as usize),
                "expected about logo to touch right edge (dark={dark})"
            );
        }
    }
}
