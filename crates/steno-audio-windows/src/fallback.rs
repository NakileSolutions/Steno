//! When to give up on per-app capture for the whole output device.
//!
//! Process loopback is reported to deliver only silence for the new Teams desktop app while it
//! plays a call (microsoft/Windows-classic-samples#414; `docs/spikes.md` S6). Silence alone
//! proves nothing (nobody speaks), so the capture is compared with what Windows' own meters say
//! the app plays: its audio sessions' peak meters, or, when no session can be tied to the app,
//! the output device's meter, over a longer time since that one also counts every other app.
//! Once the capture stayed silent while the app was heard for long enough, the session switches
//! to the output device (`STENO_TAP_MODE=global` from the start) and says so with a recoverable
//! `tap_failed`.

use std::time::Duration;

/// Peak (linear, 0 to 1) from which a meter counts as playing sound: about −40 dBFS.
pub const HEARD: f32 = 0.01;
/// Peak below which the captured sound counts as silence: about −80 dBFS, digital silence or
/// dither, far below any voice.
pub const SILENT: f32 = 1e-4;
/// Silent capture while the app's own sessions play, before falling back.
pub const SESSION_EVIDENCE: Duration = Duration::from_secs(5);
/// Silent capture while only the output device plays (no session tied to the app), before
/// falling back: longer, since another app (music, a video) may be what is heard.
pub const DEVICE_EVIDENCE: Duration = Duration::from_secs(20);

/// What the meters said over one observation period.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observation {
    /// Loudest sample the app's capture delivered.
    pub captured_peak: f32,
    /// Loudest peak of the app's audio sessions, `None` when no session belongs to it.
    pub session_peak: Option<f32>,
    /// Loudest peak of the output device the app plays on (or the default one).
    pub device_peak: Option<f32>,
}

/// Evidence gathered for one captured app.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SilenceWatch {
    with_session: Duration,
    with_device: Duration,
}

impl SilenceWatch {
    /// Adds one observation lasting `elapsed`; true when the capture should fall back to the
    /// output device. Any sound captured clears the evidence: the capture works.
    pub fn observe(&mut self, elapsed: Duration, o: Observation) -> bool {
        if o.captured_peak >= SILENT {
            *self = SilenceWatch::default();
            return false;
        }
        match o.session_peak {
            Some(peak) if peak >= HEARD => self.with_session += elapsed,
            // The app has a session, and it is quiet: nothing is missed.
            Some(_) => {}
            None => {
                if o.device_peak.is_some_and(|p| p >= HEARD) {
                    self.with_device += elapsed;
                }
            }
        }
        self.with_session >= SESSION_EVIDENCE || self.with_device >= DEVICE_EVIDENCE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = Duration::from_secs(1);

    fn obs(captured: f32, session: Option<f32>, device: Option<f32>) -> Observation {
        Observation { captured_peak: captured, session_peak: session, device_peak: device }
    }

    #[test]
    fn a_working_capture_never_falls_back() {
        let mut w = SilenceWatch::default();
        for _ in 0..600 {
            assert!(!w.observe(TICK, obs(0.2, Some(0.3), Some(0.3))));
        }
    }

    #[test]
    fn silence_while_the_app_plays_falls_back_after_a_few_seconds() {
        let mut w = SilenceWatch::default();
        for _ in 0..4 {
            assert!(!w.observe(TICK, obs(0.0, Some(0.2), Some(0.2))));
        }
        // A quiet moment of the call neither counts nor clears the evidence.
        assert!(!w.observe(TICK, obs(0.0, Some(0.001), Some(0.001))));
        assert!(w.observe(TICK, obs(0.0, Some(0.2), Some(0.2))));
    }

    #[test]
    fn captured_sound_clears_the_evidence() {
        let mut w = SilenceWatch::default();
        for _ in 0..4 {
            w.observe(TICK, obs(0.0, Some(0.2), None));
        }
        assert!(!w.observe(TICK, obs(0.05, Some(0.2), None)));
        for _ in 0..4 {
            assert!(!w.observe(TICK, obs(0.0, Some(0.2), None)));
        }
        assert!(w.observe(TICK, obs(0.0, Some(0.2), None)));
    }

    #[test]
    fn silence_with_nothing_playing_is_just_a_quiet_call() {
        let mut w = SilenceWatch::default();
        for _ in 0..3_600 {
            assert!(!w.observe(TICK, obs(0.0, Some(0.0), Some(0.0))));
            assert!(!w.observe(TICK, obs(0.0, None, None)));
        }
    }

    #[test]
    fn without_a_session_of_the_app_the_device_meter_needs_longer() {
        let mut w = SilenceWatch::default();
        for _ in 0..19 {
            assert!(!w.observe(TICK, obs(0.0, None, Some(0.3))));
        }
        assert!(w.observe(TICK, obs(0.0, None, Some(0.3))));
        // The app's own quiet session wins over a loud device (another app plays).
        let mut w = SilenceWatch::default();
        for _ in 0..60 {
            assert!(!w.observe(TICK, obs(0.0, Some(0.0), Some(0.3))));
        }
    }
}
