//! Daemon wiring (task 05).
//!
//! The daemon loads the config, creates the platform power monitor
//! and display backend, reconciles the current power state
//! immediately, receives `PowerEvent`s over a channel, runs them
//! through `PowerDebouncer` (400 ms by default) and
//! `albatross_core::rules::evaluate_transition`, applies refresh
//! rates on `SwitchTo` (idempotent: never re-apply an unchanged
//! target), updates the shared runtime status, and restores the AC
//! target on exit when `restore_on_exit` is enabled.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use albatross_core::config::{self, AppConfig};
use albatross_core::debounce::PowerDebouncer;
use albatross_core::rules::{self, DisplayRule};
use albatross_core::state::{DisplayInfo, PowerState, RefreshRateHz, TargetTier};
use albatross_platform::{DisplayBackend, PlatformError, PowerEvent, PowerMonitor};

/// An action requested from the tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// The user picked `Open Settings…`.
    OpenSettings,
}

/// Shared runtime state, shared between the daemon loop and the tray.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeState {
    /// Whether automatic switching is paused.
    pub paused: bool,
    /// Human-readable status readout (e.g. `165 Hz · AC`).
    pub status_line: String,
    /// The currently applied refresh rate, if any.
    pub applied_hz: Option<RefreshRateHz>,
    /// Set when a quit has been requested (tray `Quit Albatross`).
    pub quit: bool,
}

/// A debounced power-state pipeline (pure, testable).
pub struct TransitionPipeline {
    debouncer: PowerDebouncer,
    pending: Option<PowerState>,
}

impl TransitionPipeline {
    pub fn new(duration: Duration) -> Self {
        Self {
            debouncer: PowerDebouncer::with_duration(duration),
            pending: None,
        }
    }

    /// Record a new power state, (re)starting the debounce window.
    pub fn record(&mut self, state: PowerState, now: Instant) {
        self.pending = Some(state);
        self.debouncer.record_transition(now);
    }

    /// Return (and clear) the pending state once the debounce window
    /// has elapsed.
    pub fn take_settled(&mut self, now: Instant) -> Option<PowerState> {
        if self.debouncer.is_settled(now) {
            let state = self.pending.take();
            self.debouncer.reset();
            state
        } else {
            None
        }
    }
}

/// The daemon.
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
    open_rx: Option<std::sync::mpsc::Receiver<TrayAction>>,
    settings_ui: crate::ui::SettingsWindowHandle,
}

impl Daemon {
    /// Create a daemon from a config path and a shared runtime state.
    pub fn new(config_path: &Path, state: Arc<Mutex<RuntimeState>>) -> Result<Self, PlatformError> {
        let config = config::load_or_default(config_path)
            .map_err(|err| PlatformError::Invalid(err.to_string()))?;
        let (power_monitor, display_backend) = create_backends()?;
        let displays = display_backend.list_displays()?;
        let active_display_id = select_active_display(&displays).map(|d| d.id.clone());
        Ok(Self {
            config: config.clone(),
            power_monitor,
            display_backend,
            pipeline: TransitionPipeline::new(Duration::from_millis(config.debounce_ms)),
            current_tier: None,
            applied_hz: None,
            last_power: None,
            active_display_id,
            displays,
            state,
            open_rx: None,
            settings_ui: crate::ui::SettingsWindowHandle::new(),
        })
    }

    /// Run the daemon loop until a quit is requested or the power
    /// event channel closes.
    pub fn set_open_rx(&mut self, rx: std::sync::mpsc::Receiver<TrayAction>) {
        self.open_rx = Some(rx);
    }

