//! Atomic TOML configuration persistence for Albatross.
//!
//! The config is stored as TOML at a platform-appropriate path. Writes go
//! to a sibling temp file that is flushed and then renamed over the
//! destination, so a crash never leaves a half-written config behind.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::rules::DisplayRule;

/// Error type for config load/save operations.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// The config path is unusable (for example, it has no file name).
    #[error("config path is unavailable: {0}")]
    PathUnavailable(String),
    /// An I/O error occurred.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// The file content is not valid TOML or does not match the schema.
    #[error("failed to parse config: {0}")]
    Parse(String),
}

/// The user's theme preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemePreference {
    #[default]
    Dark,
    Light,
    System,
}

/// Albatross application configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default)]
    pub launch_at_login: bool,
    #[serde(default)]
    pub restore_on_exit: bool,
    #[serde(default = "default_debounce_ms")]
    pub debounce_ms: u64,
    #[serde(default)]
    pub displays: BTreeMap<String, DisplayRule>,
}

fn default_debounce_ms() -> u64 {
    400
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemePreference::default(),
            launch_at_login: false,
            restore_on_exit: false,
            debounce_ms: default_debounce_ms(),
            displays: BTreeMap::new(),
        }
    }
}

/// Loads the config at `path`, falling back to the default config when
/// the file does not exist.
pub fn load_or_default(path: &Path) -> Result<AppConfig, ConfigError> {
    match fs::read_to_string(path) {
        Ok(content) => parse_config(&content),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(AppConfig::default()),
        Err(err) => Err(err.into()),
    }
}

fn parse_config(content: &str) -> Result<AppConfig, ConfigError> {
    toml::from_str::<AppConfig>(content).map_err(|err| ConfigError::Parse(err.to_string()))
}

/// Atomically writes `config` to `path`.
///
/// The TOML payload is written to a sibling temp file, flushed, and then
/// renamed over the destination. The temp file is removed if anything
/// fails.
pub fn save_atomic(path: &Path, config: &AppConfig) -> Result<(), ConfigError> {
    let content = toml::to_string(config).map_err(|err| ConfigError::Parse(err.to_string()))?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    if !parent.exists() {
        fs::create_dir_all(parent).map_err(ConfigError::Io)?;
    }
    let file_name = path
        .file_name()
        .ok_or_else(|| ConfigError::PathUnavailable(path.display().to_string()))?;
    let tmp_path = parent.join(format!("{}.tmp", file_name.to_string_lossy()));
    let result = write_atomic_file(&tmp_path, path, &content);
    if result.is_err() {
        // Best effort cleanup: the temp file may be left behind on failure.
        let _ = fs::remove_file(&tmp_path);
    }
    result.map_err(ConfigError::from)
}

fn write_atomic_file(tmp_path: &Path, path: &Path, content: &str) -> std::io::Result<()> {
    let mut file = fs::File::create(tmp_path)?;
    file.write_all(content.as_bytes())?;
    file.flush()?;
    drop(file);
    fs::rename(tmp_path, path)
}

/// Returns the platform-appropriate base directory for config files.
pub fn config_dir() -> Result<PathBuf, ConfigError> {
    base_config_dir().ok_or_else(|| {
        ConfigError::PathUnavailable(
            "unable to determine the per-user config directory".to_string(),
        )
    })
}

/// The per-user config base directory: `%APPDATA%` on Windows and
/// `$XDG_CONFIG_HOME` (or `~/.config`) elsewhere. Resolved via the
/// environment so that `albatross-core` stays free of OS-specific
/// crates (see AGENTS.md).
#[cfg(target_os = "windows")]
fn base_config_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

#[cfg(not(target_os = "windows"))]
fn base_config_dir() -> Option<PathBuf> {
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(|home| PathBuf::from(home).join(".config")),
    }
}

