//! Payloads shared by commands and events, and the closed sets of values a sidecar sends.

use serde::{Deserialize, Serialize};

/// Microphone or output device (`devices` event). `default` is the system's current choice;
/// `transport` is one of `builtin | usb | bluetooth | virtual | aggregate | other`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub transport: String,
}

/// Available microphones and outputs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct AudioDevices {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
}

/// Speaker turn found by diarization, in seconds from the start of the recording.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Turn {
    pub t0: f64,
    pub t1: f64,
    pub speaker: String,
}

/// Segment to transcribe again: recording (one of [`crate::AUDIO_FILES`]) and bounds in seconds.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct RetranscribeItem {
    pub id: i64,
    pub file: String,
    pub t0: f64,
    pub t1: f64,
}

/// New text of a segment transcribed again.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct RetranscribedItem {
    pub id: i64,
    pub text: String,
}

/// Attendee of a calendar event. `status` is one of
/// `accepted | declined | tentative | pending | unknown`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct CalendarAttendee {
    pub name: Option<String>,
    pub email: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub organizer: bool,
    #[serde(default)]
    pub me: bool,
}

/// Calendar event (`calendar` event), with ISO 8601 `start` and `end`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct CalendarEvent {
    pub id: String,
    pub title: String,
    pub start: String,
    pub end: String,
    #[serde(default)]
    pub all_day: bool,
    pub location: Option<String>,
    pub url: Option<String>,
    pub notes: Option<String>,
    pub calendar: Option<String>,
    #[serde(default)]
    pub attendees: Vec<CalendarAttendee>,
    /// Id of the recurring series the occurrence belongs to (`None`: a one-off event, or a
    /// sidecar that does not say). The same for every occurrence of the series.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
}

/// Call app to watch (`watch` command): `bundles` are macOS bundle identifiers or, on Linux,
/// executable and Flatpak or Snap application id prefixes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WatchApp {
    pub id: String,
    pub name: String,
    pub bundles: Vec<String>,
}

/// Length, in characters, of the longest of `prefixes` that `candidate` starts with, case
/// ignored; `None` when none does (an empty prefix matches nothing). This is how a
/// [`WatchApp`]'s `bundles` match a process or an installed app (`docs/contracts.md` §2): the
/// Linux sidecar and the core's doctor use it, and the Swift sidecar applies the same rule
/// (`WatchedApp.matchLength` in `Protocol.swift`).
pub fn bundle_match_length<S: AsRef<str>>(prefixes: &[S], candidate: &str) -> Option<usize> {
    let c = candidate.to_lowercase();
    prefixes
        .iter()
        .map(|p| p.as_ref().to_lowercase())
        .filter(|p| !p.is_empty() && c.starts_with(p.as_str()))
        .map(|p| p.chars().count())
        .max()
}

/// State of one permission (`permissions` event).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionValue {
    Granted,
    Denied,
    Unknown,
}

/// Capture state (`state` event).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureState {
    Listening,
    Paused,
    Stopped,
}

/// Audio channel of a segment: the user's microphone (`me`) or the call app (`them`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Me,
    Them,
}

impl Channel {
    /// Wire name of the channel.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Me => "me",
            Channel::Them => "them",
        }
    }
}

/// Code of an `error` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    MicDenied,
    SystemAudioDenied,
    TapFailed,
    DeviceChanged,
    /// The requested microphone is missing (or was unplugged): the default one is used.
    DeviceMissing,
    /// The meeting audio (`me.wav` / `them.wav`) cannot be created or written: listening goes
    /// on without it. Sent at most once per capture session.
    RecordingFailed,
    AsrFailed,
    ModelMissing,
    BadCommand,
    /// A `diarize` command failed (audio file missing, models unavailable, processing error).
    DiarizeFailed,
    /// A `retranscribe` command failed (model unavailable or unsupported language).
    RetranscribeFailed,
    /// A `wake_test` command failed (microphone or recognizer unavailable, transcription error).
    WakeTestFailed,
    /// `transcribe_file`: no decoder for this file's format or codec.
    FileUnsupported,
    /// `transcribe_file`: the file is damaged or truncated (its container or audio cannot be read).
    FileDamaged,
    /// `transcribe_file`: the audio is protected (DRM) and cannot be decoded.
    FileProtected,
    /// `transcribe_file`: the file holds no audio track, or none long enough.
    FileEmpty,
    /// `transcribe_file` failed for another reason (models unavailable, disk full, processing error).
    FileFailed,
    /// `transcribe_file` stopped by `cancel_file`.
    FileCancelled,
}