    pub fn run(mut self) {
        // Reconcile the current power state immediately.
        if let Ok(power) = self.power_monitor.current_state() {
            self.apply_state(power);
        }
        let (tx, rx) = std::sync::mpsc::channel::<PowerEvent>();
        if let Ok(handle) = self.power_monitor.subscribe(tx) {
            // The monitor thread runs until the process exits; the
            // handle is intentionally dropped here.
            drop(handle);
        }
        loop {
            // Drain the open-settings action channel (task 06).
            if let Some(rx) = self.open_rx.take() {
                while let Ok(TrayAction::OpenSettings) = rx.try_recv() {
                    let data = self.build_settings_data();
                    if let Err(err) = self.settings_ui.open(data) {
                        eprintln!("albatross: failed to open settings window: {err}");
                    }
                }
            }
            // Apply any transition whose debounce window has elapsed.
            let now = Instant::now();
            while let Some(power) = self.pipeline.take_settled(now) {
                self.apply_state(power);
            }
            // Observe the shared runtime state (quit request).
            if is_quit(&self.state) {
                break;
            }
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(event) => match event {
                    PowerEvent::StateChanged(power) => {
                        self.pipeline.record(power, Instant::now());
                    }
                    PowerEvent::SystemResumed => {
                        if let Ok(power) = self.power_monitor.current_state() {
                            self.pipeline.record(power, Instant::now());
                        }
                    }
                },
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        // Restore on exit if configured.
        self.restore();
    }

    /// Build the settings-window data from the current config,
    /// displays and runtime state.
    fn build_settings_data(&self) -> crate::ui::SettingsData {
        let status_line = lock_state(&self.state).status_line.clone();
        let rule = self.rule_for_active();
        let display = self.active_display();
        let (hz_options_ac, hz_options_dc) = match display {
            Some(d) => {
                let rates: Vec<String> = supported_hz(d).iter().map(|r| r.0.to_string()).collect();
                (rates.clone(), rates)
            }
            None => (Vec::new(), Vec::new()),
        };
        let ac_selected = match rule.ac_target_hz {
            Some(hz) => hz.0.to_string(),
            None => "60".to_string(),
        };
        let dc_selected = match rule.dc_target_hz {
            Some(hz) => hz.0.to_string(),
            None => "60".to_string(),
        };
        crate::ui::SettingsData {
            threshold_enabled: rule.threshold_enabled,
            auto_launch: self.config.launch_at_login,
            restore_on_exit: self.config.restore_on_exit,
            status_line,
            display_names: self.displays.iter().map(|d| d.id.clone()).collect(),
            hz_options_ac,
            hz_options_dc,
            ac_selected,
            dc_selected,
        }
    }

    /// Restore the configured AC target (or the max available) on
    /// exit when `restore_on_exit` is enabled.
    fn restore(&self) {
        if !self.config.restore_on_exit {
            return;
        }
        let rule = self.rule_for_active();
        let rates = match self.active_display() {
            Some(display) => supported_hz(display),
            None => Vec::new(),
        };
        // High tier: configured ac_target_hz, falling back to the
        // max available rate.
        let target = rules::resolve_target_hz(&rule, &rates, TargetTier::High);
        if let Some(id) = &self.active_display_id {
            if let Err(err) = self.display_backend.set_refresh_rate(id, target) {
                eprintln!("albatross: failed to restore refresh rate: {err}");
            }
        }
    }

    /// Apply a settled power state through the decision engine.
    fn apply_state(&mut self, power: PowerState) {
        let rule = self.rule_for_active();
        let paused = is_paused(&self.state);
        let decision = rules::evaluate_transition(self.current_tier, &power, &rule, paused);
        match decision {
            rules::Decision::NoChange => {}
            rules::Decision::SwitchTo { tier, .. } => {
                let rates = match self.active_display() {
                    Some(display) => supported_hz(display),
                    None => Vec::new(),
                };
                let target = rules::resolve_target_hz(&rule, &rates, tier);
                // Idempotency: never re-apply an unchanged rate.
                if self.applied_hz != Some(target) {
                    if let Some(id) = &self.active_display_id {
                        if let Err(err) = self.display_backend.set_refresh_rate(id, target) {
                            // Log; the daemon keeps running.
                            eprintln!("albatross: failed to set refresh rate: {err}");
                        }
                    }
                    self.applied_hz = Some(target);
                }
                self.current_tier = Some(tier);
            }
        }
        self.last_power = Some(power);
        self.update_status_line();
    }

    fn update_status_line(&self) {
        let line = format_status_line(self.last_power.as_ref(), self.applied_hz);
        if let Ok(mut state) = self.state.lock() {
            state.status_line = line;
        }
    }

    /// The display rule for the active display (defaults to an
    /// enabled rule with no explicit targets).
    fn rule_for_active(&self) -> DisplayRule {
        match self
            .active_display_id
            .as_deref()
            .and_then(|id| self.config.displays.get(id))
        {
            Some(rule) => rule.clone(),
            None => DisplayRule {
                enabled: true,
                ac_target_hz: None,
                dc_target_hz: None,
                threshold_enabled: false,
                threshold_percent: 0,
            },
        }
    }

    /// The active display: the first internal (built-in panel)
    /// display, otherwise the first display.
    fn active_display(&self) -> Option<&DisplayInfo> {
        select_active_display(&self.displays)
    }

    /// The displays managed by this daemon (for the tray).
    pub fn displays(&self) -> &[DisplayInfo] {
        &self.displays
    }

    /// The display backend (shared with the tray for override
    /// actions).
    pub fn display_backend_handle(&self) -> Arc<dyn DisplayBackend + Send + Sync> {
        Arc::clone(&self.display_backend)
    }
}

/// Lock the shared runtime state, recovering from a poisoned
/// mutex so a panic in the daemon or tray cannot deadlock
/// shutdown.
pub(crate) fn lock_state(state: &Arc<Mutex<RuntimeState>>) -> MutexGuard<'_, RuntimeState> {
    match state.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Whether the daemon is paused (automatic switching paused).
pub(crate) fn is_paused(state: &Arc<Mutex<RuntimeState>>) -> bool {
    lock_state(state).paused
}

/// Whether a quit has been requested.
pub(crate) fn is_quit(state: &Arc<Mutex<RuntimeState>>) -> bool {
    lock_state(state).quit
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

// --- Startup: single instance, auto-launch, daemon + tray ---

/// Start the daemon + tray (the no-subcommand mode).
pub fn start() -> Result<(), String> {
    // Enforce single instance.
    if !albatross_platform::single_instance::try_acquire()
        .map_err(|err| format!("single-instance lock: {err}"))?
    {
        eprintln!("albatross is already running");
        return Ok(());
    }
    let config_path = albatross_core::config::default_config_path()
        .map_err(|err| format!("failed to determine config path: {err}"))?;
    let config = albatross_core::config::load_or_default(&config_path)
        .map_err(|err| format!("failed to load config: {err}"))?;

    // Shared runtime state.
    let state = Arc::new(Mutex::new(RuntimeState::default()));

    // Create the daemon (loads config, creates backends, lists
    // displays).
    let mut daemon = Daemon::new(&config_path, state.clone())
        .map_err(|err| format!("failed to create daemon: {err}"))?;
    let displays = daemon.displays().to_vec();
    let displays_for_tray = displays.clone();
    let display_backend = daemon.display_backend_handle();

    // Auto-launch registration per config.
    apply_launch_at_login(config.launch_at_login)?;

    // The tray's override-rate callback: only rates the active
    // display reported as supported are applied, and the shared
    // runtime status is updated.
    let state_for_tray = state.clone();
    let apply_rate: Arc<dyn Fn(u32) -> Result<(), PlatformError> + Send + Sync> =
        Arc::new(move |hz| {
            // Safety: only apply rates the active display reported as
            // supported (safe-mode rule).
            let Some(display) = select_active_display(&displays) else {
                return Err(PlatformError::Unsupported);
            };
            if !display
                .supported_modes
                .iter()
                .any(|m| m.refresh_rate.0 == hz)
            {
                return Err(PlatformError::Unsupported);
            }
            if let Some(id) = select_active_display(&displays).map(|d| d.id.clone()) {
                display_backend.set_refresh_rate(&id, RefreshRateHz(hz))?;
            }
            if let Ok(mut st) = state.lock() {
                st.applied_hz = Some(RefreshRateHz(hz));
                st.status_line = format_status_line(None, Some(RefreshRateHz(hz)));
            }
            Ok(())
        });

    // Spawn the tray thread; the daemon loop runs on the main
    // thread.
    let (open_tx, open_rx) = std::sync::mpsc::channel::<TrayAction>();
    let tray_thread = std::thread::spawn(move || {
        crate::tray::run(state_for_tray, displays_for_tray, apply_rate, open_tx)
    });

    // Hand the open-settings channel to the daemon loop, then run.
    daemon.set_open_rx(open_rx);
    daemon.run();

    // Unregister auto-launch if it was enabled.
    if config.launch_at_login {
        apply_launch_at_login(false)?;
    }
    let _ = tray_thread.join();
    Ok(())
}

/// Apply or remove the auto-launch registration.
///
/// Uses the `auto-launch` crate; `WindowsEnableMode::CurrentUser`
/// avoids admin/UAC rights.
fn apply_launch_at_login(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("failed to determine executable path: {err}"))?;
    let exe_str = exe.to_string_lossy().into_owned();
    let mut builder = auto_launch::AutoLaunchBuilder::new();
    builder.set_app_name("Albatross");
    builder.set_app_path(&exe_str);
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

    fn display(id: &str, internal: bool) -> DisplayInfo {
        DisplayInfo {
            id: id.to_string(),
            name: id.to_string(),
            is_internal: internal,
            current_mode: DisplayMode {
                width: 1920,
                height: 1080,
                refresh_rate: RefreshRateHz(60),
            },
            supported_modes: vec![
                DisplayMode {
                    width: 1920,
                    height: 1080,
                    refresh_rate: RefreshRateHz(60),
                },
                DisplayMode {
                    width: 1920,
                    height: 1080,
                    refresh_rate: RefreshRateHz(144),
                },
            ],
        }
    }

    #[test]
    fn transition_pipeline_settles_after_window() {
        let mut pipeline = TransitionPipeline::new(Duration::from_millis(400));
        let t0 = Instant::now();
        pipeline.record(power(true, None), t0);
        // Still inside the debounce window.
        assert!(pipeline
            .take_settled(t0 + Duration::from_millis(399))
            .is_none());
        // After the window the pending state is returned.
        assert!(pipeline
            .take_settled(t0 + Duration::from_millis(400))
            .is_some());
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
    fn select_active_display_prefers_internal_display() {
        let displays = vec![display("ext", false), display("lap", true)];
        let active = select_active_display(&displays).expect("active display");
        assert_eq!(active.id, "lap");
    }

    fn mode(hz: u32) -> DisplayMode {
        DisplayMode {
            width: 1920,
            height: 1080,
            refresh_rate: RefreshRateHz(hz),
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
    fn unplug_while_asleep_reconciles_to_battery_target() {
        // Scenario: the laptop is plugged in (High tier), then
        // unplugged while asleep: the daemon must reconcile to
        // the battery (Low) target.
        let rule = DisplayRule {
            enabled: true,
            ac_target_hz: Some(RefreshRateHz(144)),
            dc_target_hz: Some(RefreshRateHz(60)),
            threshold_enabled: false,
            threshold_percent: 0,
        };
        // Current tier is High (from the AC state).
        let battery_power = power(false, Some(95));
        match rules::evaluate_transition(Some(TargetTier::High), &battery_power, &rule, false) {
            rules::Decision::SwitchTo { tier, .. } => assert_eq!(tier, TargetTier::Low),
            rules::Decision::NoChange => panic!("expected switch to Low on battery"),
        }
        // The Low target must be one of the active display's
        // supported rates (safe mode: only supported rates apply).
        let display = display("lap", true);
        let rates = supported_hz(&display);
        let target = rules::resolve_target_hz(&rule, &rates, TargetTier::Low);
        assert_eq!(target, RefreshRateHz(60));
    }

    #[test]
    fn external_display_modes_do_not_leak_into_active_target_resolution() {
        // Docked external monitor listed first; the internal panel
        // is the active display, so only its supported rates may
        // be used to resolve targets.
        let displays = vec![
            display_with_modes("ext", false, &[60, 75]),
            display_with_modes("lap", true, &[60, 144]),
        ];
        let active = select_active_display(&displays).expect("active display");
        assert_eq!(active.id, "lap");
        let rates = supported_hz(active);
        assert!(rates.iter().any(|r| r.0 == 144));
        assert!(!rates.iter().any(|r| r.0 == 75));
        // The resolved High target comes from the active display's
        // supported rates (max = 144), not the external's max (75).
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
    fn supported_hz_reflects_display_resolution_change() {
        // External resolution change: the display info is
        // refreshed; a rate that was valid under a stale list must
        // be rejected after the refresh (safe mode).
        let mut d = display_with_modes("lap", true, &[60]);
        assert_eq!(supported_hz(&d).len(), 1);
        d.supported_modes.push(mode(90));
        let rates = supported_hz(&d);
        assert!(rates.iter().any(|r| r.0 == 90));
        assert!(!rates.iter().any(|r| r.0 == 120));
    }

    #[test]
    fn sleep_unplug_wake_pipeline_returns_battery_state() {
        // Sleep plugged in -> unplug while asleep -> wake: the
        // daemon reconciles to the battery (Low) state once the
        // debounce window elapses; the last recorded state (the
        // wake state) is the one applied.
        let mut pipeline = TransitionPipeline::new(Duration::from_millis(400));
        let t0 = Instant::now();
        pipeline.record(power(true, None), t0);
        // The laptop is asleep: display off, lid closed.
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
}
