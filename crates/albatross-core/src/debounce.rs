//! Clock-injected debounce helper for power transitions.

use std::time::{Duration, Instant};

/// Pure debounce state for power transitions.
///
/// The debouncer records transitions via [`PowerDebouncer::record_transition`]
/// and reports pending/settled state relative to an injected `now: Instant`.
/// This lets tests run instantaneously without `thread::sleep`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerDebouncer {
    duration: Duration,
    last_transition: Option<Instant>,
}

impl Default for PowerDebouncer {
    fn default() -> Self {
        Self::new()
    }
}

impl PowerDebouncer {
    /// Creates a debouncer with the default duration (400 ms).
    pub fn new() -> Self {
        Self::with_duration(Duration::from_millis(400))
    }

    /// Creates a debouncer with a custom debounce duration.
    pub fn with_duration(duration: Duration) -> Self {
        Self {
            duration,
            last_transition: None,
        }
    }

    /// Returns the configured debounce duration.
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// Records a transition at `now`, (re)starting the debounce window.
    /// Recording another transition before the window elapses resets
    /// the timer.
    pub fn record_transition(&mut self, now: Instant) {
        self.last_transition = Some(now);
    }

    /// Returns `true` while a transition is still inside its debounce
    /// window (i.e., the transition has not settled yet).
    pub fn is_pending(&self, now: Instant) -> bool {
        match self.last_transition {
            Some(t) => now < t + self.duration,
            None => false,
        }
    }

    /// Returns `true` once the debounce window has elapsed since the
    /// last recorded transition (or immediately when no transition has
    /// ever been recorded).
    pub fn is_settled(&self, now: Instant) -> bool {
        match self.last_transition {
            Some(t) => now >= t + self.duration,
            None => true,
        }
    }

    /// Clears the recorded transition (no debounce in progress).
    pub fn reset(&mut self) {
        self.last_transition = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn base() -> Instant {
        Instant::now()
    }

    #[test]
    fn default_duration_is_400ms() {
        let d = PowerDebouncer::new();
        assert_eq!(d.duration(), Duration::from_millis(400));
    }

    #[test]
    fn default_debouncer_records_transition_and_settles_after_duration() {
        let mut d = PowerDebouncer::new();
        let t0 = base();
        d.record_transition(t0);
        // 399ms later the transition is still pending.
        assert!(d.is_pending(t0 + Duration::from_millis(399)));
        assert!(!d.is_settled(t0 + Duration::from_millis(399)));
        // 400ms later the window has elapsed.
        assert!(d.is_settled(t0 + Duration::from_millis(400)));
        assert!(!d.is_pending(t0 + Duration::from_millis(400)));
    }

    #[test]
    fn recording_another_transition_resets_the_window() {
        let mut d = PowerDebouncer::new();
        let t0 = base();
        d.record_transition(t0);
        // A second transition arrives 50ms later; the window restarts.
        let t1 = t0 + Duration::from_millis(50);
        d.record_transition(t1);
        assert!(d.is_pending(t1 + Duration::from_millis(399)));
        assert!(!d.is_settled(t1 + Duration::from_millis(399)));
        assert!(d.is_settled(t1 + Duration::from_millis(400)));
    }

    #[test]
    fn with_duration_configures_the_window() {
        let mut d = PowerDebouncer::with_duration(Duration::from_millis(1000));
        let t0 = base();
        d.record_transition(t0);
        assert!(d.is_pending(t0 + Duration::from_millis(999)));
        assert!(d.is_settled(t0 + Duration::from_millis(1000)));
    }

    #[test]
    fn reset_clears_the_recorded_transition() {
        let mut d = PowerDebouncer::new();
        let t0 = base();
        d.record_transition(t0);
        d.reset();
        assert!(d.is_settled(t0));
        assert!(!d.is_pending(t0));
    }

    #[test]
    fn without_any_transition_nothing_is_pending() {
        let d = PowerDebouncer::new();
        let t0 = base();
        assert!(d.is_settled(t0));
        assert!(!d.is_pending(t0));
    }
}
