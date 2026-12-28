//! Headless CLI for the albatross app.
//!
//! Subcommands:
//! * `status` — print the config path, power state placeholder, and
//!   display rules.
//! * `list-modes` — print detected displays and supported refresh rates
//!   (uses the real platform display backend on Windows; falls back to
//!   the mock backend elsewhere until task 04).
//! * `apply --hz <u32> [--display <id>]` — validate the requested rate
//!   against the backend and invoke the apply step.
//! * no subcommand — prints a placeholder message.

use albatross_core::config;
#[cfg(not(target_os = "windows"))]
use albatross_core::state::DisplayMode;
use albatross_core::state::{DisplayInfo, RefreshRateHz};
use anyhow::Result;
use clap::{Parser, Subcommand};

/// Command-line interface.
#[derive(Parser, Debug)]
pub struct Cli {
    /// Start in the system tray without opening the settings window.
    #[arg(long, alias = "minimized")]
    pub hidden: bool,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

/// Subcommands exposed by the CLI.
#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Print the config path, power state placeholder, and display rules.
    Status,
    /// Print detected displays and their supported refresh rates.
    ListModes,
    /// Apply a refresh rate (Hz) to a display.
    Apply {
        /// Target refresh rate in hertz.
        #[arg(long, required = true)]
        hz: u32,
        /// Display id to apply to (defaults to the first detected display).
        #[arg(long)]
        display: Option<String>,
    },
}

// --- Mock display backend (non-Windows fallback until task 04) ---

#[cfg(not(target_os = "windows"))]
fn mode(hz: u32) -> DisplayMode {
    DisplayMode {
        width: 1920,
        height: 1080,
        refresh_rate: RefreshRateHz(hz),
    }
}

#[cfg(not(target_os = "windows"))]
fn mock_display_infos() -> Vec<DisplayInfo> {
    vec![
        DisplayInfo {
            id: "display-0".to_string(),
            name: "Laptop".to_string(),
            is_internal: true,
            current_mode: mode(60),
            supported_modes: vec![mode(60), mode(90), mode(120), mode(144)],
        },
        DisplayInfo {
            id: "display-1".to_string(),
            name: "External".to_string(),
            is_internal: false,
            current_mode: mode(60),
            supported_modes: vec![mode(60), mode(75), mode(80)],
        },
    ]
}

#[cfg(not(target_os = "windows"))]
fn mock_apply(display: &DisplayInfo, hz: u32) -> Result<(), String> {
    if !is_supported(display, hz) {
        return Err(format!(
            "refresh rate {hz} Hz is not supported by display {}",
            display.id
        ));
    }
    Ok(())
}

fn find_display<'a>(displays: &'a [DisplayInfo], id: &str) -> Option<&'a DisplayInfo> {
    displays.iter().find(|display| display.id == id)
}

fn supported_hz(display: &DisplayInfo) -> Vec<u32> {
    display
        .supported_modes
        .iter()
        .map(|m| m.refresh_rate.0)
        .collect()
}

fn is_supported(display: &DisplayInfo, hz: u32) -> bool {
    display
        .supported_modes
        .iter()
        .any(|m| m.refresh_rate.0 == hz)
}

