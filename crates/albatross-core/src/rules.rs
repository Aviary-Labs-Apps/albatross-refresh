//! Refresh-rate decision engine and hysteresis logic.

use crate::state::{PowerState, RefreshRateHz, TargetTier};
use serde::{Deserialize, Serialize};

/// Fallback target (Hz) used when no explicit target and no available
/// rates are available.
pub const DEFAULT_TARGET_HZ: u32 = 60;

/// A refresh rule for a display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayRule {
    pub enabled: bool,
    pub ac_target_hz: Option<RefreshRateHz>,
    pub dc_target_hz: Option<RefreshRateHz>,
    pub threshold_enabled: bool,
    pub threshold_percent: u8,
}

/// The outcome of a transition evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// No change is warranted.
    NoChange,
    /// A switch to `tier` is warranted; `reason` explains why.
    SwitchTo { tier: TargetTier, reason: String },
}

/// Resolve the target refresh rate (Hz) for a tier.
///
/// * `High`: prefers `rule.ac_target_hz`, falling back to the maximum
///   available rate.
/// * `Low`: prefers `rule.dc_target_hz`, falling back to the available
///   rate closest to 60 (the lowest rate that is >= 60 if any such
///   exists, otherwise the maximum available rate).
///
/// If nothing is configured and no rates are available, falls back to
/// [`DEFAULT_TARGET_HZ`].
pub fn resolve_target_hz(
    rule: &DisplayRule,
    available_rates: &[RefreshRateHz],
    tier: TargetTier,
) -> RefreshRateHz {
    match tier {
        TargetTier::High => rule
            .ac_target_hz
            .or_else(|| max_available(available_rates))
            .unwrap_or(RefreshRateHz(DEFAULT_TARGET_HZ)),
        TargetTier::Low => rule
            .dc_target_hz
            .or_else(|| low_fallback(available_rates))
            .unwrap_or(RefreshRateHz(DEFAULT_TARGET_HZ)),
    }
}

/// The decision engine.
///
/// Evaluation order:
/// 1. `paused`, `rule.enabled == false`, or `display_on == false`
///    always yields [`Decision::NoChange`].
/// 2. On battery with `threshold_enabled == true`, the 2% hysteresis
///    buffer applies: `High -> Low` when `battery_percent <
///    threshold_percent`, and `Low -> High` when
///    `battery_percent >= threshold_percent + 2`. In all other cases
///    the current tier is held.
/// 3. Otherwise the desired tier follows the power state: `High` when
///    AC is connected, `Low` on battery (DC target governs).
pub fn evaluate_transition(
    current_tier: Option<TargetTier>,
    power: &PowerState,
    rule: &DisplayRule,
    paused: bool,
) -> Decision {
    if paused || !rule.enabled || !power.display_on {
        return Decision::NoChange;
    }

    // Battery hysteresis branch: strictly when on battery with a known
    // percent and thresholds armed.
    if !power.ac_connected {
        if let Some(percent) = power.battery_percent {
            if rule.threshold_enabled {
                return match current_tier {
                    Some(TargetTier::High) if percent < rule.threshold_percent => {
                        Decision::SwitchTo {
                            tier: TargetTier::Low,
                            reason: format!("battery below threshold ({}%)", percent),
                        }
                    }
                    Some(TargetTier::Low)
                        if percent >= rule.threshold_percent.saturating_add(2) =>
                    {
                        Decision::SwitchTo {
                            tier: TargetTier::High,
                            reason: format!("battery above threshold ({}%)", percent),
                        }
                    }
                    _ => Decision::NoChange,
                };
            }
        }
    }

    // Desired tier from the power state.
    let desired_tier = if power.ac_connected {
        TargetTier::High
    } else {
        TargetTier::Low
    };

    match current_tier {
        Some(t) if t == desired_tier => Decision::NoChange,
        Some(_) | None => Decision::SwitchTo {
            tier: desired_tier,
            reason: transition_reason(&desired_tier),
        },
    }
}

fn transition_reason(tier: &TargetTier) -> String {
    if *tier == TargetTier::High {
        "ac connected".to_string()
    } else {
        "battery dc target".to_string()
    }
}

