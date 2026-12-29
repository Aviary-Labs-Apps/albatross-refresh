//! Daemon and main-thread application controller (tasks 05 & 06).
//!
//! Threading architecture:
//! * **Main thread:** owns `TrayHandle` (so Windows pumps messages for
//!   the tray icon's hidden HWND), `SettingsWindowHandle` (created on
//!   demand and dropped on close), and runs
//!   `slint::run_event_loop_until_quit()`.
//! * **Daemon thread:** owns the platform `PowerMonitor` and runs the
//!   event-driven decision loop (zero polling: blocks on `recv()` when
//!   idle, and uses `recv_timeout(remaining)` only during an active
//!   debounce window).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use albatross_core::config::{self, AppConfig, ThemePreference};
use albatross_core::debounce::PowerDebouncer;
use albatross_core::rules::{self, DisplayRule};
use albatross_core::state::{DisplayInfo, PowerState, RefreshRateHz, TargetTier};
use albatross_platform::{DisplayBackend, PlatformError, PowerEvent, PowerMonitor};

use crate::feedback::{self, FeedbackKind};
use crate::tray::{self, TrayEvent, TrayHandle, TrayMenuModel};
use crate::ui::{SettingsCallbacks, SettingsData, SettingsWindowHandle};

const DEFAULT_THRESHOLD_PERCENT: u8 = 80;
const MIN_THRESHOLD_PERCENT: u8 = 10;
const MAX_THRESHOLD_PERCENT: u8 = 95;
pub const REPO_URL: &str = "https://github.com/Aviary-Labs-Apps/albatross-refresh";
pub const ORG_URL: &str = "https://github.com/Aviary-Labs-Apps";

/// Snapshot of runtime status sent from the daemon thread to the UI/tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusSnapshot {
    pub status_line: String,
    pub status_hz: String,
    pub status_power: String,
    pub status_kind: i32,
    pub applied_hz: Option<RefreshRateHz>,
}

/// Commands sent from the main thread (UI / tray) to the daemon thread.
#[derive(Debug, Clone)]
pub enum DaemonCommand {
    ConfigUpdated(AppConfig),
    SetPaused(bool),
    OverrideHz(u32),
    Shutdown,
}

enum DaemonMessage {
    Power(PowerEvent),
    Command(DaemonCommand),
}

/// Shared runtime state observed across the daemon and main thread.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeState {
    pub paused: bool,
    pub status_line: String,
    pub status_hz: String,
    pub status_power: String,
    pub status_kind: i32,
    pub applied_hz: Option<RefreshRateHz>,
}

/// A debounced power-state pipeline (pure, testable).
pub struct TransitionPipeline {
    debouncer: PowerDebouncer,
    pending: Option<PowerState>,
    pending_since: Option<Instant>,
}

impl TransitionPipeline {
    pub fn new(duration: Duration) -> Self {
        Self {
            debouncer: PowerDebouncer::with_duration(duration),
            pending: None,
            pending_since: None,
        }
    }

    pub fn set_duration(&mut self, duration: Duration) {
        self.debouncer = PowerDebouncer::with_duration(duration);
        if let Some(since) = self.pending_since {
            self.debouncer.record_transition(since);
        }
    }

    /// Record a new power state, (re)starting the debounce window.
    pub fn record(&mut self, state: PowerState, now: Instant) {
        self.pending = Some(state);
        self.pending_since = Some(now);
        self.debouncer.record_transition(now);
    }

    /// Remaining wait time if a transition is currently pending.
    pub fn remaining_until_settled(&self, now: Instant) -> Option<Duration> {
        let since = self.pending_since?;
        let deadline = since + self.debouncer.duration();
        Some(deadline.saturating_duration_since(now))
    }

    /// Return (and clear) the pending state once the debounce window
    /// has elapsed.
    pub fn take_settled(&mut self, now: Instant) -> Option<PowerState> {
        if self.pending.is_some() && self.debouncer.is_settled(now) {
            self.pending_since = None;
            self.debouncer.reset();
            self.pending.take()
        } else {
            None
        }
    }
}

/// The headless event-driven daemon.
pub struct Daemon {
    config: AppConfig,
    power_monitor: Box<dyn PowerMonitor + Send>,
    display_backend: Arc<dyn DisplayBackend + Send + Sync>,
    pipeline: TransitionPipeline,
    current_tier: Option<TargetTier>,
    applied_hz: Option<RefreshRateHz>,
    last_power: Option<PowerState>,
    active_display_id: Option<String>,
    displays: Vec<DisplayInfo>,
    state: Arc<Mutex<RuntimeState>>,
}

impl Daemon {
    pub fn new(
        config: AppConfig,
        power_monitor: Box<dyn PowerMonitor + Send>,
        display_backend: Arc<dyn DisplayBackend + Send + Sync>,
        displays: Vec<DisplayInfo>,
        state: Arc<Mutex<RuntimeState>>,
    ) -> Self {
        let active_display_id = select_active_display(&displays).map(|d| d.id.clone());
        let applied_hz = select_active_display(&displays).map(|d| d.current_mode.refresh_rate);
        let debounce = Duration::from_millis(config.debounce_ms);
        Self {
            config,
            power_monitor,
            display_backend,
            pipeline: TransitionPipeline::new(debounce),
            current_tier: None,
            applied_hz,
            last_power: None,
            active_display_id,
            displays,
            state,
        }
    }