/// Returns the platform-appropriate default config path:
/// `%APPDATA%\AviaryLabs\Albatross\config.toml` on Windows, and
/// `$XDG_CONFIG_HOME/albatross/config.toml` on other platforms.
pub fn default_config_path() -> Result<PathBuf, ConfigError> {
    let base = config_dir()?;
    Ok(if cfg!(target_os = "windows") {
        base.join("AviaryLabs").join("Albatross")
    } else {
        base.join("albatross")
    }
    .join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::RefreshRateHz;
    use std::collections::BTreeMap;

    fn sample_rule(
        enabled: bool,
        ac_hz: Option<u32>,
        dc_hz: Option<u32>,
        threshold_enabled: bool,
        threshold_percent: u8,
    ) -> DisplayRule {
        DisplayRule {
            enabled,
            ac_target_hz: ac_hz.map(RefreshRateHz),
            dc_target_hz: dc_hz.map(RefreshRateHz),
            threshold_enabled,
            threshold_percent,
        }
    }

    #[test]
    fn default_config_has_expected_values() {
        let config = AppConfig::default();
        assert_eq!(config.theme, ThemePreference::Dark);
        assert!(!config.launch_at_login);
        assert!(!config.restore_on_exit);
        assert_eq!(config.debounce_ms, 400);
        assert!(config.displays.is_empty());
    }

    #[test]
    fn default_config_loads_for_missing_file() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let path = dir.path().join("config.toml");
        let config = load_or_default(&path).expect("load default config");
        assert_eq!(config, AppConfig::default());
    }

    #[test]
    fn save_and_load_round_trips_config() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let path = dir.path().join("config.toml");
        let mut displays = BTreeMap::new();
        displays.insert(
            "laptop".to_string(),
            sample_rule(true, Some(144), Some(60), false, 0),
        );
        let config = AppConfig {
            theme: ThemePreference::Light,
            launch_at_login: true,
            restore_on_exit: false,
            debounce_ms: 250,
            displays,
        };
        save_atomic(&path, &config).expect("save config");
        let loaded = load_or_default(&path).expect("load config");
        assert_eq!(loaded, config);

        let content = fs::read_to_string(&path).expect("read saved config");
        assert!(content.contains("Light"), "expected Light theme: {content}");
    }

    #[test]
    fn save_atomic_overwrites_and_leaves_no_temp_files() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let path = dir.path().join("config.toml");
        let first = AppConfig::default();
        save_atomic(&path, &first).expect("first save");
        let second = AppConfig {
            debounce_ms: 1000,
            ..Default::default()
        };
        save_atomic(&path, &second).expect("second save");
        let loaded = load_or_default(&path).expect("load config");
        assert_eq!(loaded, second);

        let names: Vec<String> = fs::read_dir(dir.path())
            .expect("read dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec!["config.toml".to_string()]);
    }

    #[test]
    fn load_or_default_rejects_invalid_toml() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let path = dir.path().join("config.toml");
        fs::write(&path, "not [ valid toml").expect("write invalid config");
        let err = load_or_default(&path).expect_err("expected parse error");
        assert!(matches!(err, ConfigError::Parse(_)));
    }

    #[test]
    fn default_config_path_points_at_config_toml() {
        let path = default_config_path().expect("default config path");
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("config.toml")
        );
    }

    #[test]
    fn default_config_path_layout_matches_platform_spec() {
        let path = default_config_path().expect("default config path");
        let text = path.to_string_lossy();
        if cfg!(target_os = "windows") {
            assert!(text.contains("AviaryLabs"), "unexpected path: {text}");
        } else {
            assert!(text.contains("albatross"), "unexpected path: {text}");
        }
        assert!(text.ends_with("config.toml"), "unexpected path: {text}");
    }

    #[test]
    fn save_atomic_creates_missing_parent_directory() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let path = dir.path().join("nested").join("config.toml");
        let config = AppConfig::default();
        save_atomic(&path, &config).expect("save config");
        assert!(path.exists());
    }
}
