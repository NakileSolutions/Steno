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
//! answers `bad_command` (see `steno-audio-common`'s `protocol` module, the Linux sidecar's
//! protocol handling, whose round-trip tests bind both views).

#![forbid(unsafe_code)]

mod command;
mod event;
mod types;

pub use command::SidecarCommand;
pub use event::SidecarEvent;
pub use types::{
    AudioDevice, AudioDevices, CalendarAttendee, CalendarEvent, CaptureState, Channel, ErrorCode, PermissionValue, RetranscribeItem,
    RetranscribedItem, Turn, WatchApp, bundle_match_length,
};

/// Sounds a `play` command accepts.
pub const SOUNDS: [&str; 1] = ["detect"];

/// Permissions a `request_permission` command accepts, and the fields of the `permissions` event.
pub const PERMISSION_KINDS: [&str; 4] = ["microphone", "system_audio", "accessibility", "calendar"];

/// Recordings of a meeting that `diarize` and `retranscribe` may read in `audio_dir`.
pub const AUDIO_FILES: [&str; 2] = ["them.wav", "me.wav"];

/// Stages of a `transcribe_file`, in order, as `file_progress.stage` names them: decoding the file,
/// transcribing its sentences, identifying its speakers.
pub const FILE_STAGES: [&str; 3] = ["decode", "transcribe", "diarize"];

/// Name of the temporary decoded audio (16 kHz mono WAV) a `transcribe_file` writes in its
/// `audio_dir`.
pub const DECODED_FILE: &str = "decoded.wav";

/// Environment variable the core sets on a recording import's sidecar: the absolute path of an
/// installed `ffmpeg`, found by the core (`paths::resolve_program`). The Linux sidecar sends what its
/// own decoder cannot read (Opus…) through it; unset, those formats answer `file_unsupported`.
pub const FFMPEG_ENV: &str = "STENO_FFMPEG";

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

