//! Sidecar → core messages.

use crate::types::{AudioDevice, CalendarEvent, RetranscribedItem, Turn};
use serde::{Deserialize, Serialize};

/// Event sent by a sidecar (`"type"` field), parsed leniently: missing optional fields take
/// their default, unknown fields are ignored and an unknown `type` gives [`SidecarEvent::Unknown`].
/// Permission states, channels, capture states and error codes stay strings so that a value
/// this version does not know never makes the whole line unreadable.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SidecarEvent {
    Ready {
        #[serde(default)]
        version: String,
        #[serde(default)]
        asr: String,
    },
    Permissions {
        #[serde(default)]
        microphone: String,
        #[serde(default)]
        system_audio: String,
        #[serde(default)]
        accessibility: String,
        #[serde(default)]
        calendar: String,
    },
    /// Call started or ended in a watched app.
    Call {
        active: bool,
        app: String,
        #[serde(default)]
        title: Option<String>,
    },
    /// Former format (Teams only), still accepted.
    TeamsCall {
        active: bool,
        #[serde(default)]
        title: Option<String>,
    },
    Segment {
        ts: String,
        #[serde(default)]
        t0: Option<f64>,
        #[serde(default)]
        t1: Option<f64>,
        channel: String,
        text: String,
        #[serde(default)]
        private: bool,
        /// Speaker recognized live by the sidecar (`S1`…), `them` channel only.
        #[serde(default)]
        speaker: Option<String>,
    },
    Level {
        me: f64,
        them: f64,
    },
    /// Available microphones and outputs.
    Devices {
        #[serde(default)]
        inputs: Vec<AudioDevice>,
        #[serde(default)]
        outputs: Vec<AudioDevice>,
    },
    State {
        state: String,
    },
    WakeTest {
        text: String,
    },
    Diarization {
        #[serde(default)]
        meeting_id: String,
        turns: Vec<Turn>,
    },
    /// Answer to `calendar_events`.
    Calendar {
        #[serde(default)]
        events: Vec<CalendarEvent>,
    },
    Retranscription {
        #[serde(default)]
        meeting_id: String,
        #[serde(default)]
        items: Vec<RetranscribedItem>,
    },
    /// Progress of a `transcribe_file`: `done` of `total` seconds of the file through `stage`
    /// (one of [`crate::FILE_STAGES`]).
    FileProgress {
        #[serde(default)]
        request_id: String,
        #[serde(default)]
        stage: String,
        #[serde(default)]
        done: f64,
        #[serde(default)]
        total: f64,
    },
    /// A sentence of a `transcribe_file`, in seconds from the start of the file.
    FileSegment {
        #[serde(default)]
        request_id: String,
        t0: f64,
        t1: f64,
        text: String,
    },
    /// End of a `transcribe_file`: the file's length and its speaker turns (empty when diarization
    /// was not asked, found a single voice or failed).
    FileDone {
        #[serde(default)]
        request_id: String,
        #[serde(default)]
        duration: f64,
        #[serde(default)]
        turns: Vec<Turn>,
    },
    Error {
        code: String,
        #[serde(default)]
        message: String,
        #[serde(default)]
        recoverable: bool,
    },
    /// Event type this version does not know.
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> SidecarEvent {
        serde_json::from_str(line).unwrap()
    }

    #[test]
    fn lenient_parsing() {
        let e = parse(
            r#"{"type":"segment","ts":"2026-11-26T10:41:12+01:00","t0":668.2,"t1":672.9,"channel":"me","text":"Sténo, cherche…","private":false,"extra":1}"#,
        );
        assert!(matches!(e, SidecarEvent::Segment { ref channel, speaker: None, .. } if channel == "me"));
        assert_eq!(parse(r#"{"type":"new_type","x":1}"#), SidecarEvent::Unknown);
        assert_eq!(parse(r#"{"type":"teams_call","active":true,"title":null}"#), SidecarEvent::TeamsCall { active: true, title: None });
        assert_eq!(
            parse(r#"{"type":"call","active":true,"app":"slack","title":"Huddle"}"#),
            SidecarEvent::Call { active: true, app: "slack".into(), title: Some("Huddle".into()) }
        );
        assert_eq!(parse(r#"{"type":"ready"}"#), SidecarEvent::Ready { version: String::new(), asr: String::new() });
        assert_eq!(
            parse(r#"{"type":"file_progress","request_id":"r1","stage":"decode","done":12.5,"total":600}"#),
            SidecarEvent::FileProgress { request_id: "r1".into(), stage: "decode".into(), done: 12.5, total: 600.0 }
        );
        assert_eq!(
            parse(r#"{"type":"file_done","request_id":"r1"}"#),
            SidecarEvent::FileDone { request_id: "r1".into(), duration: 0.0, turns: vec![] }
        );
    }
}