    /// Run the daemon loop on a background thread until `Shutdown`.
    pub fn run(
        mut self,
        cmd_rx: Receiver<DaemonCommand>,
        on_status: impl Fn(StatusSnapshot) + Send + 'static,
    ) {
        if let Ok(power) = self.power_monitor.current_state() {
            self.apply_state(power, false, &on_status);
        } else {
            self.publish_status(&on_status);
        }

        let (msg_tx, msg_rx) = mpsc::channel::<DaemonMessage>();

        let (power_tx, power_rx) = mpsc::channel::<PowerEvent>();
        let _monitor_handle = match self.power_monitor.subscribe(power_tx) {
            Ok(handle) => Some(handle),
            Err(err) => {
                eprintln!("albatross: failed to subscribe to power events: {err}");
                None
            }
        };

        let power_fwd_tx = msg_tx.clone();
        std::thread::spawn(move || {
            while let Ok(event) = power_rx.recv() {
                if power_fwd_tx.send(DaemonMessage::Power(event)).is_err() {
                    break;
                }
            }
        });

        std::thread::spawn(move || {
            while let Ok(cmd) = cmd_rx.recv() {
                let is_shutdown = matches!(cmd, DaemonCommand::Shutdown);
                if msg_tx.send(DaemonMessage::Command(cmd)).is_err() || is_shutdown {
                    break;
                }
            }
        });

        loop {
            // Zero polling: block indefinitely when no debounce window
            // is active; wait only until the exact deadline otherwise.
            let next_msg = match self.pipeline.remaining_until_settled(Instant::now()) {
                Some(wait) => match msg_rx.recv_timeout(wait) {
                    Ok(msg) => Some(msg),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                },
                None => match msg_rx.recv() {
                    Ok(msg) => Some(msg),
                    Err(_) => break,
                },
            };

            if let Some(msg) = next_msg {
                match msg {
                    DaemonMessage::Power(PowerEvent::StateChanged(power)) => {
                        self.pipeline.record(power, Instant::now());
                    }
                    DaemonMessage::Power(PowerEvent::SystemResumed) => {
                        if let Ok(power) = self.power_monitor.current_state() {
                            self.pipeline.record(power, Instant::now());
                        }
                    }
                    DaemonMessage::Command(DaemonCommand::ConfigUpdated(new_config)) => {
                        self.pipeline
                            .set_duration(Duration::from_millis(new_config.debounce_ms));
                        self.config = new_config;
                        let power = self
                            .last_power
                            .clone()
                            .or_else(|| self.power_monitor.current_state().ok());
                        if let Some(power) = power {
                            self.apply_state(power, true, &on_status);
                        } else {
                            self.publish_status(&on_status);
                        }
                    }
                    DaemonMessage::Command(DaemonCommand::SetPaused(paused)) => {
                        {
                            let mut guard = lock_state(&self.state);
                            guard.paused = paused;
                        }
                        if !paused {
                            if let Some(power) = self.last_power.clone() {
                                self.apply_state(power, false, &on_status);
                            }
                        } else {
                            self.publish_status(&on_status);
                        }
                    }
                    DaemonMessage::Command(DaemonCommand::OverrideHz(hz)) => {
                        self.apply_override(hz, &on_status);
                    }
                    DaemonMessage::Command(DaemonCommand::Shutdown) => break,
                }
            }

            if let Some(power) = self.pipeline.take_settled(Instant::now()) {
                self.apply_state(power, false, &on_status);
            }
        }

        self.restore();
    }

    fn apply_override(&mut self, hz: u32, on_status: &impl Fn(StatusSnapshot)) {
        let Some(display) = self.active_display() else {
            return;
        };
        if !display
            .supported_modes
            .iter()
            .any(|m| m.refresh_rate.0 == hz)
        {
            eprintln!("albatross: ignoring unsupported override rate {hz} Hz");
            return;
        }
        let id = display.id.clone();
        if let Err(err) = self
            .display_backend
            .set_refresh_rate(&id, RefreshRateHz(hz))
        {
            eprintln!("albatross: failed to apply {hz} Hz: {err}");
            return;
        }
        self.applied_hz = Some(RefreshRateHz(hz));
        self.publish_status(on_status);
    }

    /// Restore the configured AC target (or max available) on exit
    /// when `restore_on_exit` is enabled.
    fn restore(&self) {
        if !self.config.restore_on_exit {
            return;
        }
        let rule = self.rule_for_active();
        let rates = match self.active_display() {
            Some(display) => supported_hz(display),
            None => Vec::new(),
        };
        let target = rules::resolve_target_hz(&rule, &rates, TargetTier::High);
        if let Some(id) = &self.active_display_id {
            if let Err(err) = self.display_backend.set_refresh_rate(id, target) {
                eprintln!("albatross: failed to restore refresh rate: {err}");
            }
        }
    }

    /// Apply a settled power state through the decision engine.
    fn apply_state(
        &mut self,
        power: PowerState,
        force_reapply_tier: bool,
        on_status: &impl Fn(StatusSnapshot),
    ) {
        let rule = self.rule_for_active();
        let paused = is_paused(&self.state);
        let decision = rules::evaluate_transition(self.current_tier, &power, &rule, paused);
        let tier_to_apply = match decision {
            rules::Decision::SwitchTo { tier, .. } => Some(tier),
            rules::Decision::NoChange
                if force_reapply_tier && !paused && rule.enabled && power.display_on =>
            {
                self.current_tier
            }
            rules::Decision::NoChange => None,
        };
        if let Some(tier) = tier_to_apply {
            let rates = match self.active_display() {
                Some(display) => supported_hz(display),
                None => Vec::new(),
            };
            let target = rules::resolve_target_hz(&rule, &rates, tier);
            // Idempotency: never re-apply an unchanged rate.
            if self.applied_hz != Some(target) {
                if let Some(id) = &self.active_display_id {
                    if let Err(err) = self.display_backend.set_refresh_rate(id, target) {
                        eprintln!("albatross: failed to set refresh rate: {err}");
                    } else {
                        self.applied_hz = Some(target);
                    }
                } else {
                    self.applied_hz = Some(target);
                }
            }
            self.current_tier = Some(tier);
        }
        self.last_power = Some(power);
        self.publish_status(on_status);
    }

