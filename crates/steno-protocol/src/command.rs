//! Core → sidecar messages.

use crate::types::{RetranscribeItem, WatchApp};
use serde::{Deserialize, Serialize};

/// Command sent by the core (`"cmd"` field). Device fields are `null` for the system default.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum SidecarCommand {
    /// Call apps to watch.
    Watch {
        apps: Vec<WatchApp>,
    },
    Start {
        vocabulary: Vec<String>,
        silence_ms: u32,
        keep_audio: bool,
        audio_dir: String,
        /// Apps whose sound is captured (empty: every watched app).
        #[serde(default)]
        apps: Vec<String>,
        /// Microphone id (`None`: the system default).
        #[serde(default)]
        input_device: Option<String>,
        /// In-person meeting: microphone only, no app capture and no echo cancellation.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        room: bool,
        /// Spoken language hint for the live recognizer (ISO code, e.g. `fr`, `en`).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        language: String,
    },
    /// Changes the microphone (during the capture or for the next `start`).
    SetInput {
        device: Option<String>,
    },
    /// Asks for the device list.
    Devices,
    /// Plays one of [`crate::SOUNDS`] on an output (`None`: the default output).
    Play {
        sound: String,
        device: Option<String>,
    },
    Stop,
    Aside {
        on: bool,
    },
    /// Mutes (or unmutes) the microphone in Sténo.
    Mute {
        on: bool,
    },
    /// Pauses the capture (nothing is transcribed).
    Pause,
    Resume,
    /// Records for `seconds`, within [`crate::WAKE_TEST_SECONDS`], and transcribes what was heard.
    WakeTest {
        seconds: u32,
        /// Spoken language hint for that transcription outside a capture (ISO code, e.g. `fr`,
        /// `en`); during a capture, the sidecar uses the language of its `start`.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        language: String,
    },
    Diarize {
        meeting_id: String,
        audio_dir: String,
        /// Recording to analyze in `audio_dir`: `them.wav` (call, the default) or `me.wav`
        /// (in-person meeting).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
    },
    /// End-of-meeting transcription in a given language.
    Retranscribe {
        meeting_id: String,
        audio_dir: String,
        language: String,
        vocabulary: Vec<String>,
        items: Vec<RetranscribeItem>,
    },
    /// Transcribes an existing audio or video file (`docs/contracts.md` §2, "Recording import"):
    /// decoded to 16 kHz mono into [`crate::DECODED_FILE`] in `audio_dir`, cut by voice detection,
    /// transcribed with the end-of-meeting model in `language`, then diarized when `diarize`.
    /// Answered by `file_progress`, `file_segment` and one `file_done` (or a `file_*` error).
    TranscribeFile {
        request_id: String,
        /// Absolute path of the file to read (never written, never copied).
        file: String,
        /// Folder of the temporary decoded audio, created by the core and deleted by it.
        audio_dir: String,
        language: String,
        #[serde(default)]
        vocabulary: Vec<String>,
        #[serde(default)]
        diarize: bool,
    },
    /// Stops the transcription of a file: the sidecar answers `file_cancelled` and sends nothing
    /// more for it.
    CancelFile {
        request_id: String,
    },
    Permissions,
    /// Shows the system prompt of a permission (one of [`crate::PERMISSION_KINDS`]).
    RequestPermission {
        kind: String,
    },
    /// Calendar events between two ISO 8601 instants.
    CalendarEvents {
        #[serde(skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
    Shutdown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format() {
        let c = serde_json::to_string(&SidecarCommand::Aside { on: true }).unwrap();
        assert_eq!(c, r#"{"cmd":"aside","on":true}"#);
        let w = serde_json::to_string(&SidecarCommand::Watch {
            apps: vec![WatchApp { id: "slack".into(), name: "Slack".into(), bundles: vec!["com.tinyspeck.slackmacgap".into()] }],
        })
        .unwrap();
        assert_eq!(w, r#"{"cmd":"watch","apps":[{"id":"slack","name":"Slack","bundles":["com.tinyspeck.slackmacgap"]}]}"#);
        assert_eq!(serde_json::to_string(&SidecarCommand::Stop).unwrap(), r#"{"cmd":"stop"}"#);
        let d = SidecarCommand::Diarize { meeting_id: "m".into(), audio_dir: "/a".into(), file: None };
        assert_eq!(serde_json::to_string(&d).unwrap(), r#"{"cmd":"diarize","meeting_id":"m","audio_dir":"/a"}"#);
        let c = SidecarCommand::CalendarEvents { from: None, to: None };
        assert_eq!(serde_json::to_string(&c).unwrap(), r#"{"cmd":"calendar_events"}"#);
        let f = SidecarCommand::TranscribeFile {
            request_id: "r1".into(),
            file: "/rec/point.m4a".into(),
            audio_dir: "/cache/import-r1".into(),
            language: "fr".into(),
            vocabulary: vec![],
            diarize: true,
        };
        assert_eq!(
            serde_json::to_string(&f).unwrap(),
            r#"{"cmd":"transcribe_file","request_id":"r1","file":"/rec/point.m4a","audio_dir":"/cache/import-r1","language":"fr","vocabulary":[],"diarize":true}"#
        );
        let c = SidecarCommand::CancelFile { request_id: "r1".into() };
        assert_eq!(serde_json::to_string(&c).unwrap(), r#"{"cmd":"cancel_file","request_id":"r1"}"#);
    }

    #[test]
    fn wake_test_carries_the_live_language() {
        let w = SidecarCommand::WakeTest { seconds: 8, language: "en".into() };
        assert_eq!(serde_json::to_string(&w).unwrap(), r#"{"cmd":"wake_test","seconds":8,"language":"en"}"#);
        // An empty language is left out, as in `start`.
        let w = SidecarCommand::WakeTest { seconds: 8, language: String::new() };
        assert_eq!(serde_json::to_string(&w).unwrap(), r#"{"cmd":"wake_test","seconds":8}"#);
        assert_eq!(serde_json::from_str::<SidecarCommand>(r#"{"cmd":"wake_test","seconds":8}"#).unwrap(), w);
    }

    #[test]
    fn start_carries_the_live_language() {
        let start = |language: &str| SidecarCommand::Start {
            vocabulary: vec![],
            silence_ms: 1000,
            keep_audio: true,
            audio_dir: "/tmp/m".into(),
            apps: vec![],
            input_device: None,
            room: false,
            language: language.into(),
        };
        let c = serde_json::to_string(&start("en")).unwrap();
        assert!(c.ends_with(r#""input_device":null,"language":"en"}"#), "{c}");
        // An empty language is left out, so the sidecar keeps its default.
        let c = serde_json::to_string(&start("")).unwrap();
        assert!(!c.contains("language"), "{c}");
    }
}
