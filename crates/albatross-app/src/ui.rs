//! On-demand Slint settings window lifecycle (task 06).
//!
//! The settings window is instantiated when opened and dropped
//! immediately on close so zero rendered UI stays alive in memory.

use slint::{
    CloseRequestResponse, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer,
    SharedString, VecModel,
};

use crate::tray::TrayIconImage;
use crate::{SettingsWindow, Theme};

/// Data needed to populate the settings window (mirrors the
/// properties of `SettingsWindow`).
pub struct SettingsData {
    pub status_hz: String,
    pub status_power: String,
    pub status_kind: i32,
    pub display_names: Vec<String>,
    pub selected_display: String,
    pub display_enabled: bool,
    pub hz_options_ac: Vec<String>,
    pub hz_options_dc: Vec<String>,
    pub ac_selected: String,
    pub dc_selected: String,
    pub threshold_enabled: bool,
    pub threshold_percent: u8,
    pub auto_launch: bool,
    pub restore_on_exit: bool,
    pub theme_mode: String,
    pub is_dark: bool,
    pub error_message: String,
}

/// Callback handlers wired onto the settings window when created.
pub struct SettingsCallbacks {
    pub on_display_selected: Box<dyn Fn(String)>,
    pub on_display_enabled_toggled: Box<dyn Fn(bool)>,
    pub on_ac_hz_selected: Box<dyn Fn(String)>,
    pub on_dc_hz_selected: Box<dyn Fn(String)>,
    pub on_threshold_toggled: Box<dyn Fn(bool)>,
    pub on_threshold_percent_changed: Box<dyn Fn(i32)>,
    pub on_auto_launch_toggled: Box<dyn Fn(bool)>,
    pub on_restore_on_exit_toggled: Box<dyn Fn(bool)>,
    pub on_theme_selected: Box<dyn Fn(String)>,
    pub on_feedback_submit: Box<dyn Fn(String, String, String, bool)>,
    pub on_feedback_open_url: Box<dyn Fn(String)>,
    pub on_feedback_closed: Box<dyn Fn()>,
    pub on_about_opened: Box<dyn Fn()>,
    pub on_about_open_link: Box<dyn Fn(String)>,
    pub on_close: Box<dyn Fn()>,
}

