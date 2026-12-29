//! Bug report, feature request, and general feedback client.
//!
//! Submits user-initiated reports to the Cloudflare Worker relay which
//! creates public GitHub issues in `Aviary-Labs-Apps/albatross-refresh`.
//! Runs strictly on demand on a one-shot background thread (zero polling).

use std::collections::BTreeSet;
use std::time::Duration;

use albatross_core::config::{AppConfig, ThemePreference};
use albatross_core::state::DisplayInfo;
use serde::{Deserialize, Serialize};
use ureq::tls::{TlsConfig, TlsProvider};
use ureq::Agent;

/// Default deployed Cloudflare Worker URL for submitting feedback.
///
/// Replace this constant with your deployed `workers.dev` URL (or custom
/// domain) after deploying `workers/feedback-relay`, or override it at
/// compile/runtime with `ALBATROSS_FEEDBACK_URL`.
pub const DEFAULT_FEEDBACK_ENDPOINT: &str =
    "https://albatross-feedback-relay.danieledwardharrington.workers.dev/issues";

const ALLOWED_ISSUE_URL_PREFIX: &str = "https://github.com/Aviary-Labs-Apps/albatross-refresh/";
const MIN_TITLE_LEN: usize = 3;
const MAX_TITLE_LEN: usize = 120;
const MIN_DESCRIPTION_LEN: usize = 10;
const MAX_DESCRIPTION_LEN: usize = 6_000;
const MAX_DIAGNOSTICS_LEN: usize = 4_000;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const GLOBAL_TIMEOUT: Duration = Duration::from_secs(15);

/// Category of submission sent to the feedback relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackKind {
    Bug,
    Feature,
    Feedback,
}

impl FeedbackKind {
    pub fn from_label(label: &str) -> Self {
        match label.trim().to_ascii_lowercase().as_str() {
            "feature" => Self::Feature,
            "feedback" => Self::Feedback,
            _ => Self::Bug,
        }
    }

    pub fn as_wire_str(self) -> &'static str {
        match self {
            Self::Bug => "bug",
            Self::Feature => "feature",
            Self::Feedback => "feedback",
        }
    }
}

/// JSON body sent to the Cloudflare Worker relay.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FeedbackPayload {
    pub kind: String,
    pub title: String,
    pub description: String,
    pub app_version: String,
    pub os: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<String>,
}

/// Validated submission ready to serialize and send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedSubmission {
    pub title: String,
    pub description: String,
}

/// Successful issue creation response from the relay.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct CreatedIssue {
    pub url: String,
    pub number: u64,
}

#[derive(Debug, Deserialize)]
struct ErrorResponse {
    error: String,
}

/// Resolve the feedback relay endpoint from runtime env, compile-time env,
/// or `DEFAULT_FEEDBACK_ENDPOINT`.
pub fn resolve_endpoint() -> Result<String, String> {
    let runtime = std::env::var("ALBATROSS_FEEDBACK_URL").ok();
    let compile_time = option_env!("ALBATROSS_FEEDBACK_URL");
    select_endpoint(runtime.as_deref(), compile_time, DEFAULT_FEEDBACK_ENDPOINT)
}

fn select_endpoint(
    runtime: Option<&str>,
    compile_time: Option<&str>,
    default: &str,
) -> Result<String, String> {
    let raw = runtime
        .filter(|s| !s.trim().is_empty())
        .or_else(|| compile_time.filter(|s| !s.trim().is_empty()))
        .unwrap_or(default)
        .trim();

    if raw.is_empty() {
        return Err("Feedback submission is not configured in this build yet.".to_string());
    }

    if !is_allowed_endpoint(raw) {
        return Err("Feedback endpoint must use HTTPS (or localhost for testing).".to_string());
    }

    Ok(raw.to_string())
}

fn is_allowed_endpoint(url: &str) -> bool {
    url.starts_with("https://")
        || url.starts_with("http://127.0.0.1")
        || url.starts_with("http://localhost")
}

/// Validate and normalize title and description before sending.
pub fn validate_submission(title: &str, description: &str) -> Result<ValidatedSubmission, String> {
    let normalized_title = title
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let title_len = normalized_title.chars().count();
    if !(MIN_TITLE_LEN..=MAX_TITLE_LEN).contains(&title_len) {
        return Err(format!(
            "Title must be between {MIN_TITLE_LEN} and {MAX_TITLE_LEN} characters."
        ));
    }

    let normalized_description = description.trim().to_string();
    let desc_len = normalized_description.chars().count();
    if !(MIN_DESCRIPTION_LEN..=MAX_DESCRIPTION_LEN).contains(&desc_len) {
        return Err(format!(
            "Details must be between {MIN_DESCRIPTION_LEN} and {MAX_DESCRIPTION_LEN} characters."
        ));
    }

    Ok(ValidatedSubmission {
        title: normalized_title,
        description: normalized_description,
    })
}

