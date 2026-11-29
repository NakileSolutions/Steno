//! Wire types of the JSON-lines protocol between the core and the audio sidecars
//! (`docs/contracts.md` §2), shared by `steno-core` (the client) and `steno-audio-linux`
//! (a sidecar). The Swift sidecar (`audio/StenoAudio`) implements the same contract.
//!
//! - One JSON object per line, UTF-8, ended by `"\n"`.
//! - Core → sidecar: [`SidecarCommand`] (`"cmd"` field).
//! - Sidecar → core: [`SidecarEvent`] (`"type"` field).
//!
//! [`SidecarCommand`] and [`SidecarEvent`] are the client's lenient view: unknown fields are
//! ignored, missing optional fields take their default, and an unknown event type parses as
//! [`SidecarEvent::Unknown`]. A sidecar validates the commands it receives on its own and
//! answers `bad_command` (see `steno-audio-linux`'s `protocol` module, whose round-trip tests
//! bind both views).

#![forbid(unsafe_code)]

mod command;
mod event;
mod types;

pub use command::SidecarCommand;
pub use event::SidecarEvent;
pub use types::{
    AudioDevice, AudioDevices, CalendarAttendee, CalendarEvent, CaptureState, Channel, ErrorCode, PermissionValue, RetranscribeItem,
    RetranscribedItem, Turn, WatchApp,
};

/// Sounds a `play` command accepts.
pub const SOUNDS: [&str; 1] = ["detect"];

/// Permissions a `request_permission` command accepts, and the fields of the `permissions` event.
pub const PERMISSION_KINDS: [&str; 4] = ["microphone", "system_audio", "accessibility", "calendar"];

/// Recordings of a meeting that `diarize` and `retranscribe` may read in `audio_dir`.
pub const AUDIO_FILES: [&str; 2] = ["them.wav", "me.wav"];

/// Bounds of `start.silence_ms`, inclusive: a sidecar clamps the value into them.
pub const SILENCE_RANGE: (u32, u32) = (300, 3000);

/// Bounds of `wake_test.seconds`, inclusive: a sidecar clamps the value into them, so the core
/// never asks for more.
pub const WAKE_TEST_SECONDS: (u32, u32) = (1, 30);

/// Rounds `value` to `decimals` decimal places; a non-finite value becomes `0.0` (JSON has no
/// infinity or NaN).
#[must_use]
pub fn round(value: f64, decimals: i32) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let f = 10f64.powi(decimals);
    (value * f).round() / f
}

/// Timestamp of the protocol: ISO 8601 local time with a colon in the offset and never `Z`
/// (`2026-11-26T10:41:12+01:00`).
#[must_use]
pub fn iso8601(t: chrono::DateTime<chrono::Local>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_neutralizes_non_finite_values() {
        assert_eq!(round(668.234, 2), 668.23);
        assert_eq!(round(-24.14, 1), -24.1);
        assert_eq!(round(f64::NEG_INFINITY, 1), 0.0);
        assert_eq!(round(f64::NAN, 1), 0.0);
    }

    #[test]
    fn timestamp_without_z() {
        let s = iso8601(chrono::Local::now());
        assert!(!s.ends_with('Z'));
        assert_eq!(&s[s.len() - 3..s.len() - 2], ":");
    }

    #[test]
    fn bounds_are_ordered() {
        assert!(SILENCE_RANGE.0 < SILENCE_RANGE.1);
        assert!(WAKE_TEST_SECONDS.0 >= 1 && WAKE_TEST_SECONDS.0 < WAKE_TEST_SECONDS.1);
    }
}
