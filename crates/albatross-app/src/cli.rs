//! Headless CLI for the albatross app.
//!
//! Subcommands:
//! * `status` — print the config path, power state placeholder, and
//!   display rules.
//! * `list-modes` — print detected displays and supported refresh rates
//!   (wired to a mock backend until tasks 03/04 land real backends).
//! * `apply --hz <u32> [--display <id>]` — validate the requested rate
//!   against the mock backend and invoke the apply step.
//! * no subcommand — prints a placeholder message.

use albatross_core::config;
use albatross_core::state::{DisplayInfo, DisplayMode, RefreshRateHz};
use anyhow::Result;
use clap::{Parser, Subcommand};

/// Command-line interface.
#[derive(Parser, Debug)]
pub struct Cli {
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

// --- Mock display backend (tasks 03/04 will replace this) ---

fn mode(hz: u32) -> DisplayMode {
    DisplayMode {
        width: 1920,
        height: 1080,
        refresh_rate: RefreshRateHz(hz),
    }
}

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
                println!("daemon mode not yet implemented");
                Ok(())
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
        for info in mock_display_infos() {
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
        let displays = mock_display_infos();
        let target_id = match display {
            Some(id) => id.to_string(),
            None => match displays.first() {
                Some(info) => info.id.clone(),
                None => return Err("no displays detected".to_string()),
            },
        };
        let target = find_display(&displays, &target_id)
            .ok_or_else(|| format!("unknown display: {target_id}"))?;
        // Validate against the (mock) backend and invoke the apply step.
        mock_apply(target, hz)?;
        println!("applied {} Hz to display {}", hz, target.id);
        Ok(())
    }
}

/// Mock backend apply: validates that the requested rate is supported
/// by the target display.
fn mock_apply(display: &DisplayInfo, hz: u32) -> Result<(), String> {
    if !is_supported(display, hz) {
        return Err(format!(
            "refresh rate {hz} Hz is not supported by display {}",
            display.id
        ));
    }
    Ok(())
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
    fn mock_displays_have_expected_ids() {
        let displays = mock_display_infos();
        let ids: Vec<&str> = displays.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, vec!["display-0", "display-1"]);
    }

    #[test]
    fn is_supported_checks_display_rates() {
        let displays = mock_display_infos();
        let target = find_display(&displays, "display-0").expect("display-0");
        assert!(is_supported(target, 90));
        assert!(!is_supported(target, 30));
    }

    #[test]
    fn mock_apply_accepts_supported_hz_and_rejects_unsupported() {
        let displays = mock_display_infos();
        let target = find_display(&displays, "display-1").expect("display-1");
        assert!(mock_apply(target, 75).is_ok());
        assert!(mock_apply(target, 100).is_err());
    }
}