/// Build an anonymous diagnostic summary suitable for attaching to a GitHub issue.
///
/// Intentionally omits usernames, filesystem paths, and hardware serial numbers.
pub fn format_diagnostics(
    displays: &[DisplayInfo],
    active_display_id: Option<&str>,
    config: &AppConfig,
    runtime_status: &str,
) -> String {
    let mut lines = Vec::new();
    lines.push(format!("App version: {}", env!("CARGO_PKG_VERSION")));
    lines.push(format!(
        "OS: {} ({})",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    lines.push(format!("Status: {}", runtime_status.trim()));
    lines.push(format!(
        "Theme: {}",
        match config.theme {
            ThemePreference::Dark => "Dark",
            ThemePreference::Light => "Light",
            ThemePreference::System => "System",
        }
    ));
    lines.push(format!(
        "Launch at login: {} | Restore on exit: {}",
        config.launch_at_login, config.restore_on_exit
    ));
    lines.push(format!("Displays detected: {}", displays.len()));

    for (idx, display) in displays.iter().enumerate() {
        let mut hz_rates: BTreeSet<u32> = BTreeSet::new();
        for mode in &display.supported_modes {
            hz_rates.insert(mode.refresh_rate.0);
        }
        let rates_text = hz_rates
            .into_iter()
            .map(|hz| hz.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let display_kind = if display.is_internal {
            "internal"
        } else {
            "external"
        };
        let active_marker = if active_display_id == Some(display.id.as_str()) {
            ", active"
        } else {
            ""
        };
        let label = if display.name.trim().is_empty() {
            format!("Display {}", idx + 1)
        } else {
            display.name.trim().to_string()
        };
        lines.push(format!(
            "- {label} ({display_kind}{active_marker}): {}x{} @ {} Hz [supported: {rates_text} Hz]",
            display.current_mode.width,
            display.current_mode.height,
            display.current_mode.refresh_rate.0
        ));

        if let Some(rule) = config.displays.get(&display.id) {
            let ac = rule
                .ac_target_hz
                .map(|r| format!("{} Hz", r.0))
                .unwrap_or_else(|| "default".to_string());
            let dc = rule
                .dc_target_hz
                .map(|r| format!("{} Hz", r.0))
                .unwrap_or_else(|| "default".to_string());
            lines.push(format!(
                "  Rule: enabled={}, AC={ac}, DC={dc}, threshold={} ({}%)",
                rule.enabled, rule.threshold_enabled, rule.threshold_percent
            ));
        }
    }

    let joined = lines.join("\n");
    if joined.chars().count() > MAX_DIAGNOSTICS_LEN {
        joined.chars().take(MAX_DIAGNOSTICS_LEN).collect()
    } else {
        joined
    }
}

/// Build the payload to post to the relay.
pub fn build_payload(
    kind: FeedbackKind,
    validated: ValidatedSubmission,
    diagnostics: Option<String>,
) -> FeedbackPayload {
    let trimmed_diag = diagnostics
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty());
    FeedbackPayload {
        kind: kind.as_wire_str().to_string(),
        title: validated.title,
        description: validated.description,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        os: format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
        diagnostics: trimmed_diag,
    }
}

/// POST a validated feedback payload to the relay and return the created issue.
pub fn submit_feedback(endpoint: &str, payload: &FeedbackPayload) -> Result<CreatedIssue, String> {
    let agent: Agent = Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(GLOBAL_TIMEOUT))
        .http_status_as_error(false)
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .into();

    let mut response = agent
        .post(endpoint)
        .header(
            "User-Agent",
            concat!("albatross-app/", env!("CARGO_PKG_VERSION")),
        )
        .send_json(payload)
        .map_err(|err| format!("Could not send submission: {err}"))?;

    let status = response.status().as_u16();
    let body_text = response
        .body_mut()
        .read_to_string()
        .map_err(|err| format!("Could not read server response: {err}"))?;

    if (200..300).contains(&status) {
        let created: CreatedIssue = serde_json::from_str(&body_text)
            .map_err(|err| format!("Unexpected response from feedback server: {err}"))?;
        if !is_safe_github_issue_url(&created.url) {
            return Err("Server returned an unexpected issue URL.".to_string());
        }
        return Ok(created);
    }

    if let Ok(err_resp) = serde_json::from_str::<ErrorResponse>(&body_text) {
        if !err_resp.error.trim().is_empty() {
            return Err(err_resp.error);
        }
    }

    Err(format!("Server returned an error (HTTP {status})."))
}

/// Check that a URL points strictly to the Albatross GitHub repository.
pub fn is_safe_github_issue_url(url: &str) -> bool {
    url.starts_with(ALLOWED_ISSUE_URL_PREFIX)
}

/// Open a validated repository URL in the user's default browser.
pub fn open_issue_url(url: &str) -> Result<(), String> {
    if !is_safe_github_issue_url(url) {
        return Err("Refusing to open unexpected URL.".to_string());
    }
    webbrowser::open(url).map_err(|err| format!("Could not open browser: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use albatross_core::rules::DisplayRule;
    use albatross_core::state::{DisplayMode, RefreshRateHz};
    use std::collections::BTreeMap;

    fn sample_display() -> DisplayInfo {
        DisplayInfo {
            id: r"\\.\DISPLAY1".to_string(),
            name: "Built-in Display".to_string(),
            is_internal: true,
            current_mode: DisplayMode {
                width: 1920,
                height: 1200,
                refresh_rate: RefreshRateHz(165),
            },
            supported_modes: vec![
                DisplayMode {
                    width: 1920,
                    height: 1200,
                    refresh_rate: RefreshRateHz(60),
                },
                DisplayMode {
                    width: 1920,
                    height: 1200,
                    refresh_rate: RefreshRateHz(165),
                },
            ],
        }
    }

    #[test]
    fn kind_labels_round_trip() {
        assert_eq!(FeedbackKind::from_label("Bug"), FeedbackKind::Bug);
        assert_eq!(FeedbackKind::from_label("Feature"), FeedbackKind::Feature);
        assert_eq!(FeedbackKind::from_label("Feedback"), FeedbackKind::Feedback);
        assert_eq!(FeedbackKind::from_label("unknown"), FeedbackKind::Bug);
        assert_eq!(FeedbackKind::Feature.as_wire_str(), "feature");
    }

    #[test]
    fn validate_submission_rejects_short_and_long_fields() {
        assert!(validate_submission("ab", "Valid long description.").is_err());
        assert!(validate_submission("Valid title", "too short").is_err());
        let long_title = "x".repeat(MAX_TITLE_LEN + 1);
        assert!(validate_submission(&long_title, "Valid long description.").is_err());
        let long_desc = "x".repeat(MAX_DESCRIPTION_LEN + 1);
        assert!(validate_submission("Valid title", &long_desc).is_err());
    }

    #[test]
    fn validate_submission_normalizes_title_newlines() {
        let valid = validate_submission("  Line one\nline\ttwo  ", "  Something broke on wake.  ")
            .expect("valid submission");
        assert_eq!(valid.title, "Line one line two");
        assert_eq!(valid.description, "Something broke on wake.");
    }

    #[test]
    fn select_endpoint_prefers_runtime_and_enforces_https() {
        assert!(select_endpoint(None, None, "").is_err());
        assert!(select_endpoint(Some("http://example.com"), None, "").is_err());
        assert_eq!(
            select_endpoint(Some("http://127.0.0.1:8787"), None, "").expect("localhost allowed"),
            "http://127.0.0.1:8787"
        );
        assert_eq!(
            select_endpoint(
                None,
                Some("https://relay.example.workers.dev"),
                "https://fallback.example.com"
            )
            .expect("compile-time"),
            "https://relay.example.workers.dev"
        );
        assert_eq!(
            select_endpoint(
                Some("https://override.example.com"),
                Some("https://relay.example.workers.dev"),
                ""
            )
            .expect("runtime overrides compile-time"),
            "https://override.example.com"
        );
    }

    #[test]
    fn safe_github_issue_url_restricts_to_repo() {
        assert!(is_safe_github_issue_url(
            "https://github.com/Aviary-Labs-Apps/albatross-refresh/issues/42"
        ));
        assert!(!is_safe_github_issue_url("https://evil.example.com/phish"));
        assert!(!is_safe_github_issue_url(
            "https://github.com/other-org/other-repo/issues/1"
        ));
        assert!(!is_safe_github_issue_url("javascript:alert(1)"));
    }

    #[test]
    fn format_diagnostics_contains_display_and_rule_without_device_id() {
        let display = sample_display();
        let mut displays_map = BTreeMap::new();
        displays_map.insert(
            display.id.clone(),
            DisplayRule {
                enabled: true,
                ac_target_hz: Some(RefreshRateHz(165)),
                dc_target_hz: Some(RefreshRateHz(60)),
                threshold_enabled: true,
                threshold_percent: 80,
            },
        );
        let cfg = AppConfig {
            displays: displays_map,
            launch_at_login: true,
            restore_on_exit: false,
            theme: ThemePreference::Dark,
            ..AppConfig::default()
        };
        let text = format_diagnostics(&[display], Some(r"\\.\DISPLAY1"), &cfg, "165 Hz · AC");
        assert!(text.contains("Built-in Display (internal, active)"));
        assert!(text.contains("1920x1200 @ 165 Hz [supported: 60, 165 Hz]"));
        assert!(text.contains("Rule: enabled=true, AC=165 Hz, DC=60 Hz, threshold=true (80%)"));
        assert!(!text.contains(r"\\.\DISPLAY1"));
    }
}