    fn publish_status(&self, on_status: &impl Fn(StatusSnapshot)) {
        let rule = self.rule_for_active();
        let status_line = format_status_line(self.last_power.as_ref(), self.applied_hz);
        let (status_hz, status_power) =
            format_status_parts(self.last_power.as_ref(), self.applied_hz);
        let status_kind = compute_status_kind(self.last_power.as_ref(), &rule, self.current_tier);
        let snapshot = {
            let mut guard = lock_state(&self.state);
            guard.status_line = status_line.clone();
            guard.status_hz = status_hz.clone();
            guard.status_power = status_power.clone();
            guard.status_kind = status_kind;
            guard.applied_hz = self.applied_hz;
            StatusSnapshot {
                status_line,
                status_hz,
                status_power,
                status_kind,
                applied_hz: self.applied_hz,
            }
        };
        on_status(snapshot);
    }

    fn rule_for_active(&self) -> DisplayRule {
        match self
            .active_display_id
            .as_deref()
            .and_then(|id| self.config.displays.get(id))
        {
            Some(rule) => rule.clone(),
            None => default_rule_for_display(true),
        }
    }

    fn active_display(&self) -> Option<&DisplayInfo> {
        select_active_display(&self.displays)
    }
}

fn default_rule_for_display(enabled: bool) -> DisplayRule {
    DisplayRule {
        enabled,
        ac_target_hz: None,
        dc_target_hz: None,
        threshold_enabled: false,
        threshold_percent: DEFAULT_THRESHOLD_PERCENT,
    }
}

/// Lock the shared runtime state, recovering from a poisoned mutex so
/// a panic cannot deadlock shutdown.
pub(crate) fn lock_state(state: &Arc<Mutex<RuntimeState>>) -> MutexGuard<'_, RuntimeState> {
    match state.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub(crate) fn is_paused(state: &Arc<Mutex<RuntimeState>>) -> bool {
    lock_state(state).paused
}

/// Select the active display: the first internal (built-in panel)
/// display, otherwise the first display.
pub fn select_active_display(displays: &[DisplayInfo]) -> Option<&DisplayInfo> {
    displays
        .iter()
        .find(|d| d.is_internal)
        .or_else(|| displays.first())
}

fn supported_hz(display: &DisplayInfo) -> Vec<RefreshRateHz> {
    display
        .supported_modes
        .iter()
        .map(|m| m.refresh_rate)
        .collect()
}

/// Map power state, rule, and current tier to a badge color index:
/// `0` = High / AC (`accent_primary`),
/// `1` = Eco / Battery (`status_eco`),
/// `2` = Threshold armed (`status_threshold`).
pub fn compute_status_kind(
    power: Option<&PowerState>,
    rule: &DisplayRule,
    current_tier: Option<TargetTier>,
) -> i32 {
    let Some(power) = power else {
        return 0;
    };
    if power.ac_connected {
        return 0;
    }
    if rule.threshold_enabled
        && power
            .battery_percent
            .is_some_and(|pct| pct >= rule.threshold_percent)
    {
        return 2;
    }
    if current_tier == Some(TargetTier::Low) {
        1
    } else {
        0
    }
}

/// Format the status readout for the tray menu.
pub fn format_status_line(power: Option<&PowerState>, hz: Option<RefreshRateHz>) -> String {
    let Some(hz) = hz else {
        return "unknown".to_string();
    };
    match power {
        Some(power) if power.ac_connected => format!("{} Hz · AC", hz.0),
        Some(power) => {
            let percent = power
                .battery_percent
                .map(|p| p.to_string())
                .unwrap_or_else(|| "?".to_string());
            format!("{} Hz · Battery {}%", hz.0, percent)
        }
        None => format!("{} Hz · AC", hz.0),
    }
}

/// Format separate refresh-rate and power-state strings for the settings
/// window status header.
pub fn format_status_parts(
    power: Option<&PowerState>,
    hz: Option<RefreshRateHz>,
) -> (String, String) {
    let hz_label = match hz {
        Some(rate) => format!("{} Hz", rate.0),
        None => "Unknown".to_string(),
    };
    let power_label = match power {
        Some(power) if power.ac_connected => "Plugged in (AC)".to_string(),
        Some(power) => match power.battery_percent {
            Some(percent) => format!("On battery · {percent}%"),
            None => "On battery".to_string(),
        },
        None => "Detecting power state".to_string(),
    };
    (hz_label, power_label)
}

/// Resolve an About modal link identifier strictly to its allowlisted URL.
pub fn resolve_about_url(target: &str) -> Option<&'static str> {
    match target {
        "repo" => Some(REPO_URL),
        "org" => Some(ORG_URL),
        _ => None,
    }
}

fn theme_mode_label(pref: ThemePreference) -> &'static str {
    match pref {
        ThemePreference::Dark => "Dark",
        ThemePreference::Light => "Light",
        ThemePreference::System => "System",
    }
}

fn parse_theme_mode(label: &str) -> ThemePreference {
    match label {
        "Light" => ThemePreference::Light,
        "System" => ThemePreference::System,
        _ => ThemePreference::Dark,
    }
}

fn effective_is_dark(pref: ThemePreference, os_dark: bool) -> bool {
    match pref {
        ThemePreference::Dark => true,
        ThemePreference::Light => false,
        ThemePreference::System => os_dark,
    }
}

// --- Platform backend creation ---

type BackendPair = Result<
    (
        Box<dyn PowerMonitor + Send>,
        Arc<dyn DisplayBackend + Send + Sync>,
    ),
    PlatformError,
>;

#[cfg(target_os = "windows")]
fn create_backends() -> BackendPair {
    use albatross_platform::windows::display_backend::DisplayBackendWindows;
    use albatross_platform::windows::power_monitor::PowerMonitorWindows;
    Ok((
        Box::new(PowerMonitorWindows),
        Arc::new(DisplayBackendWindows),
    ))
}

#[cfg(target_os = "linux")]
fn create_backends() -> BackendPair {
    use albatross_platform::linux::display;
    use albatross_platform::linux::upower::LinuxPowerMonitor;
    let display_backend = display::create_backend()?;
    Ok((Box::new(LinuxPowerMonitor), Arc::from(display_backend)))
}

// --- Main-thread controller (tray + on-demand settings window) ---