/// Timestamp of the protocol: ISO 8601 time in the zone of `t`, in whole seconds, with a colon
/// in the offset and never `Z` (`2026-11-26T10:41:12+01:00`, `+00:00` at a zero offset).
///
/// An offset with seconds (local mean time of old dates, `-00:44:30`) is cut to whole minutes
/// and the time shown in that offset, so the instant stays exact and the text stays RFC 3339.
#[must_use]
pub fn iso8601(t: &jiff::ZonedDateTime) -> String {
    let seconds = t.offset().seconds();
    let shown = match jiff::tz::Offset::from_seconds(seconds - seconds % 60) {
        Ok(minutes) if minutes.seconds() != seconds => t.with_time_zone(jiff::tz::TimeZone::fixed(minutes)),
        _ => t.clone(),
    };
    shown.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// Parses an RFC 3339 timestamp (`2026-11-26T10:41:12+01:00`, `2026-11-26T09:41:12.5Z`) into
/// a time in the fixed offset it carries (`Z` and `-00:00` are a zero offset).
///
/// Only the RFC 3339 grammar is accepted: a date without a time, a time without an offset, and
/// the RFC 9557 extensions (`[Europe/Paris]` annotations) return `None`.
#[must_use]
pub fn parse_rfc3339(s: &str) -> Option<jiff::ZonedDateTime> {
    let (offset, fraction_end) = rfc3339_shape(s.as_bytes())?;
    // Nanoseconds are the finest precision kept; RFC 3339 allows more digits.
    let t: jiff::Timestamp = match fraction_end {
        Some(end) if end > 29 => format!("{}{}", s.get(..29)?, s.get(end..)?).parse().ok()?,
        _ => s.parse().ok()?,
    };
    Some(t.to_zoned_datetime(jiff::tz::TimeZone::fixed(jiff::tz::Offset::from_seconds(offset).ok()?)))
}

/// Offset in seconds of a string shaped like an RFC 3339 timestamp, and where its fraction of
/// a second ends; `None` for any other shape.
fn rfc3339_shape(b: &[u8]) -> Option<(i32, Option<usize>)> {
    let digits = |from: usize, to: usize| b.get(from..to).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    let at = |i: usize, set: &[u8]| b.get(i).is_some_and(|c| set.contains(c));
    let date_time = digits(0, 4)
        && at(4, b"-")
        && digits(5, 7)
        && at(7, b"-")
        && digits(8, 10)
        && at(10, b"Tt ")
        && digits(11, 13)
        && at(13, b":")
        && digits(14, 16)
        && at(16, b":")
        && digits(17, 19);
    if !date_time {
        return None;
    }
    let mut i = 19;
    let mut fraction_end = None;
    if at(i, b".") {
        let fraction = b.get(i + 1..).map_or(0, |r| r.iter().take_while(|c| c.is_ascii_digit()).count());
        if fraction == 0 {
            return None;
        }
        i += 1 + fraction;
        fraction_end = Some(i);
    }
    let two = |hi: u8, lo: u8| -> Option<i32> {
        (hi.is_ascii_digit() && lo.is_ascii_digit()).then(|| i32::from(hi - b'0') * 10 + i32::from(lo - b'0'))
    };
    let offset = match b.get(i..)? {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let (hours, minutes) = (two(*h1, *h2).filter(|h| *h <= 23)?, two(*m1, *m2).filter(|m| *m <= 59)?);
            let seconds = hours * 3600 + minutes * 60;
            if *sign == b'-' { -seconds } else { seconds }
        }
        _ => return None,
    };
    Some((offset, fraction_end))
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
        let s = iso8601(&jiff::ZonedDateTime::now());
        assert!(!s.ends_with('Z'));
        assert_eq!(&s[s.len() - 3..s.len() - 2], ":");
        assert_eq!(s.len(), "2026-11-26T10:41:12+01:00".len(), "{s}");
    }

    #[test]
    fn utc_timestamp_has_a_numeric_offset() {
        let t: jiff::Timestamp = "2026-11-26T09:41:12.987654Z".parse().unwrap();
        let s = iso8601(&t.to_zoned_datetime(jiff::tz::TimeZone::UTC));
        assert_eq!(s, "2026-11-26T09:41:12+00:00");
        assert!(!s.ends_with('Z'));
        assert_eq!(&s[s.len() - 3..s.len() - 2], ":");
        let plus_one = t.to_zoned_datetime(jiff::tz::TimeZone::fixed(jiff::tz::Offset::constant(1)));
        assert_eq!(iso8601(&plus_one), "2026-11-26T10:41:12+01:00");
    }

    #[test]
    fn offsets_with_seconds_are_cut_to_minutes() {
        let t: jiff::Timestamp = "1960-01-01T12:00:00Z".parse().unwrap();
        let lmt = t.to_zoned_datetime(jiff::tz::TimeZone::fixed(jiff::tz::Offset::from_seconds(-2670).unwrap()));
        let s = iso8601(&lmt);
        assert_eq!(s, "1960-01-01T11:16:00-00:44");
        assert_eq!(parse_rfc3339(&s).unwrap().timestamp(), t);
    }

    #[test]
    fn rfc3339_accepts_offsets_and_fractions() {
        let expected: jiff::Timestamp = "2026-11-25T23:00:00Z".parse().unwrap();
        for s in [
            "2026-11-26T00:00:00+01:00",
            "2026-11-25T23:00:00Z",
            "2026-11-25T23:00:00z",
            "2026-11-25t23:00:00Z",
            "2026-11-25 23:00:00Z",
            "2026-11-25T23:00:00+00:00",
            "2026-11-25T23:00:00-00:00",
            "2026-11-25T18:00:00-05:00",
            "2026-11-25T23:00:00.000Z",
        ] {
            assert_eq!(parse_rfc3339(s).map(|t| t.timestamp()), Some(expected), "{s}");
        }
        let half = parse_rfc3339("2026-11-25T23:00:00.5Z").unwrap();
        assert_eq!(half.timestamp(), expected + jiff::SignedDuration::from_millis(500));
        // The offset of the string is kept, so the local reading of the time is too.
        let t = parse_rfc3339("2026-11-26T10:41:12+01:00").unwrap();
        assert_eq!(t.strftime("%d/%m/%Y %H:%M").to_string(), "26/11/2026 10:41");
        assert_eq!(t.offset().seconds(), 3600);
        assert_eq!(parse_rfc3339("2026-11-25T18:30:00-05:30").unwrap().offset().seconds(), -19800);
        assert_eq!(parse_rfc3339("2026-11-25T23:00:00-00:00").unwrap().offset().seconds(), 0);
        // Digits past the nanosecond are dropped, not refused.
        let fine = parse_rfc3339("2026-11-25T23:00:00.1234567891234+01:00").unwrap();
        assert_eq!(fine.timestamp(), "2026-11-25T22:00:00.123456789Z".parse().unwrap());
    }

    #[test]
    fn rfc3339_rejects_other_shapes() {
        for s in [
            "",
            "pas-une-date",
            "2026-11-26",
            "2026-11-26T10:00:00",
            "2026-11-26T10:00+01:00",
            "2026-11-26T10:00:00+01",
            "2026-11-26T10:00:00+0100",
            "20261126T100000Z",
            "2026-11-26T10:00:00.Z",
            "2026-11-26T10:00:00+01:00[Europe/Paris]",
            "2026-11-26T10:00:00Z ",
            "2026-11-26T10:00:00+24:00",
            "2026-11-26T10:00:00+01:60",
            "2026-13-26T10:00:00Z",
            "2026-11-26T25:00:00Z",
        ] {
            assert_eq!(parse_rfc3339(s), None, "{s}");
        }
    }

    #[test]
    fn bounds_are_ordered() {
        assert!(SILENCE_RANGE.0 < SILENCE_RANGE.1);
        assert!(!AUDIO_FILES.contains(&DECODED_FILE), "the decoded file never takes the name of a meeting recording");
        assert!(WAKE_TEST_SECONDS.0 >= 1 && WAKE_TEST_SECONDS.0 < WAKE_TEST_SECONDS.1);
    }
}