fn max_available(rates: &[RefreshRateHz]) -> Option<RefreshRateHz> {
    rates.iter().copied().max()
}

fn low_fallback(rates: &[RefreshRateHz]) -> Option<RefreshRateHz> {
    // Prefer the lowest rate that is >= 60; otherwise the max available.
    let at_least_60 = rates.iter().filter(|r| r.0 >= 60).min();
    match at_least_60 {
        Some(rate) => Some(*rate),
        None => max_available(rates),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PowerState;

    fn power(ac_connected: bool, battery_percent: Option<u8>, display_on: bool) -> PowerState {
        PowerState {
            ac_connected,
            battery_percent,
            lid_open: false,
            display_on,
        }
    }

    fn rule(
        enabled: bool,
        ac_target_hz: Option<RefreshRateHz>,
        dc_target_hz: Option<RefreshRateHz>,
        threshold_enabled: bool,
        threshold_percent: u8,
    ) -> DisplayRule {
        DisplayRule {
            enabled,
            ac_target_hz,
            dc_target_hz,
            threshold_enabled,
            threshold_percent,
        }
    }

    fn enabled_rule() -> DisplayRule {
        rule(true, None, None, false, 0)
    }

    #[test]
    fn resolve_target_hz_prefers_explicit_ac_target_for_high() {
        let r = rule(true, Some(RefreshRateHz(120)), None, false, 0);
        let rates = [RefreshRateHz(60), RefreshRateHz(90), RefreshRateHz(144)];
        assert_eq!(
            resolve_target_hz(&r, &rates, TargetTier::High),
            RefreshRateHz(120)
        );
    }

    #[test]
    fn resolve_target_hz_high_falls_back_to_max_available() {
        let r = rule(true, None, None, false, 0);
        let rates = [RefreshRateHz(60), RefreshRateHz(90), RefreshRateHz(144)];
        assert_eq!(
            resolve_target_hz(&r, &rates, TargetTier::High),
            RefreshRateHz(144)
        );
    }

    #[test]
    fn resolve_target_hz_low_prefers_explicit_dc_target() {
        let r = rule(true, None, Some(RefreshRateHz(50)), false, 0);
        let rates = [RefreshRateHz(60), RefreshRateHz(90)];
        assert_eq!(
            resolve_target_hz(&r, &rates, TargetTier::Low),
            RefreshRateHz(50)
        );
    }

    #[test]
    fn resolve_target_hz_low_picks_lowest_rate_at_or_above_60() {
        let r = rule(true, None, None, false, 0);
        let rates = [RefreshRateHz(30), RefreshRateHz(60), RefreshRateHz(90)];
        assert_eq!(
            resolve_target_hz(&r, &rates, TargetTier::Low),
            RefreshRateHz(60)
        );
    }

    #[test]
    fn resolve_target_hz_low_falls_back_to_max_available_when_none_at_least_60() {
        let r = rule(true, None, None, false, 0);
        let rates = [RefreshRateHz(30), RefreshRateHz(50)];
        assert_eq!(
            resolve_target_hz(&r, &rates, TargetTier::Low),
            RefreshRateHz(50)
        );
    }

    #[test]
    fn resolve_target_hz_defaults_when_nothing_available() {
        let r = rule(true, None, None, false, 0);
        assert_eq!(
            resolve_target_hz(&r, &[], TargetTier::High),
            RefreshRateHz(DEFAULT_TARGET_HZ)
        );
        assert_eq!(
            resolve_target_hz(&r, &[], TargetTier::Low),
            RefreshRateHz(DEFAULT_TARGET_HZ)
        );
    }

    // --- evaluate_transition: power-state driven ---

    #[test]
    fn ac_plugged_switches_to_high_when_current_is_low_or_none() {
        let r = enabled_rule();
        let p = power(true, None, true);
        match evaluate_transition(Some(TargetTier::Low), &p, &r, false) {
            Decision::SwitchTo { tier, .. } => assert_eq!(tier, TargetTier::High),
            Decision::NoChange => panic!("expected switch to High"),
        }
        match evaluate_transition(None, &p, &r, false) {
            Decision::SwitchTo { tier, .. } => assert_eq!(tier, TargetTier::High),
            Decision::NoChange => panic!("expected switch to High"),
        }
    }

    #[test]
    fn ac_plugged_holds_when_already_high() {
        let r = enabled_rule();
        let p = power(true, None, true);
        assert!(matches!(
            evaluate_transition(Some(TargetTier::High), &p, &r, false),
            Decision::NoChange
        ));
    }

    #[test]
    fn ac_unplugged_with_battery_and_no_threshold_switches_to_low() {
        let r = rule(true, None, None, false, 0);
        let p = power(false, Some(50), true);
        match evaluate_transition(Some(TargetTier::High), &p, &r, false) {
            Decision::SwitchTo { tier, .. } => assert_eq!(tier, TargetTier::Low),
            Decision::NoChange => panic!("expected switch to Low"),
        }
    }

    #[test]
    fn disabled_rule_yields_no_change() {
        let r = rule(false, Some(RefreshRateHz(120)), None, false, 0);
        let p = power(true, None, true);
        assert!(matches!(
            evaluate_transition(None, &p, &r, false),
            Decision::NoChange
        ));
    }

    #[test]
    fn paused_yields_no_change() {
        let r = enabled_rule();
        let p = power(true, None, true);
        assert!(matches!(
            evaluate_transition(None, &p, &r, true),
            Decision::NoChange
        ));
    }

    #[test]
    fn display_off_yields_no_change() {
        let r = enabled_rule();
        let p = power(true, None, false);
        assert!(matches!(
            evaluate_transition(None, &p, &r, false),
            Decision::NoChange
        ));
    }

    // --- hysteresis boundary tests ---

    fn threshold_rule() -> DisplayRule {
        rule(
            true,
            Some(RefreshRateHz(120)),
            Some(RefreshRateHz(60)),
            true,
            80,
        )
    }

    fn battery_power(percent: u8) -> PowerState {
        power(false, Some(percent), true)
    }

    #[test]
    fn battery_79_percent_switches_high_to_low() {
        let r = threshold_rule();
        match evaluate_transition(Some(TargetTier::High), &battery_power(79), &r, false) {
            Decision::SwitchTo { tier, .. } => assert_eq!(tier, TargetTier::Low),
            Decision::NoChange => panic!("expected switch to Low at 79%"),
        }
    }

    #[test]
    fn battery_80_percent_holds_high() {
        let r = threshold_rule();
        assert!(matches!(
            evaluate_transition(Some(TargetTier::High), &battery_power(80), &r, false),
            Decision::NoChange
        ));
    }

    #[test]
    fn battery_81_percent_holds_low() {
        let r = threshold_rule();
        assert!(matches!(
            evaluate_transition(Some(TargetTier::Low), &battery_power(81), &r, false),
            Decision::NoChange
        ));
    }

    #[test]
    fn battery_82_percent_switches_low_to_high() {
        let r = threshold_rule();
        match evaluate_transition(Some(TargetTier::Low), &battery_power(82), &r, false) {
            Decision::SwitchTo { tier, .. } => assert_eq!(tier, TargetTier::High),
            Decision::NoChange => panic!("expected switch to High at 82%"),
        }
    }

    #[test]
    fn battery_below_threshold_holds_low() {
        let r = threshold_rule();
        assert!(matches!(
            evaluate_transition(Some(TargetTier::Low), &battery_power(79), &r, false),
            Decision::NoChange
        ));
    }

    #[test]
    fn battery_above_threshold_minus_2_holds_high() {
        let r = threshold_rule();
        assert!(matches!(
            evaluate_transition(Some(TargetTier::High), &battery_power(100), &r, false),
            Decision::NoChange
        ));
    }

    #[test]
    fn threshold_disabled_uses_dc_target_regardless_of_percent() {
        // With thresholds disabled, the DC target governs: a battery
        // percent of 79% still resolves to the Low tier.
        let r = rule(
            true,
            Some(RefreshRateHz(120)),
            Some(RefreshRateHz(60)),
            false,
            80,
        );
        match evaluate_transition(Some(TargetTier::High), &battery_power(79), &r, false) {
            Decision::SwitchTo { tier, .. } => assert_eq!(tier, TargetTier::Low),
            Decision::NoChange => panic!("expected switch to Low when threshold disabled"),
        }
    }
}