struct AppController {
    config_path: PathBuf,
    config: AppConfig,
    displays: Vec<DisplayInfo>,
    active_display_id: Option<String>,
    selected_display_id: Option<String>,
    runtime_state: Arc<Mutex<RuntimeState>>,
    daemon_tx: Sender<DaemonCommand>,
    tray: TrayHandle,
    settings_ui: SettingsWindowHandle,
    os_dark: bool,
    last_error: String,
    feedback_request_id: u64,
    shutdown_sent: bool,
}

thread_local! {
    static CONTROLLER: RefCell<Option<AppController>> = const { RefCell::new(None) };
}

fn with_controller(f: impl FnOnce(&mut AppController)) {
    CONTROLLER.with(|cell| {
        if let Some(controller) = cell.borrow_mut().as_mut() {
            f(controller);
        }
    });
}

/// Build unique, human-readable dropdown labels aligned 1:1 with `displays`.
/// Duplicate names are disambiguated with a 1-based suffix (e.g. `"G27Q (2)"`).
fn format_display_labels(displays: &[DisplayInfo]) -> Vec<String> {
    let base_names: Vec<String> = displays
        .iter()
        .map(|d| {
            let trimmed = d.name.trim();
            if trimmed.is_empty() {
                d.id.clone()
            } else {
                trimmed.to_string()
            }
        })
        .collect();

    let mut counts: HashMap<&str, usize> = HashMap::new();
    for name in &base_names {
        *counts.entry(name.as_str()).or_insert(0) += 1;
    }

    let mut seen: HashMap<&str, usize> = HashMap::new();
    base_names
        .iter()
        .map(|name| {
            if counts.get(name.as_str()).copied().unwrap_or(0) > 1 {
                let idx = seen.entry(name.as_str()).or_insert(0);
                *idx += 1;
                format!("{name} ({idx})")
            } else {
                name.clone()
            }
        })
        .collect()
}

/// Resolve a dropdown label produced by `format_display_labels` back to
/// its stable `DisplayInfo::id`.
fn display_id_for_label<'a>(displays: &'a [DisplayInfo], label: &str) -> Option<&'a str> {
    let labels = format_display_labels(displays);
    labels
        .iter()
        .position(|item| item == label)
        .and_then(|idx| displays.get(idx))
        .map(|d| d.id.as_str())
}

impl AppController {
    fn selected_display(&self) -> Option<&DisplayInfo> {
        let selected_id = self.selected_display_id.as_deref()?;
        self.displays
            .iter()
            .find(|d| d.id == selected_id)
            .or_else(|| select_active_display(&self.displays))
    }

    fn rule_for(&self, id: &str) -> DisplayRule {
        match self.config.displays.get(id) {
            Some(rule) => rule.clone(),
            None => {
                let default_enabled = self.active_display_id.as_deref() == Some(id);
                default_rule_for_display(default_enabled)
            }
        }
    }

    fn update_rule(&mut self, id: &str, update: impl FnOnce(&mut DisplayRule)) {
        let default_enabled = self.active_display_id.as_deref() == Some(id);
        let entry = self
            .config
            .displays
            .entry(id.to_string())
            .or_insert_with(|| default_rule_for_display(default_enabled));
        update(entry);
    }

    fn build_settings_data(&self) -> SettingsData {
        let runtime = lock_state(&self.runtime_state).clone();
        let display = self.selected_display();
        let display_names = format_display_labels(&self.displays);
        let selected_display_id = display.map(|d| d.id.as_str()).unwrap_or("");
        let selected_display = display
            .and_then(|target| {
                self.displays
                    .iter()
                    .position(|d| d.id == target.id)
                    .and_then(|idx| display_names.get(idx).cloned())
            })
            .unwrap_or_default();
        let rule = if selected_display_id.is_empty() {
            default_rule_for_display(false)
        } else {
            self.rule_for(selected_display_id)
        };
        let rates: Vec<RefreshRateHz> = display.map(supported_hz).unwrap_or_default();
        let hz_options: Vec<String> = rates.iter().map(|r| r.0.to_string()).collect();
        let ac_selected = rules::resolve_target_hz(&rule, &rates, TargetTier::High)
            .0
            .to_string();
        let dc_selected = rules::resolve_target_hz(&rule, &rates, TargetTier::Low)
            .0
            .to_string();
        let threshold_percent = if rule.threshold_percent == 0 {
            DEFAULT_THRESHOLD_PERCENT
        } else {
            rule.threshold_percent
                .clamp(MIN_THRESHOLD_PERCENT, MAX_THRESHOLD_PERCENT)
        };
        SettingsData {
            status_hz: if runtime.status_hz.is_empty() {
                "Unknown".to_string()
            } else {
                runtime.status_hz
            },
            status_power: if runtime.status_power.is_empty() {
                "Detecting power state".to_string()
            } else {
                runtime.status_power
            },
            status_kind: runtime.status_kind,
            display_names,
            selected_display,
            display_enabled: rule.enabled,
            hz_options_ac: hz_options.clone(),
            hz_options_dc: hz_options,
            ac_selected,
            dc_selected,
            threshold_enabled: rule.threshold_enabled,
            threshold_percent,
            auto_launch: self.config.launch_at_login,
            restore_on_exit: self.config.restore_on_exit,
            theme_mode: theme_mode_label(self.config.theme).to_string(),
            is_dark: effective_is_dark(self.config.theme, self.os_dark),
            error_message: self.last_error.clone(),
        }
    }

    fn save_and_notify(&mut self) {
        match config::save_atomic(&self.config_path, &self.config) {
            Ok(()) => {
                self.last_error.clear();
                self.settings_ui.set_error("");
                let _ = self
                    .daemon_tx
                    .send(DaemonCommand::ConfigUpdated(self.config.clone()));
            }
            Err(err) => {
                let message = format!("Failed to save settings: {err}");
                eprintln!("albatross: {message}");
                self.last_error = message.clone();
                self.settings_ui.set_error(&message);
            }
        }
    }

    fn open_settings(&mut self) {
        let data = self.build_settings_data();
        let callbacks = build_settings_callbacks();
        if let Err(err) = self.settings_ui.open(data, callbacks) {
            eprintln!("albatross: failed to open settings window: {err}");
        }
    }