impl ErrorCode {
    /// Wire name of the code.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::MicDenied => "mic_denied",
            ErrorCode::SystemAudioDenied => "system_audio_denied",
            ErrorCode::TapFailed => "tap_failed",
            ErrorCode::DeviceChanged => "device_changed",
            ErrorCode::DeviceMissing => "device_missing",
            ErrorCode::RecordingFailed => "recording_failed",
            ErrorCode::AsrFailed => "asr_failed",
            ErrorCode::ModelMissing => "model_missing",
            ErrorCode::BadCommand => "bad_command",
            ErrorCode::DiarizeFailed => "diarize_failed",
            ErrorCode::RetranscribeFailed => "retranscribe_failed",
            ErrorCode::WakeTestFailed => "wake_test_failed",
            ErrorCode::FileUnsupported => "file_unsupported",
            ErrorCode::FileDamaged => "file_damaged",
            ErrorCode::FileProtected => "file_protected",
            ErrorCode::FileEmpty => "file_empty",
            ErrorCode::FileFailed => "file_failed",
            ErrorCode::FileCancelled => "file_cancelled",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire<T: Serialize>(v: T) -> String {
        serde_json::to_value(v).unwrap().as_str().unwrap().to_string()
    }

    #[test]
    fn as_str_matches_the_serialized_name() {
        for c in [Channel::Me, Channel::Them] {
            assert_eq!(wire(c), c.as_str());
        }
        for c in [
            ErrorCode::MicDenied,
            ErrorCode::SystemAudioDenied,
            ErrorCode::TapFailed,
            ErrorCode::DeviceChanged,
            ErrorCode::DeviceMissing,
            ErrorCode::RecordingFailed,
            ErrorCode::AsrFailed,
            ErrorCode::ModelMissing,
            ErrorCode::BadCommand,
            ErrorCode::DiarizeFailed,
            ErrorCode::RetranscribeFailed,
            ErrorCode::WakeTestFailed,
            ErrorCode::FileUnsupported,
            ErrorCode::FileDamaged,
            ErrorCode::FileProtected,
            ErrorCode::FileEmpty,
            ErrorCode::FileFailed,
            ErrorCode::FileCancelled,
        ] {
            assert_eq!(wire(c), c.as_str());
        }
        assert_eq!(ErrorCode::RecordingFailed.as_str(), "recording_failed");
        assert_eq!(wire(PermissionValue::Granted), "granted");
        assert_eq!(wire(CaptureState::Listening), "listening");
    }

    #[test]
    fn bundle_prefixes_match_case_insensitively() {
        let prefixes = ["com.example.meet", "COM.EXAMPLE", ""];
        assert_eq!(bundle_match_length(&prefixes, "com.example.meet.desktop"), Some(16), "longest prefix wins");
        assert_eq!(bundle_match_length(&prefixes, "com.Example.chat"), Some(11), "case ignored");
        assert_eq!(bundle_match_length(&prefixes, "org.example.meet"), None, "an empty prefix matches nothing");
        assert_eq!(bundle_match_length(&["com.example.meet.desktop"], "com.example.meet"), None);
        assert_eq!(bundle_match_length::<&str>(&[], "com.example.meet"), None);
    }

    #[test]
    fn audio_device_default_flag_on_the_wire() {
        let d = AudioDevice { id: "a".into(), name: "A".into(), default: true, transport: "usb".into() };
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v, serde_json::json!({"id": "a", "name": "A", "default": true, "transport": "usb"}));
        let lenient: AudioDevice = serde_json::from_str(r#"{"id":"b","name":"B"}"#).unwrap();
        assert!(!lenient.default);
        assert_eq!(lenient.transport, "");
    }

    #[test]
    fn calendar_event_defaults() {
        let e: CalendarEvent = serde_json::from_str(
            r#"{"id":"e","title":"Daily","start":"2026-11-27T09:30:00+01:00","end":"2026-11-27T09:45:00+01:00","location":null,"url":null,"notes":null,"calendar":null}"#,
        )
        .unwrap();
        assert!(!e.all_day);
        assert!(e.attendees.is_empty());
        let v = serde_json::to_value(&e).unwrap();
        assert!(v["location"].is_null(), "unknown optional fields stay explicit nulls");
    }
}
