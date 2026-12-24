//! Domain types shared across the Albatross refresh-control system.

use serde::{Deserialize, Serialize};

/// A refresh rate in hertz.
///
/// Newtype over `u32`. The ordering derives from the inner hertz value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RefreshRateHz(pub u32);

/// A display mode at a specific resolution (and refresh rate).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub refresh_rate: RefreshRateHz,
}

/// Information about a physical display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub is_internal: bool,
    pub current_mode: DisplayMode,
    pub supported_modes: Vec<DisplayMode>,
}

/// Power/thermal state of the machine as reported by the power backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerState {
    pub ac_connected: bool,
    pub battery_percent: Option<u8>,
    pub lid_open: bool,
    pub display_on: bool,
}

/// Target tier for the refresh decision engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TargetTier {
    High,
    Low,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_rate_hz_orders_by_hz_value() {
        assert!(RefreshRateHz(60) < RefreshRateHz(90));
        assert!(RefreshRateHz(90) > RefreshRateHz(60));
        assert_eq!(RefreshRateHz(60), RefreshRateHz(60));
    }

    #[test]
    fn refresh_rate_hz_is_copy() {
        let a = RefreshRateHz(120);
        let b = a;
        assert_eq!(a, b);
    }

    #[test]
    fn display_mode_round_trips_through_serde() {
        let mode = DisplayMode {
            width: 1920,
            height: 1080,
            refresh_rate: RefreshRateHz(60),
        };
        let json = serde_json::to_string(&mode).expect("serialize mode");
        let parsed: DisplayMode = serde_json::from_str(&json).expect("deserialize mode");
        assert_eq!(parsed, mode);
    }

    #[test]
    fn target_tier_serializes() {
        let json = serde_json::to_string(&TargetTier::Low).expect("serialize tier");
        assert!(json.contains("Low"));
    }

    #[test]
    fn power_state_round_trips_through_serde() {
        let power = PowerState {
            ac_connected: false,
            battery_percent: Some(55),
            lid_open: false,
            display_on: true,
        };
        let json = serde_json::to_string(&power).expect("serialize power state");
        let parsed: PowerState = serde_json::from_str(&json).expect("deserialize power state");
        assert_eq!(parsed, power);
    }
}