fn string_model(values: &[String]) -> ModelRc<SharedString> {
    let items: Vec<SharedString> = values
        .iter()
        .map(|value| SharedString::from(value.as_str()))
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn apply_data_to_window(window: &SettingsWindow, data: &SettingsData) {
    window.global::<Theme>().set_is_dark(data.is_dark);
    window.set_status_hz(SharedString::from(data.status_hz.as_str()));
    window.set_status_power(SharedString::from(data.status_power.as_str()));
    window.set_status_kind(data.status_kind);
    window.set_display_names(string_model(&data.display_names));
    window.set_selected_display(SharedString::from(data.selected_display.as_str()));
    window.set_display_enabled(data.display_enabled);
    window.set_hz_options_ac(string_model(&data.hz_options_ac));
    window.set_hz_options_dc(string_model(&data.hz_options_dc));
    window.set_ac_selected(SharedString::from(data.ac_selected.as_str()));
    window.set_dc_selected(SharedString::from(data.dc_selected.as_str()));
    window.set_threshold_enabled(data.threshold_enabled);
    window.set_threshold_percent(i32::from(data.threshold_percent));
    window.set_auto_launch(data.auto_launch);
    window.set_restore_on_exit(data.restore_on_exit);
    window.set_theme_mode(SharedString::from(data.theme_mode.as_str()));
    window.set_error_message(SharedString::from(data.error_message.as_str()));
}

/// Holds the settings window strictly while open (dropped on close).
pub struct SettingsWindowHandle {
    window: Option<SettingsWindow>,
}

impl SettingsWindowHandle {
    pub fn new() -> Self {
        Self { window: None }
    }

    /// Create the window if not open, populate it with `data`, wire
    /// callbacks, and show it. If already open, refresh its data and
    /// bring it to the front.
    pub fn open(&mut self, data: SettingsData, callbacks: SettingsCallbacks) -> Result<(), String> {
        if let Some(window) = &self.window {
            apply_data_to_window(window, &data);
            window
                .show()
                .map_err(|err| format!("failed to show settings window: {err}"))?;
            return Ok(());
        }

        let window = SettingsWindow::new()
            .map_err(|err| format!("failed to create settings window: {err}"))?;
        apply_data_to_window(&window, &data);

        window.on_display_selected(move |value| {
            (callbacks.on_display_selected)(value.to_string());
        });
        window.on_display_enabled_toggled(move |checked| {
            (callbacks.on_display_enabled_toggled)(checked);
        });
        window.on_ac_hz_selected(move |value| {
            (callbacks.on_ac_hz_selected)(value.to_string());
        });
        window.on_dc_hz_selected(move |value| {
            (callbacks.on_dc_hz_selected)(value.to_string());
        });
        window.on_threshold_toggled(move |checked| {
            (callbacks.on_threshold_toggled)(checked);
        });
        window.on_threshold_percent_changed(move |value| {
            (callbacks.on_threshold_percent_changed)(value);
        });
        window.on_auto_launch_toggled(move |checked| {
            (callbacks.on_auto_launch_toggled)(checked);
        });
        window.on_restore_on_exit_toggled(move |checked| {
            (callbacks.on_restore_on_exit_toggled)(checked);
        });
        window.on_theme_selected(move |value| {
            (callbacks.on_theme_selected)(value.to_string());
        });
        window.on_feedback_submit(move |kind, title, description, include_diag| {
            (callbacks.on_feedback_submit)(
                kind.to_string(),
                title.to_string(),
                description.to_string(),
                include_diag,
            );
        });
        window.on_feedback_open_url(move |url| {
            (callbacks.on_feedback_open_url)(url.to_string());
        });
        window.on_feedback_closed(move || {
            (callbacks.on_feedback_closed)();
        });
        window.on_about_opened(move || {
            (callbacks.on_about_opened)();
        });
        window.on_about_open_link(move |target| {
            (callbacks.on_about_open_link)(target.to_string());
        });

        let on_close = callbacks.on_close;
        window.window().on_close_requested(move || {
            on_close();
            CloseRequestResponse::HideWindow
        });

        window
            .show()
            .map_err(|err| format!("failed to show settings window: {err}"))?;
        self.window = Some(window);
        Ok(())
    }

    /// Drop the window handle so all Slint UI resources are freed.
    pub fn close(&mut self) {
        self.window = None;
    }

    /// Refresh all fields if the settings window is currently open.
    pub fn refresh(&self, data: &SettingsData) {
        if let Some(window) = &self.window {
            apply_data_to_window(window, data);
        }
    }

    /// Update only the status readout if the window is open.
    pub fn update_status(&self, status_hz: &str, status_power: &str, status_kind: i32) {
        if let Some(window) = &self.window {
            window.set_status_hz(SharedString::from(status_hz));
            window.set_status_power(SharedString::from(status_power));
            window.set_status_kind(status_kind);
        }
    }

    /// Update the live theme tokens without recreating the window.
    pub fn set_theme_dark(&self, is_dark: bool, theme_mode: &str) {
        if let Some(window) = &self.window {
            window.global::<Theme>().set_is_dark(is_dark);
            window.set_theme_mode(SharedString::from(theme_mode));
        }
    }

    /// Update the inline error message if the window is open.
    pub fn set_error(&self, message: &str) {
        if let Some(window) = &self.window {
            window.set_error_message(SharedString::from(message));
        }
    }

    /// Update whether a feedback submission is currently in flight.
    pub fn set_feedback_submitting(&self, submitting: bool) {
        if let Some(window) = &self.window {
            window.set_feedback_submitting(submitting);
        }
    }

    /// Update the inline error message inside the feedback modal.
    pub fn set_feedback_error(&self, message: &str) {
        if let Some(window) = &self.window {
            window.set_feedback_error(SharedString::from(message));
        }
    }

    /// Show the created GitHub issue URL inside the feedback modal.
    pub fn set_feedback_success(&self, issue_url: &str) {
        if let Some(window) = &self.window {
            window.set_feedback_submitting(false);
            window.set_feedback_error(SharedString::from(""));
            window.set_feedback_issue_url(SharedString::from(issue_url));
        }
    }

    /// Return whether the About modal is currently open.
    pub fn is_about_open(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(SettingsWindow::get_about_open)
    }

    /// Update the logo image displayed inside the About modal.
    pub fn set_about_logo(&self, logo: &TrayIconImage) {
        if let Some(window) = &self.window {
            let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                &logo.rgba,
                logo.width,
                logo.height,
            );
            window.set_about_logo(Image::from_rgba8(buffer));
        }
    }

    /// Update the inline error message inside the About modal.
    pub fn set_about_error(&self, message: &str) {
        if let Some(window) = &self.window {
            window.set_about_error(SharedString::from(message));
        }
    }
}
