//! Hold-to-talk + tap-to-toggle state machine for the single global hotkey.
//!
//! Recording always starts on key *down* so the first word is never clipped.
//! The press length only decides when recording stops:
//! - held >= `hold_threshold`, then released  -> stop on release (hold-to-talk)
//! - released sooner (a tap)                   -> keep recording until the next press (toggle)

use std::time::{Duration, Instant};

pub const DEFAULT_HOLD_THRESHOLD: Duration = Duration::from_millis(350);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    StartRecording,
    StopRecording,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Not recording.
    Idle,
    /// Key is down and recording; not yet known whether this is a hold or a tap.
    Deciding { down_at: Instant },
    /// Tap happened; recording continues until the next press.
    Toggled,
    /// Recording was stopped by a press in toggle mode; swallow that press's release.
    AwaitRelease,
}

#[derive(Debug)]
pub struct HotkeyMachine {
    mode: Mode,
    hold_threshold: Duration,
}

impl Default for HotkeyMachine {
    fn default() -> Self {
        Self::new(DEFAULT_HOLD_THRESHOLD)
    }
}

impl HotkeyMachine {
    pub fn new(hold_threshold: Duration) -> Self {
        Self { mode: Mode::Idle, hold_threshold }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn is_recording(&self) -> bool {
        matches!(self.mode, Mode::Deciding { .. } | Mode::Toggled)
    }

    /// Key pressed. OS auto-repeat sends extra presses while held; those are ignored.
    pub fn key_down(&mut self, now: Instant) -> Action {
        match self.mode {
            Mode::Idle => {
                self.mode = Mode::Deciding { down_at: now };
                Action::StartRecording
            }
            Mode::Toggled => {
                self.mode = Mode::AwaitRelease;
                Action::StopRecording
            }
            Mode::Deciding { .. } | Mode::AwaitRelease => Action::None,
        }
    }

    pub fn key_up(&mut self, now: Instant) -> Action {
        match self.mode {
            Mode::Deciding { down_at } => {
                if now.saturating_duration_since(down_at) >= self.hold_threshold {
                    self.mode = Mode::Idle;
                    Action::StopRecording
                } else {
                    self.mode = Mode::Toggled;
                    Action::None
                }
            }
            Mode::AwaitRelease => {
                self.mode = Mode::Idle;
                Action::None
            }
            Mode::Idle | Mode::Toggled => Action::None,
        }
    }

    /// Start from outside the hotkey (tray menu, UI button): behaves like a tap, so the next
    /// hotkey press stops it.
    pub fn force_start(&mut self) -> Action {
        match self.mode {
            Mode::Idle => {
                self.mode = Mode::Toggled;
                Action::StartRecording
            }
            _ => Action::None,
        }
    }

    /// Stop from outside the hotkey (tray menu, Esc cancel, recorder error).
    pub fn force_stop(&mut self) -> Action {
        let was = self.is_recording();
        self.mode = match self.mode {
            // key is still physically down: swallow its release
            Mode::Deciding { .. } => Mode::AwaitRelease,
            _ => Mode::Idle,
        };
        if was { Action::StopRecording } else { Action::None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn hold_records_while_down_and_stops_on_release() {
        let t = Instant::now();
        let mut m = HotkeyMachine::default();
        assert_eq!(m.key_down(t), Action::StartRecording);
        assert!(m.is_recording());
        assert_eq!(m.key_up(t + ms(2000)), Action::StopRecording);
        assert_eq!(m.mode(), Mode::Idle);
    }

    #[test]
    fn tap_toggles_on_then_next_tap_stops() {
        let t = Instant::now();
        let mut m = HotkeyMachine::default();
        assert_eq!(m.key_down(t), Action::StartRecording);
        assert_eq!(m.key_up(t + ms(120)), Action::None);
        assert_eq!(m.mode(), Mode::Toggled);
        assert!(m.is_recording());
        assert_eq!(m.key_down(t + ms(30_000)), Action::StopRecording);
        assert_eq!(m.key_up(t + ms(30_100)), Action::None);
        assert_eq!(m.mode(), Mode::Idle);
    }

    #[test]
    fn long_press_to_stop_toggle_does_not_restart() {
        let t = Instant::now();
        let mut m = HotkeyMachine::default();
        m.key_down(t);
        m.key_up(t + ms(100));
        assert_eq!(m.key_down(t + ms(5000)), Action::StopRecording);
        assert_eq!(m.key_up(t + ms(7000)), Action::None);
        assert!(!m.is_recording());
    }

    #[test]
    fn auto_repeat_presses_are_ignored() {
        let t = Instant::now();
        let mut m = HotkeyMachine::default();
        m.key_down(t);
        for i in 1..20 {
            assert_eq!(m.key_down(t + ms(30 * i)), Action::None);
        }
        assert_eq!(m.key_up(t + ms(1000)), Action::StopRecording);
    }

    #[test]
    fn threshold_boundary_counts_as_hold() {
        let t = Instant::now();
        let mut m = HotkeyMachine::new(ms(350));
        m.key_down(t);
        assert_eq!(m.key_up(t + ms(350)), Action::StopRecording);
    }

    #[test]
    fn stray_release_when_idle_is_ignored() {
        let mut m = HotkeyMachine::default();
        assert_eq!(m.key_up(Instant::now()), Action::None);
        assert_eq!(m.mode(), Mode::Idle);
    }

    #[test]
    fn force_stop_while_held_swallows_release() {
        let t = Instant::now();
        let mut m = HotkeyMachine::default();
        m.key_down(t);
        assert_eq!(m.force_stop(), Action::StopRecording);
        assert_eq!(m.key_up(t + ms(2000)), Action::None);
        assert_eq!(m.mode(), Mode::Idle);
        assert_eq!(m.key_down(t + ms(3000)), Action::StartRecording);
    }

    #[test]
    fn force_start_then_hotkey_tap_stops() {
        let t = Instant::now();
        let mut m = HotkeyMachine::default();
        assert_eq!(m.force_start(), Action::StartRecording);
        assert_eq!(m.force_start(), Action::None);
        assert_eq!(m.key_down(t), Action::StopRecording);
        assert_eq!(m.key_up(t + ms(50)), Action::None);
        assert_eq!(m.mode(), Mode::Idle);
    }

    #[test]
    fn force_stop_when_idle_is_noop() {
        let mut m = HotkeyMachine::default();
        assert_eq!(m.force_stop(), Action::None);
    }
}