    fn refresh_settings(&self) {
        let data = self.build_settings_data();
        self.settings_ui.refresh(&data);
    }

    fn handle_tray_event(&mut self, event: TrayEvent) {
        match event {
            TrayEvent::Pause => {
                let paused = self.tray.is_paused();
                lock_state(&self.runtime_state).paused = paused;
                let _ = self.daemon_tx.send(DaemonCommand::SetPaused(paused));
            }
            TrayEvent::OpenSettings => self.open_settings(),
            TrayEvent::OverrideHz(hz) => {
                let _ = self.daemon_tx.send(DaemonCommand::OverrideHz(hz));
            }
            TrayEvent::Quit => {
                self.request_shutdown();
                let _ = slint::quit_event_loop();
            }
            TrayEvent::Unknown => {}
        }
    }

    fn handle_status_snapshot(&self, snapshot: StatusSnapshot) {
        self.tray.set_status(&snapshot.status_line);
        self.settings_ui.update_status(
            &snapshot.status_hz,
            &snapshot.status_power,
            snapshot.status_kind,
        );
    }

    fn refresh_about_logo(&self) {
        let is_dark = effective_is_dark(self.config.theme, self.os_dark);
        match tray::load_about_logo_for_theme(is_dark) {
            Ok(logo) => {
                self.settings_ui.set_about_logo(&logo);
                self.settings_ui.set_about_error("");
            }
            Err(err) => {
                eprintln!("albatross: failed to load about logo: {err}");
                self.settings_ui.set_about_error(&err);
            }
        }
    }

    fn handle_os_theme_change(&mut self, dark: bool) {
        self.os_dark = dark;
        self.tray.set_icon_dark(dark);
        if self.config.theme == ThemePreference::System {
            self.settings_ui.set_theme_dark(dark, "System");
            if self.settings_ui.is_about_open() {
                self.refresh_about_logo();
            }
        }
    }

    fn request_shutdown(&mut self) {
        if !self.shutdown_sent {
            self.shutdown_sent = true;
            let _ = self.daemon_tx.send(DaemonCommand::Shutdown);
        }
    }
}

fn build_settings_callbacks() -> SettingsCallbacks {
    SettingsCallbacks {
        on_display_selected: Box::new(|label| {
            with_controller(|ctrl| {
                if let Some(id) = display_id_for_label(&ctrl.displays, &label) {
                    ctrl.selected_display_id = Some(id.to_string());
                    ctrl.refresh_settings();
                }
            });
        }),
        on_display_enabled_toggled: Box::new(|enabled| {
            with_controller(|ctrl| {
                if let Some(id) = ctrl.selected_display_id.clone() {
                    ctrl.update_rule(&id, |rule| rule.enabled = enabled);
                    ctrl.save_and_notify();
                }
            });
        }),
        on_ac_hz_selected: Box::new(|hz_str| {
            with_controller(|ctrl| {
                let Ok(hz) = hz_str.parse::<u32>() else {
                    return;
                };
                if let Some(id) = ctrl.selected_display_id.clone() {
                    ctrl.update_rule(&id, |rule| rule.ac_target_hz = Some(RefreshRateHz(hz)));
                    ctrl.save_and_notify();
                }
            });
        }),
        on_dc_hz_selected: Box::new(|hz_str| {
            with_controller(|ctrl| {
                let Ok(hz) = hz_str.parse::<u32>() else {
                    return;
                };
                if let Some(id) = ctrl.selected_display_id.clone() {
                    ctrl.update_rule(&id, |rule| rule.dc_target_hz = Some(RefreshRateHz(hz)));
                    ctrl.save_and_notify();
                }
            });
        }),
        on_threshold_toggled: Box::new(|enabled| {
            with_controller(|ctrl| {
                if let Some(id) = ctrl.selected_display_id.clone() {
                    ctrl.update_rule(&id, |rule| {
                        rule.threshold_enabled = enabled;
                        if enabled && rule.threshold_percent == 0 {
                            rule.threshold_percent = DEFAULT_THRESHOLD_PERCENT;
                        }
                    });
                    ctrl.save_and_notify();
                    ctrl.refresh_settings();
                }
            });
        }),
        on_threshold_percent_changed: Box::new(|pct| {
            with_controller(|ctrl| {
                let clamped = pct.clamp(
                    i32::from(MIN_THRESHOLD_PERCENT),
                    i32::from(MAX_THRESHOLD_PERCENT),
                ) as u8;
                if let Some(id) = ctrl.selected_display_id.clone() {
                    ctrl.update_rule(&id, |rule| rule.threshold_percent = clamped);
                    ctrl.save_and_notify();
                }
            });
        }),
        on_auto_launch_toggled: Box::new(|enabled| {
            with_controller(|ctrl| match apply_launch_at_login(enabled) {
                Ok(()) => {
                    ctrl.config.launch_at_login = enabled;
                    ctrl.save_and_notify();
                }
                Err(err) => {
                    let message = format!("Failed to update startup setting: {err}");
                    eprintln!("albatross: {message}");
                    ctrl.last_error = message;
                    ctrl.refresh_settings();
                }
            });
        }),
        on_restore_on_exit_toggled: Box::new(|enabled| {
            with_controller(|ctrl| {
                ctrl.config.restore_on_exit = enabled;
                ctrl.save_and_notify();
            });
        }),
        on_theme_selected: Box::new(|mode| {
            with_controller(|ctrl| {
                let pref = parse_theme_mode(&mode);
                ctrl.config.theme = pref;
                let is_dark = effective_is_dark(pref, ctrl.os_dark);
                ctrl.settings_ui
                    .set_theme_dark(is_dark, theme_mode_label(pref));
                if ctrl.settings_ui.is_about_open() {
                    ctrl.refresh_about_logo();
                }
                ctrl.save_and_notify();
            });
        }),
        on_feedback_submit: Box::new(|kind_label, title, description, include_diagnostics| {
            with_controller(|ctrl| {
                let kind = FeedbackKind::from_label(&kind_label);
                let validated = match feedback::validate_submission(&title, &description) {
                    Ok(v) => v,
                    Err(err) => {
                        ctrl.settings_ui.set_feedback_error(&err);
                        return;
                    }
                };
                let endpoint = match feedback::resolve_endpoint() {
                    Ok(url) => url,
                    Err(err) => {
                        ctrl.settings_ui.set_feedback_error(&err);
                        return;
                    }
                };
                let diagnostics = if include_diagnostics {
                    let status = lock_state(&ctrl.runtime_state).status_line.clone();
                    Some(feedback::format_diagnostics(
                        &ctrl.displays,
                        ctrl.active_display_id.as_deref(),
                        &ctrl.config,
                        &status,
                    ))
                } else {
                    None
                };
                let payload = feedback::build_payload(kind, validated, diagnostics);

                ctrl.feedback_request_id = ctrl.feedback_request_id.wrapping_add(1);
                let request_id = ctrl.feedback_request_id;
                ctrl.settings_ui.set_feedback_error("");
                ctrl.settings_ui.set_feedback_submitting(true);

                std::thread::spawn(move || {
                    let result = feedback::submit_feedback(&endpoint, &payload);
                    let _ = slint::invoke_from_event_loop(move || {
                        with_controller(|ctrl| {
                            if ctrl.feedback_request_id != request_id {
                                return;
                            }
                            match result {
                                Ok(created) => {
                                    ctrl.settings_ui.set_feedback_success(&created.url);
                                }
                                Err(err) => {
                                    ctrl.settings_ui.set_feedback_submitting(false);
                                    ctrl.settings_ui.set_feedback_error(&err);
                                }
                            }
                        });
                    });
                });
            });
        }),
        on_feedback_open_url: Box::new(|url| {
            if let Err(err) = feedback::open_issue_url(&url) {
                with_controller(|ctrl| {
                    ctrl.settings_ui.set_feedback_error(&err);
                });
            }
        }),
        on_feedback_closed: Box::new(|| {
            with_controller(|ctrl| {
                ctrl.feedback_request_id = ctrl.feedback_request_id.wrapping_add(1);
                ctrl.settings_ui.set_feedback_submitting(false);
            });
        }),
        on_about_opened: Box::new(|| {
            with_controller(|ctrl| {
                ctrl.refresh_about_logo();
            });
        }),
        on_about_open_link: Box::new(|target| {
            let Some(url) = resolve_about_url(&target) else {
                with_controller(|ctrl| {
                    ctrl.settings_ui
                        .set_about_error("Refusing to open unexpected URL.");
                });
                return;
            };
            if let Err(err) = webbrowser::open(url) {
                with_controller(|ctrl| {
                    ctrl.settings_ui
                        .set_about_error(&format!("Could not open browser: {err}"));
                });
            }
        }),
        on_close: Box::new(|| {
            // Defer dropping the SettingsWindow until control returns
            // to the event loop so its HWND is destroyed cleanly.
            let _ = slint::invoke_from_event_loop(|| {
                with_controller(|ctrl| {
                    ctrl.feedback_request_id = ctrl.feedback_request_id.wrapping_add(1);
                    ctrl.settings_ui.close();
                });
            });
        }),
    }
}

