//! On-demand Slint settings window lifecycle (task 06).
//!
//! The settings window is created when the tray reports
//! `Open Settings…` and is owned by the
//! `SettingsWindowHandle` until the process exits.

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::SettingsWindow;

/// Data needed to populate the settings window (mirrors the
/// `in` properties of the `SettingsWindow` component).
pub struct SettingsData {
    pub threshold_enabled: bool,
    pub auto_launch: bool,
    pub restore_on_exit: bool,
    pub status_line: String,
    pub display_names: Vec<String>,
    pub hz_options_ac: Vec<String>,
    pub hz_options_dc: Vec<String>,
    pub ac_selected: String,
    pub dc_selected: String,
}

fn string_model(values: &[String]) -> ModelRc<SharedString> {
    let items: Vec<SharedString> = values
        .iter()
        .map(|value| SharedString::from(value.as_str()))
        .collect();
    ModelRc::new(VecModel::from(items))
}

/// Holds the settings window, created on demand.
pub struct SettingsWindowHandle {
    window: Option<SettingsWindow>,
}

impl SettingsWindowHandle {
    pub fn new() -> Self {
        Self { window: None }
    }

    /// Create the window if it is not already open, populate it
    /// with `data`, and show it.
    pub fn open(&mut self, data: SettingsData) -> Result<(), String> {
        if self.window.is_none() {
            let window = SettingsWindow::new()
                .map_err(|err| format!("failed to create settings window: {err}"))?;
            window.set_threshold_enabled(data.threshold_enabled);
            window.set_auto_launch(data.auto_launch);
            window.set_restore_on_exit(data.restore_on_exit);
            window.set_status_line(SharedString::from(data.status_line.as_str()));
            window.set_display_names(string_model(&data.display_names));
            window.set_hz_options_ac(string_model(&data.hz_options_ac));
            window.set_hz_options_dc(string_model(&data.hz_options_dc));
            window.set_ac_selected(SharedString::from(data.ac_selected.as_str()));
            window.set_dc_selected(SharedString::from(data.dc_selected.as_str()));
            window
                .show()
                .map_err(|err| format!("failed to show settings window: {err}"))?;
            self.window = Some(window);
        }
        Ok(())
    }
}