/// Collect the detected displays.
///
/// On Windows this uses the real platform `DisplayBackend`; on other
/// platforms it falls back to the mock backend (task 04 adds Linux
/// backends).
fn collect_displays() -> Result<Vec<DisplayInfo>, String> {
    #[cfg(target_os = "windows")]
    {
        use albatross_platform::windows::display_backend::DisplayBackendWindows;
        use albatross_platform::DisplayBackend;
        let backend = DisplayBackendWindows;
        backend
            .list_displays()
            .map_err(|err| format!("display backend error: {err}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(mock_display_infos())
    }
}

/// Invoke the apply step on the real display backend when available.
fn apply_refresh_rate(display: &DisplayInfo, hz: u32) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use albatross_platform::windows::display_backend::DisplayBackendWindows;
        use albatross_platform::DisplayBackend;
        let backend = DisplayBackendWindows;
        backend
            .set_refresh_rate(&display.id, RefreshRateHz(hz))
            .map_err(|err| format!("failed to set refresh rate: {err}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        mock_apply(display, hz)
    }
}

// --- Status display formatting ---

fn describe_opt_hz(hz: &Option<RefreshRateHz>) -> String {
    match hz {
        Some(rate) => format!("{}", rate.0),
        None => "none".to_string(),
    }
}

// --- CLI entry point ---

impl Cli {
    pub fn execute(&self) -> Result<()> {
        match &self.command {
            None => {
                // No subcommand: start the daemon + tray on the main
                // event loop. Show the settings window on manual launch;
                // stay quiet in the tray when started with `--hidden`.
                let show_settings = !self.hidden;
                crate::daemon::start(show_settings).map_err(anyhow::Error::msg)
            }
            Some(Commands::Status) => self.status().map_err(anyhow::Error::msg),
            Some(Commands::ListModes) => self.list_modes().map_err(anyhow::Error::msg),
            Some(Commands::Apply { hz, display }) => self
                .apply(*hz, display.as_deref())
                .map_err(anyhow::Error::msg),
        }
    }

    fn status(&self) -> Result<(), String> {
        let path = config::default_config_path()
            .map_err(|err| format!("failed to determine config path: {err}"))?;
        println!("config path: {}", path.display());
        println!("power state: unknown (placeholder: no power backend yet)");
        let app_config = config::load_or_default(&path)
            .map_err(|err| format!("failed to load config: {err}"))?;
        if app_config.displays.is_empty() {
            println!("display rules: none");
        } else {
            println!("display rules:");
            for (id, rule) in &app_config.displays {
                println!(
                    "  display rule {id}: enabled={}, ac_target_hz={}, dc_target_hz={}, threshold_enabled={}, threshold_percent={}",
                    rule.enabled,
                    describe_opt_hz(&rule.ac_target_hz),
                    describe_opt_hz(&rule.dc_target_hz),
                    rule.threshold_enabled,
                    rule.threshold_percent,
                );
            }
        }
        Ok(())
    }

    fn list_modes(&self) -> Result<(), String> {
        for info in collect_displays()? {
            let rates = supported_hz(&info)
                .iter()
                .map(|hz| hz.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            println!(
                "display {} ({}): supported Hz: {}",
                info.id, info.name, rates
            );
        }
        Ok(())
    }

    fn apply(&self, hz: u32, display: Option<&str>) -> Result<(), String> {
        let displays = collect_displays()?;
        let target_id = match display {
            Some(id) => id.to_string(),
            None => match displays.first() {
                Some(info) => info.id.clone(),
                None => return Err("no displays detected".to_string()),
            },
        };
        let target = find_display(&displays, &target_id)
            .ok_or_else(|| format!("unknown display: {target_id}"))?;
        // Safe mode: never apply a rate that the display did not report
        // as supported.
        if !is_supported(target, hz) {
            return Err(format!(
                "refresh rate {hz} Hz is not supported by display {}",
                target.id
            ));
        }
        // Invoke the apply step on the real backend when available.
        apply_refresh_rate(target, hz)?;
        println!("applied {} Hz to display {}", hz, target.id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn cli_parses_status_subcommand() {
        let cli = Cli::try_parse_from(["albatross", "status"]).expect("parse cli");
        assert!(matches!(cli.command, Some(Commands::Status)));
    }

    #[test]
    fn cli_parses_apply_with_hz_and_optional_display() {
        let cli =
            Cli::try_parse_from(["albatross", "apply", "--hz", "90", "--display", "display-0"])
                .expect("parse cli");
        match &cli.command {
            Some(Commands::Apply { hz, display }) => {
                assert_eq!(*hz, 90);
                assert_eq!(display.as_deref(), Some("display-0"));
            }
            other => panic!("expected apply, got {other:?}"),
        }
    }

    #[test]
    fn cli_rejects_apply_without_hz() {
        assert!(Cli::try_parse_from(["albatross", "apply"]).is_err());
    }

    #[test]
    fn cli_defaults_to_showing_settings_and_accepts_hidden_flag() {
        let default_cli = Cli::try_parse_from(["albatross"]).expect("parse default cli");
        assert!(default_cli.command.is_none());
        assert!(!default_cli.hidden);

        let hidden_cli = Cli::try_parse_from(["albatross", "--hidden"]).expect("parse hidden cli");
        assert!(hidden_cli.command.is_none());
        assert!(hidden_cli.hidden);

        let minimized_cli =
            Cli::try_parse_from(["albatross", "--minimized"]).expect("parse minimized cli");
        assert!(minimized_cli.command.is_none());
        assert!(minimized_cli.hidden);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn mock_displays_have_expected_ids() {
        let displays = mock_display_infos();
        let ids: Vec<&str> = displays.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, vec!["display-0", "display-1"]);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn is_supported_checks_display_rates() {
        let displays = mock_display_infos();
        let target = find_display(&displays, "display-0").expect("display-0");
        assert!(is_supported(target, 90));
        assert!(!is_supported(target, 30));
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn mock_apply_accepts_supported_hz_and_rejects_unsupported() {
        let displays = mock_display_infos();
        let target = find_display(&displays, "display-1").expect("display-1");
        assert!(mock_apply(target, 75).is_ok());
        assert!(mock_apply(target, 100).is_err());
    }
}