/// Start the daemon, tray icon, and main Slint event loop.
///
/// When `show_settings_on_start` is `true` (default manual launch),
/// the settings window opens immediately; when launched with
/// `--hidden` (e.g. OS login auto-launch), only the tray icon is shown.
pub fn start(show_settings_on_start: bool) -> Result<(), String> {
    if !albatross_platform::single_instance::try_acquire()
        .map_err(|err| format!("single-instance lock: {err}"))?
    {
        eprintln!("albatross is already running");
        return Ok(());
    }

    let config_path = config::default_config_path()
        .map_err(|err| format!("failed to determine config path: {err}"))?;
    let loaded_config = config::load_or_default(&config_path)
        .map_err(|err| format!("failed to load config: {err}"))?;

    // Ensure an enabled auto-launch entry stays registered with `--hidden`.
    if loaded_config.launch_at_login {
        if let Err(err) = apply_launch_at_login(true) {
            eprintln!("albatross: failed to refresh auto-launch entry: {err}");
        }
    }

    let (power_monitor, display_backend) =
        create_backends().map_err(|err| format!("failed to create backends: {err}"))?;
    let displays = display_backend
        .list_displays()
        .map_err(|err| format!("failed to list displays: {err}"))?;
    let active_display = select_active_display(&displays);
    let active_display_id = active_display.map(|d| d.id.clone());

    let initial_hz = active_display.map(|d| d.current_mode.refresh_rate);
    let initial_status = format_status_line(None, initial_hz);
    let (initial_status_hz, initial_status_power) = format_status_parts(None, initial_hz);
    let runtime_state = Arc::new(Mutex::new(RuntimeState {
        paused: false,
        status_line: initial_status.clone(),
        status_hz: initial_status_hz,
        status_power: initial_status_power,
        status_kind: 0,
        applied_hz: initial_hz,
    }));

    // Initialize Slint's backend & event-loop proxy before spawning
    // background threads so `invoke_from_event_loop` works even when
    // started with `--hidden`.
    let _ = slint::spawn_local(async {});

    // Create the tray icon on the main thread so the Slint/winit loop
    // pumps Win32 messages for its hidden HWND.
    let os_dark = tray::os_theme_is_dark();
    let tray_model = TrayMenuModel::from_status(initial_status, false, active_display);
    let tray = TrayHandle::new(&tray_model, os_dark)?;

    let (daemon_tx, daemon_rx) = mpsc::channel::<DaemonCommand>();
    let daemon = Daemon::new(
        loaded_config.clone(),
        power_monitor,
        display_backend,
        displays.clone(),
        runtime_state.clone(),
    );

    let controller = AppController {
        config_path,
        config: loaded_config,
        displays,
        active_display_id: active_display_id.clone(),
        selected_display_id: active_display_id,
        runtime_state,
        daemon_tx,
        tray,
        settings_ui: SettingsWindowHandle::new(),
        os_dark,
        last_error: String::new(),
        feedback_request_id: 0,
        shutdown_sent: false,
    };

    CONTROLLER.with(|cell| {
        *cell.borrow_mut() = Some(controller);
    });

    tray::install_menu_event_handler(|event| {
        let _ = slint::invoke_from_event_loop(move || {
            with_controller(|ctrl| ctrl.handle_tray_event(event));
        });
    });

    tray::spawn_theme_watcher(|dark| {
        let _ = slint::invoke_from_event_loop(move || {
            with_controller(|ctrl| ctrl.handle_os_theme_change(dark));
        });
    });

    let daemon_thread = std::thread::spawn(move || {
        daemon.run(daemon_rx, |snapshot| {
            let _ = slint::invoke_from_event_loop(move || {
                with_controller(|ctrl| ctrl.handle_status_snapshot(snapshot));
            });
        });
    });

    if show_settings_on_start {
        with_controller(|ctrl| ctrl.open_settings());
    }

    let loop_result = slint::run_event_loop_until_quit();

    tray::clear_menu_event_handler();
    with_controller(|ctrl| ctrl.request_shutdown());
    CONTROLLER.with(|cell| {
        cell.borrow_mut().take();
    });

    let _ = daemon_thread.join();
    loop_result.map_err(|err| format!("event loop error: {err}"))
}

/// Apply or remove the auto-launch registration.
///
/// Uses `WindowsEnableMode::CurrentUser` so no admin/UAC rights are
/// needed, and passes `--hidden` so login startup stays in the tray.
fn apply_launch_at_login(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("failed to determine executable path: {err}"))?;
    let exe_str = exe.to_string_lossy().into_owned();
    let mut builder = auto_launch::AutoLaunchBuilder::new();
    builder.set_app_name("Albatross");
    builder.set_app_path(&exe_str);
    builder.set_args(&["--hidden"]);
    builder.set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser);
    let auto = builder
        .build()
        .map_err(|err| format!("failed to build auto-launch: {err}"))?;
    if enabled {
        auto.enable()
            .map_err(|err| format!("failed to enable auto-launch: {err}"))?;
    } else {
        auto.disable()
            .map_err(|err| format!("failed to disable auto-launch: {err}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use albatross_core::state::{DisplayInfo, DisplayMode, RefreshRateHz};

    fn power(ac_connected: bool, battery_percent: Option<u8>) -> PowerState {
        PowerState {
            ac_connected,
            battery_percent,
            lid_open: false,
            display_on: true,
        }
    }

    fn mode(hz: u32) -> DisplayMode {
        DisplayMode {
            width: 1920,
            height: 1080,
            refresh_rate: RefreshRateHz(hz),
        }
    }

    fn display(id: &str, internal: bool) -> DisplayInfo {
        DisplayInfo {
            id: id.to_string(),
            name: id.to_string(),
            is_internal: internal,
            current_mode: mode(60),
            supported_modes: vec![mode(60), mode(144)],
        }
    }

    fn display_with_modes(id: &str, internal: bool, rates: &[u32]) -> DisplayInfo {
        DisplayInfo {
            id: id.to_string(),
            name: id.to_string(),
            is_internal: internal,
            current_mode: mode(60),
            supported_modes: rates.iter().map(|&h| mode(h)).collect(),
        }
    }

    #[test]
    fn transition_pipeline_settles_after_window() {
        let mut pipeline = TransitionPipeline::new(Duration::from_millis(400));
        let t0 = Instant::now();
        assert!(pipeline.remaining_until_settled(t0).is_none());
        pipeline.record(power(true, None), t0);
        assert_eq!(
            pipeline.remaining_until_settled(t0 + Duration::from_millis(150)),
            Some(Duration::from_millis(250))
        );
        assert!(pipeline
            .take_settled(t0 + Duration::from_millis(399))
            .is_none());
        assert!(pipeline
            .take_settled(t0 + Duration::from_millis(400))
            .is_some());
        assert!(pipeline.remaining_until_settled(t0).is_none());
    }

    #[test]
    fn format_status_line_reports_ac_and_battery() {
        let ac = power(true, None);
        assert_eq!(
            format_status_line(Some(&ac), Some(RefreshRateHz(165))),
            "165 Hz · AC"
        );
        let dc = power(false, Some(64));
        assert_eq!(
            format_status_line(Some(&dc), Some(RefreshRateHz(60))),
            "60 Hz · Battery 64%"
        );
        assert_eq!(format_status_line(None, None), "unknown");
    }

    #[test]
    fn format_status_parts_splits_hz_and_power_state() {
        let ac = power(true, None);
        assert_eq!(
            format_status_parts(Some(&ac), Some(RefreshRateHz(165))),
            ("165 Hz".to_string(), "Plugged in (AC)".to_string())
        );
        let dc = power(false, Some(64));
        assert_eq!(
            format_status_parts(Some(&dc), Some(RefreshRateHz(60))),
            ("60 Hz".to_string(), "On battery · 64%".to_string())
        );
        let dc_no_pct = power(false, None);
        assert_eq!(
            format_status_parts(Some(&dc_no_pct), Some(RefreshRateHz(60))),
            ("60 Hz".to_string(), "On battery".to_string())
        );
        assert_eq!(
            format_status_parts(None, Some(RefreshRateHz(120))),
            ("120 Hz".to_string(), "Detecting power state".to_string())
        );
        assert_eq!(
            format_status_parts(None, None),
            ("Unknown".to_string(), "Detecting power state".to_string())
        );
    }

    #[test]
    fn resolve_about_url_allowlists_repo_and_org() {
        assert_eq!(resolve_about_url("repo"), Some(REPO_URL));
        assert_eq!(resolve_about_url("org"), Some(ORG_URL));
        assert_eq!(resolve_about_url("https://evil.example.com"), None);
        assert_eq!(resolve_about_url(""), None);
    }

    #[test]
    fn compute_status_kind_matches_power_and_threshold_state() {
        let rule_no_thresh = default_rule_for_display(true);
        assert_eq!(
            compute_status_kind(
                Some(&power(true, None)),
                &rule_no_thresh,
                Some(TargetTier::High)
            ),
            0
        );
        assert_eq!(
            compute_status_kind(
                Some(&power(false, Some(50))),
                &rule_no_thresh,
                Some(TargetTier::Low)
            ),
            1
        );

        let rule_thresh = DisplayRule {
            enabled: true,
            ac_target_hz: Some(RefreshRateHz(144)),
            dc_target_hz: Some(RefreshRateHz(60)),
            threshold_enabled: true,
            threshold_percent: 80,
        };
        assert_eq!(
            compute_status_kind(
                Some(&power(false, Some(85))),
                &rule_thresh,
                Some(TargetTier::High)
            ),
            2
        );
        assert_eq!(
            compute_status_kind(
                Some(&power(false, Some(70))),
                &rule_thresh,
                Some(TargetTier::Low)
            ),
            1
        );
    }

    #[test]
    fn select_active_display_prefers_internal_display() {
        let displays = vec![display("ext", false), display("lap", true)];
        let active = select_active_display(&displays).expect("active display");
        assert_eq!(active.id, "lap");
    }

    #[test]
    fn unplug_while_asleep_reconciles_to_battery_target() {
        let rule = DisplayRule {
            enabled: true,
            ac_target_hz: Some(RefreshRateHz(144)),
            dc_target_hz: Some(RefreshRateHz(60)),
            threshold_enabled: false,
            threshold_percent: 0,
        };
        let battery_power = power(false, Some(95));
        match rules::evaluate_transition(Some(TargetTier::High), &battery_power, &rule, false) {
            rules::Decision::SwitchTo { tier, .. } => assert_eq!(tier, TargetTier::Low),
            rules::Decision::NoChange => panic!("expected switch to Low on battery"),
        }
        let display = display("lap", true);
        let rates = supported_hz(&display);
        let target = rules::resolve_target_hz(&rule, &rates, TargetTier::Low);
        assert_eq!(target, RefreshRateHz(60));
    }

    #[test]
    fn external_display_modes_do_not_leak_into_active_target_resolution() {
        let displays = vec![
            display_with_modes("ext", false, &[60, 75]),
            display_with_modes("lap", true, &[60, 144]),
        ];
        let active = select_active_display(&displays).expect("active display");
        assert_eq!(active.id, "lap");
        let rates = supported_hz(active);
        assert!(rates.iter().any(|r| r.0 == 144));
        assert!(!rates.iter().any(|r| r.0 == 75));
        let rule = DisplayRule {
            enabled: true,
            ac_target_hz: None,
            dc_target_hz: None,
            threshold_enabled: false,
            threshold_percent: 0,
        };
        let high_target = rules::resolve_target_hz(&rule, &rates, TargetTier::High);
        assert_eq!(high_target, RefreshRateHz(144));
    }

    #[test]
    fn sleep_unplug_wake_pipeline_returns_battery_state() {
        let mut pipeline = TransitionPipeline::new(Duration::from_millis(400));
        let t0 = Instant::now();
        pipeline.record(power(true, None), t0);
        let asleep = PowerState {
            ac_connected: false,
            battery_percent: Some(95),
            lid_open: true,
            display_on: false,
        };
        pipeline.record(asleep, t0 + Duration::from_millis(5));
        let wake = power(false, Some(95));
        pipeline.record(wake.clone(), t0 + Duration::from_millis(10));
        let settled = pipeline
            .take_settled(t0 + Duration::from_millis(500))
            .expect("settled state");
        assert_eq!(settled, wake);
    }

    #[test]
    fn theme_mode_helpers_round_trip_and_respect_os_theme() {
        assert_eq!(parse_theme_mode("Dark"), ThemePreference::Dark);
        assert_eq!(parse_theme_mode("Light"), ThemePreference::Light);
        assert_eq!(parse_theme_mode("System"), ThemePreference::System);
        assert!(effective_is_dark(ThemePreference::Dark, false));
        assert!(!effective_is_dark(ThemePreference::Light, true));
        assert!(effective_is_dark(ThemePreference::System, true));
        assert!(!effective_is_dark(ThemePreference::System, false));
    }

    #[test]
    fn format_display_labels_uses_friendly_names_and_disambiguates_duplicates() {
        let displays = vec![
            DisplayInfo {
                id: r"\\.\DISPLAY1".to_string(),
                name: "G27Q".to_string(),
                is_internal: false,
                current_mode: mode(144),
                supported_modes: vec![mode(60), mode(144)],
            },
            DisplayInfo {
                id: r"\\.\DISPLAY2".to_string(),
                name: "G27Q".to_string(),
                is_internal: false,
                current_mode: mode(144),
                supported_modes: vec![mode(60), mode(144)],
            },
            DisplayInfo {
                id: r"\\.\DISPLAY3".to_string(),
                name: "Built-in Display".to_string(),
                is_internal: true,
                current_mode: mode(165),
                supported_modes: vec![mode(60), mode(165)],
            },
            DisplayInfo {
                id: r"\\.\DISPLAY4".to_string(),
                name: "   ".to_string(),
                is_internal: false,
                current_mode: mode(60),
                supported_modes: vec![mode(60)],
            },
        ];

        let labels = format_display_labels(&displays);
        assert_eq!(
            labels,
            vec!["G27Q (1)", "G27Q (2)", "Built-in Display", r"\\.\DISPLAY4",]
        );
        assert_eq!(
            display_id_for_label(&displays, "G27Q (2)"),
            Some(r"\\.\DISPLAY2")
        );
        assert_eq!(
            display_id_for_label(&displays, "Built-in Display"),
            Some(r"\\.\DISPLAY3")
        );
        assert_eq!(
            display_id_for_label(&displays, r"\\.\DISPLAY4"),
            Some(r"\\.\DISPLAY4")
        );
        assert_eq!(display_id_for_label(&displays, "Missing"), None);
    }
}
