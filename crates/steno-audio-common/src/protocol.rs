//! Protocole JSON lines entre le sidecar et le cœur (docs/contracts.md §2), identique à celui
//! du sidecar Swift (`audio/StenoAudio/Sources/StenoAudioKit/Protocol.swift`).
//!
//! - Une ligne JSON par message, UTF-8, terminée par "\n".
//! - Sidecar → cœur : [`Outgoing`] (champ "type").
//! - Cœur → sidecar : [`Command`] (champ "cmd"). Les champs inconnus sont ignorés ; une commande
//!   inconnue ou illisible produit une erreur `bad_command`.
//!
//! The wire types shared with the core come from `steno-protocol`; the round-trip tests below
//! check that what the core sends and reads matches this strict side.

use serde_json::{Map, Value, json};
use steno_protocol::{
    AUDIO_FILES, AudioDevices, CalendarEvent, CaptureState, Channel, ErrorCode, PERMISSION_KINDS, PermissionValue, RetranscribeItem,
    RetranscribedItem, SILENCE_RANGE, SOUNDS, Turn, WAKE_TEST_SECONDS, round,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// MARK: - Types partagés

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionsSnapshot {
    pub microphone: PermissionValue,
    pub system_audio: PermissionValue,
    pub accessibility: PermissionValue,
    pub calendar: PermissionValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SegmentPayload {
    /// Horodatage ISO 8601 local avec fuseau de la fin de l'énoncé.
    pub ts: String,
    /// Secondes depuis `start`.
    pub t0: f64,
    pub t1: f64,
    pub channel: Channel,
    pub text: String,
    pub private: bool,
}

/// App de visio surveillée (commande `watch`).
///
/// Sous Linux, chaque « préfixe de bundle » est comparé (début, sans casse) au nom de
/// l'exécutable du processus audio, à son identifiant d'app Flatpak/Snap, puis, en dernier
/// recours, au nom d'application annoncé à PulseAudio (voir `calls.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedApp {
    pub id: String,
    pub name: String,
    pub prefixes: Vec<String>,
}

impl WatchedApp {
    pub fn new(id: &str, name: &str, prefixes: &[&str]) -> Self {
        WatchedApp { id: id.into(), name: name.into(), prefixes: prefixes.iter().map(|p| p.to_string()).collect() }
    }

    /// Liste surveillée avant le premier `watch` : Teams seul (docs/contracts.md §2).
    pub fn defaults() -> Vec<WatchedApp> {
        if cfg!(windows) { Self::windows_defaults() } else { Self::linux_defaults() }
    }

    /// Apps connues des modes en ligne de commande (`--apps`).
    pub fn catalog() -> Vec<WatchedApp> {
        if cfg!(windows) { Self::windows_catalog() } else { Self::linux_catalog() }
    }

    /// Teams on Windows: the new Teams (`ms-teams.exe` and its `ms-teams_*` helpers) and the
    /// classic one (`Teams.exe`). Prefixes carry `.exe` where a shorter one would match another
    /// program.
    pub fn windows_defaults() -> Vec<WatchedApp> {
        vec![WatchedApp::new("teams", "Microsoft Teams", &["ms-teams", "teams.exe"])]
    }

    /// The Windows apps known to the command-line modes (`--apps`). `msedge.exe`, not `msedge`:
    /// the WebView2 processes of Teams and other apps are `msedgewebview2.exe`.
    pub fn windows_catalog() -> Vec<WatchedApp> {
        let mut v = Self::windows_defaults();
        v.push(WatchedApp::new("slack", "Slack", &["slack.exe"]));
        v.push(WatchedApp::new("zoom", "Zoom", &["zoom.exe"]));
        v.push(WatchedApp::new("webex", "Webex", &["webex", "CiscoCollabHost.exe"]));
        v.push(WatchedApp::new("discord", "Discord", &["discord.exe", "vesktop.exe"]));
        v.push(WatchedApp::new(
            "meet",
            "Google Meet (navigateur)",
            &["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "vivaldi.exe", "opera.exe"],
        ));
        v
    }

    /// Teams on Linux (native client, Flatpak, the web wrapper).
    pub fn linux_defaults() -> Vec<WatchedApp> {
        vec![WatchedApp::new("teams", "Microsoft Teams", &["teams-for-linux", "com.github.IsmaelMartinez.teams_for_linux", "teams"])]
    }

    /// The Linux apps known to the command-line modes (`--apps`).
    pub fn linux_catalog() -> Vec<WatchedApp> {
        let mut v = Self::linux_defaults();
        v.push(WatchedApp::new("slack", "Slack", &["slack", "com.slack.Slack"]));
        v.push(WatchedApp::new("zoom", "Zoom", &["zoom", "us.zoom.Zoom"]));
        v.push(WatchedApp::new("webex", "Webex", &["webex", "CiscoCollabHost", "com.cisco.webex"]));
        v.push(WatchedApp::new("discord", "Discord", &["discord", "com.discordapp.Discord", "vesktop", "dev.vencord.Vesktop"]));
        v.push(WatchedApp::new(
            "meet",
            "Google Meet (navigateur)",
            &[
                "chrome",
                "google-chrome",
                "chromium",
                "com.google.Chrome",
                "org.chromium.Chromium",
                "firefox",
                "org.mozilla.firefox",
                "msedge",
                "microsoft-edge",
                "brave",
                "com.brave.Browser",
                "vivaldi",
                "opera",
            ],
        ));
        v
    }

    /// Longueur du plus long préfixe correspondant (sans casse), `None` si aucun.
    pub fn match_length(&self, candidate: &str) -> Option<usize> {
        steno_protocol::bundle_match_length(&self.prefixes, candidate)
    }

    /// App à laquelle appartient `candidate` : celle dont le préfixe correspondant est le plus
    /// long ; à égalité, la première de la liste.
    pub fn best_match<'a>(candidate: &str, apps: &'a [WatchedApp]) -> Option<(&'a WatchedApp, usize)> {
        let mut best: Option<(&WatchedApp, usize)> = None;
        for app in apps {
            if let Some(len) = app.match_length(candidate)
                && len > best.map(|b| b.1).unwrap_or(0)
            {
                best = Some((app, len));
            }
        }
        best
    }

    /// `--apps teams,slack` : apps du catalogue, et identifiants inconnus.
    pub fn from_catalog(argument: &str) -> (Vec<WatchedApp>, Vec<String>) {
        let catalog = Self::catalog();
        let (mut apps, mut unknown) = (vec![], vec![]);
        for id in argument.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match catalog.iter().find(|a| a.id == id) {
                Some(a) if !apps.contains(a) => apps.push(a.clone()),
                Some(_) => {}
                None => unknown.push(id.to_string()),
            }
        }
        (apps, unknown)
    }
}

/// Choix d'un périphérique dans une commande : `None` (= `null`) pour le périphérique par défaut.
pub type DeviceSelection = Option<String>;

pub fn selection_label(s: &DeviceSelection) -> String {
    match s {
        Some(uid) => format!("« {uid} »"),
        None => "périphérique par défaut".into(),
    }
}

// MARK: - Sidecar → cœur

#[derive(Debug, Clone, PartialEq)]
pub enum Outgoing {
    Ready {
        version: String,
        asr: String,
    },
    Permissions(PermissionsSnapshot),
    /// Un appel commence ou se termine dans une app surveillée.
    Call {
        active: bool,
        app: String,
        title: Option<String>,
    },
    Segment(SegmentPayload),
    Level {
        me: f64,
        them: f64,
    },
    Devices(AudioDevices),
    State(CaptureState),
    WakeTest {
        text: String,
    },
    Diarization {
        meeting_id: String,
        turns: Vec<Turn>,
    },
    Calendar {
        events: Vec<CalendarEvent>,
    },
    Retranscription {
        meeting_id: String,
        items: Vec<RetranscribedItem>,
    },
    /// Progress of a `transcribe_file`: `stage` is one of `FILE_STAGES`, seconds of the file.
    FileProgress {
        request_id: String,
        stage: &'static str,
        done: f64,
        total: f64,
    },
    /// A sentence of the file, timed from its start.
    FileSegment {
        request_id: String,
        t0: f64,
        t1: f64,
        text: String,
    },
    FileDone {
        request_id: String,
        duration: f64,
        turns: Vec<Turn>,
    },
    Error {
        code: ErrorCode,
        message: String,
        recoverable: bool,
    },
}

impl Outgoing {
    pub fn to_json(&self) -> Value {
        match self {
            Outgoing::Ready { version, asr } => json!({"type": "ready", "version": version, "asr": asr}),
            Outgoing::Permissions(p) => json!({
                "type": "permissions",
                "microphone": p.microphone,
                "system_audio": p.system_audio,
                "accessibility": p.accessibility,
                "calendar": p.calendar,
            }),
            // Le contrat veut `"title": null` explicite quand le titre est inconnu.
            Outgoing::Call { active, app, title } => json!({"type": "call", "active": active, "app": app, "title": title}),
            Outgoing::Segment(s) => json!({
                "type": "segment",
                "ts": s.ts,
                "t0": round(s.t0, 2),
                "t1": round(s.t1, 2),
                "channel": s.channel,
                "text": s.text,
                "private": s.private,
            }),
            Outgoing::Level { me, them } => json!({"type": "level", "me": round(*me, 1), "them": round(*them, 1)}),
            Outgoing::Devices(list) => json!({"type": "devices", "inputs": list.inputs, "outputs": list.outputs}),
            Outgoing::State(s) => json!({"type": "state", "state": s}),
            Outgoing::WakeTest { text } => json!({"type": "wake_test", "text": text}),
            Outgoing::Diarization { meeting_id, turns } => json!({"type": "diarization", "meeting_id": meeting_id, "turns": turns}),
            Outgoing::Calendar { events } => json!({"type": "calendar", "events": events}),
            Outgoing::Retranscription { meeting_id, items } => {
                json!({"type": "retranscription", "meeting_id": meeting_id, "items": items})
            }
            Outgoing::FileProgress { request_id, stage, done, total } => json!({
                "type": "file_progress",
                "request_id": request_id,
                "stage": stage,
                "done": round(*done, 2),
                "total": round(*total, 2),
            }),
            Outgoing::FileSegment { request_id, t0, t1, text } => {
                json!({"type": "file_segment", "request_id": request_id, "t0": round(*t0, 2), "t1": round(*t1, 2), "text": text})
            }
            Outgoing::FileDone { request_id, duration, turns } => {
                json!({"type": "file_done", "request_id": request_id, "duration": round(*duration, 2), "turns": turns})
            }
            Outgoing::Error { code, message, recoverable } => {
                json!({"type": "error", "code": code, "message": message, "recoverable": recoverable})
            }
        }
    }

    pub fn to_line(&self) -> String {
        let mut s = self.to_json().to_string();
        s.push('\n');
        s
    }
}

// MARK: - Cœur → sidecar

#[derive(Debug, Clone, PartialEq)]
pub struct StartOptions {
    pub vocabulary: Vec<String>,
    pub silence_ms: u32,
    pub keep_audio: bool,
    pub audio_dir: Option<String>,
    /// Apps dont le son est capté (canal `them`) ; vide = toutes les apps surveillées.
    pub apps: Vec<String>,
    /// Micro demandé : `None` = champ absent (le choix mémorisé par `set_input` s'applique) ;
    /// `Some(None)` = `"input_device": null` (micro par défaut).
    pub input_device: Option<DeviceSelection>,
    /// Réunion en présentiel : micro seul (ni capture des apps ni annulation d'écho).
    pub room: bool,
    /// Spoken language of the meeting (ISO code, lowercase; `None`: not sent by the core). Only
    /// the spelled-letters rule reads it (the live Parakeet takes no hint).
    pub language: Option<String>,
}

impl Default for StartOptions {
    fn default() -> Self {
        StartOptions {
            vocabulary: vec![],
            silence_ms: 1000,
            keep_audio: false,
            audio_dir: None,
            apps: vec![],
            input_device: None,
            room: false,
            language: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Watch(Vec<WatchedApp>),
    Start(StartOptions),
    SetInput(DeviceSelection),
    Devices,
    Play { sound: String, device: DeviceSelection },
    Stop,
    Aside(bool),
    Mute(bool),
    Pause,
    Resume,
    WakeTest { seconds: f64 },
    Diarize { meeting_id: String, audio_dir: String, file: String },
    Retranscribe { meeting_id: String, audio_dir: String, language: String, vocabulary: Vec<String>, items: Vec<RetranscribeItem> },
    TranscribeFile(FileRequest),
    CancelFile { request_id: String },
    Permissions,
    CalendarEvents { from: Option<jiff::Timestamp>, to: Option<jiff::Timestamp> },
    RequestPermission(String),
    Shutdown,
}

/// A `transcribe_file` request: `file` and `audio_dir` are absolute paths.
#[derive(Debug, Clone, PartialEq)]
pub struct FileRequest {
    pub request_id: String,
    pub file: String,
    pub audio_dir: String,
    /// ISO code, lowercase.
    pub language: String,
    pub vocabulary: Vec<String>,
    pub diarize: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    InvalidJson,
    MissingCmd,
    UnknownCommand(String),
    InvalidField { command: String, field: String },
}

impl ParseError {
    /// Message en français destiné à l'utilisateur (champ `message` de l'erreur).
    pub fn message(&self) -> String {
        match self {
            ParseError::InvalidJson => "Commande illisible : JSON invalide.".into(),
            ParseError::MissingCmd => "Commande illisible : champ \"cmd\" absent.".into(),
            ParseError::UnknownCommand(c) => format!("Commande inconnue : \"{c}\"."),
            ParseError::InvalidField { command, field } => format!("Commande \"{command}\" : champ \"{field}\" absent ou invalide."),
        }
    }
}

struct Fields<'a> {
    cmd: &'a str,
    obj: &'a Map<String, Value>,
}

impl<'a> Fields<'a> {
    fn bad(&self, field: &str) -> ParseError {
        ParseError::InvalidField { command: self.cmd.into(), field: field.into() }
    }
    fn present(&self, k: &str) -> bool {
        self.obj.contains_key(k)
    }
    /// Champ facultatif : absent ou `null` → None ; mauvais type → erreur.
    fn opt<T>(&self, k: &str, f: impl Fn(&Value) -> Option<T>) -> Result<Option<T>, ParseError> {
        match self.obj.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => f(v).map(Some).ok_or_else(|| self.bad(k)),
        }
    }
    fn string(&self, k: &str) -> Result<Option<String>, ParseError> {
        self.opt(k, |v| v.as_str().map(String::from))
    }
    fn boolean(&self, k: &str) -> Result<Option<bool>, ParseError> {
        self.opt(k, Value::as_bool)
    }
    fn number(&self, k: &str) -> Result<Option<f64>, ParseError> {
        self.opt(k, Value::as_f64)
    }
    fn strings(&self, k: &str) -> Result<Option<Vec<String>>, ParseError> {
        self.opt(k, |v| v.as_array()?.iter().map(|x| x.as_str().map(String::from)).collect())
    }
    /// Champ de périphérique : absent → None ; `null` ou chaîne vide → Some(None) ;
    /// chaîne → Some(Some(uid)) ; autre type → erreur.
    fn selection(&self, k: &str) -> Result<Option<DeviceSelection>, ParseError> {
        match self.obj.get(k) {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(None)),
            Some(Value::String(s)) => {
                let s = s.trim();
                Ok(Some(if s.is_empty() { None } else { Some(s.to_string()) }))
            }
            Some(_) => Err(self.bad(k)),
        }
    }
}

/// Chaînes nettoyées, non vides, sans doublon (ordre conservé).
pub fn unique_trimmed(values: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for v in values {
        let v = v.trim();
        if !v.is_empty() && !out.iter().any(|o| o == v) {
            out.push(v.to_string());
        }
    }
    out
}

pub fn parse(line: &str) -> Result<Command, ParseError> {
    let value: Value = serde_json::from_str(line).map_err(|_malformed| ParseError::InvalidJson)?;
    let obj = value.as_object().ok_or(ParseError::InvalidJson)?;
    let cmd = match obj.get("cmd") {
        None | Some(Value::Null) => return Err(ParseError::MissingCmd),
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err(ParseError::InvalidJson),
    };
    let f = Fields { cmd, obj };
    match cmd {
        "start" => {
            let mut o = StartOptions {
                vocabulary: f
                    .strings("vocabulary")?
                    .unwrap_or_default()
                    .iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect(),
                ..Default::default()
            };
            if let Some(ms) = f.number("silence_ms")?
                && ms.is_finite()
            {
                let ms = ms.round().clamp(f64::from(SILENCE_RANGE.0), f64::from(SILENCE_RANGE.1));
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a whole number within SILENCE_RANGE")]
                let ms = ms as u32;
                o.silence_ms = ms;
            }
            o.keep_audio = f.boolean("keep_audio")?.unwrap_or(false);
            o.audio_dir = f.string("audio_dir")?.filter(|d| !d.is_empty());
            o.apps = unique_trimmed(&f.strings("apps")?.unwrap_or_default());
            o.input_device = f.selection("input_device")?;
            o.room = f.boolean("room")?.unwrap_or(false);
            o.language = f.string("language")?.map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty());
            Ok(Command::Start(o))
        }
        "set_input" => {
            // `device` est obligatoire (null pour le micro par défaut).
            match f.selection("device")? {
                Some(sel) => Ok(Command::SetInput(sel)),
                None => Err(f.bad("device")),
            }
        }
        "devices" => Ok(Command::Devices),
        "play" => {
            let sound = f.string("sound")?.unwrap_or_else(|| "detect".into()).trim().to_string();
            if !SOUNDS.contains(&sound.as_str()) {
                return Err(f.bad("sound"));
            }
            Ok(Command::Play { sound, device: f.selection("device")?.flatten() })
        }
        "watch" => {
            let entries = match obj.get("apps") {
                Some(Value::Array(a)) => a,
                _ => return Err(f.bad("apps")),
            };
            let mut apps: Vec<WatchedApp> = vec![];
            for e in entries {
                let Some(e) = e.as_object() else { return Err(f.bad("apps")) };
                let id = match e.get("id") {
                    None | Some(Value::Null) => continue,
                    Some(Value::String(s)) => s.trim().to_string(),
                    Some(_) => return Err(f.bad("apps")),
                };
                if id.is_empty() || apps.iter().any(|a| a.id == id) {
                    continue;
                }
                let bundles: Vec<String> = match e.get("bundles") {
                    None | Some(Value::Null) => vec![],
                    Some(Value::Array(b)) => {
                        let mut v = vec![];
                        for x in b {
                            v.push(x.as_str().ok_or_else(|| f.bad("apps"))?.to_string());
                        }
                        v
                    }
                    Some(_) => return Err(f.bad("apps")),
                };
                let prefixes = unique_trimmed(&bundles);
                if prefixes.is_empty() {
                    continue;
                }
                let name = e.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("");
                apps.push(WatchedApp { name: if name.is_empty() { id.clone() } else { name.to_string() }, id, prefixes });
            }
            Ok(Command::Watch(apps))
        }
        "stop" => Ok(Command::Stop),
        "aside" | "mute" => {
            let on = f.boolean("on")?.ok_or_else(|| f.bad("on"))?;
            Ok(if cmd == "aside" { Command::Aside(on) } else { Command::Mute(on) })
        }
        "pause" => Ok(Command::Pause),
        "resume" => Ok(Command::Resume),
        "wake_test" => {
            let mut s = f.number("seconds")?.unwrap_or(8.0);
            if !s.is_finite() {
                s = 8.0;
            }
            let (min, max) = WAKE_TEST_SECONDS;
            Ok(Command::WakeTest { seconds: s.clamp(f64::from(min), f64::from(max)) })
        }
        "diarize" => {
            let meeting_id = f.string("meeting_id")?.filter(|s| !s.is_empty()).ok_or_else(|| f.bad("meeting_id"))?;
            let audio_dir = f.string("audio_dir")?.filter(|s| !s.is_empty()).ok_or_else(|| f.bad("audio_dir"))?;
            let file = f.string("file")?.unwrap_or_else(|| "them.wav".into());
            if !AUDIO_FILES.contains(&file.as_str()) {
                return Err(f.bad("file"));
            }
            Ok(Command::Diarize { meeting_id, audio_dir, file })
        }
        "retranscribe" => {
            let meeting_id = f.string("meeting_id")?.filter(|s| !s.is_empty()).ok_or_else(|| f.bad("meeting_id"))?;
            let audio_dir = f.string("audio_dir")?.filter(|s| !s.is_empty()).ok_or_else(|| f.bad("audio_dir"))?;
            let language = f.string("language")?.filter(|s| !s.is_empty()).ok_or_else(|| f.bad("language"))?;
            let vocabulary = f.strings("vocabulary")?.unwrap_or_default();
            let items: Vec<RetranscribeItem> = match obj.get("items") {
                None | Some(Value::Null) => vec![],
                Some(v) => serde_json::from_value(v.clone()).map_err(|_malformed| f.bad("items"))?,
            };
            if !items.iter().all(|i| AUDIO_FILES.contains(&i.file.as_str())) {
                return Err(f.bad("items"));
            }
            Ok(Command::Retranscribe { meeting_id, audio_dir, language, vocabulary, items })
        }
        "transcribe_file" => {
            let request_id = f.string("request_id")?.filter(|s| !s.trim().is_empty()).ok_or_else(|| f.bad("request_id"))?;
            let absolute = |k: &str| f.string(k)?.filter(|s| s.starts_with('/')).ok_or_else(|| f.bad(k));
            let file = absolute("file")?;
            let audio_dir = absolute("audio_dir")?;
            let language =
                f.string("language")?.map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()).ok_or_else(|| f.bad("language"))?;
            let vocabulary = unique_trimmed(&f.strings("vocabulary")?.unwrap_or_default());
            let diarize = f.boolean("diarize")?.unwrap_or(false);
            Ok(Command::TranscribeFile(FileRequest { request_id, file, audio_dir, language, vocabulary, diarize }))
        }
        "cancel_file" => {
            let request_id = f.string("request_id")?.filter(|s| !s.trim().is_empty()).ok_or_else(|| f.bad("request_id"))?;
            Ok(Command::CancelFile { request_id })
        }
        "permissions" => Ok(Command::Permissions),
        "calendar_events" => {
            let parse_date = |k: &str| -> Result<Option<jiff::Timestamp>, ParseError> {
                match f.string(k)? {
                    None => Ok(None),
                    Some(s) => steno_protocol::parse_rfc3339(&s).map(|t| Some(t.timestamp())).ok_or_else(|| f.bad(k)),
                }
            };
            Ok(Command::CalendarEvents { from: parse_date("from")?, to: parse_date("to")? })
        }
        "request_permission" => {
            let kind = f.string("kind")?.filter(|k| PERMISSION_KINDS.contains(&k.as_str())).ok_or_else(|| f.bad("kind"))?;
            Ok(Command::RequestPermission(kind))
        }
        "shutdown" => Ok(Command::Shutdown),
        other => {
            let _ = f.present("cmd");
            Err(ParseError::UnknownCommand(other.into()))
        }
    }
}

#[cfg(test)]
mod round_trip;

#[cfg(test)]
mod tests {
    use super::*;
    use steno_protocol::AudioDevice;

    #[test]
    fn messages_sortants_au_format_du_contrat() {
        let s = Outgoing::Segment(SegmentPayload {
            ts: "2026-11-26T10:41:12+01:00".into(),
            t0: 668.234,
            t1: 672.9,
            channel: Channel::Me,
            text: "Sténo".into(),
            private: false,
        });
        let v = s.to_json();
        assert_eq!(v["type"], "segment");
        assert_eq!(v["t0"], 668.23);
        assert_eq!(v["channel"], "me");
        assert_eq!(v["private"], false);
        let c = Outgoing::Call { active: true, app: "slack".into(), title: None }.to_json();
        assert!(c.as_object().unwrap().contains_key("title"));
        assert!(c["title"].is_null());
        let l = Outgoing::Level { me: f64::NEG_INFINITY, them: -24.14 }.to_json();
        assert_eq!(l["me"], 0.0);
        assert_eq!(l["them"], -24.1);
        let e = Outgoing::Error { code: ErrorCode::TapFailed, message: "x".into(), recoverable: true }.to_json();
        assert_eq!(e["code"], "tap_failed");
        let d = Outgoing::Devices(AudioDevices {
            inputs: vec![AudioDevice { id: "a".into(), name: "A".into(), default: true, transport: "usb".into() }],
            outputs: vec![],
        })
        .to_json();
        assert_eq!(d["inputs"][0]["default"], true);
        let line = Outgoing::State(CaptureState::Listening).to_line();
        assert!(line.ends_with('\n') && !line.trim_end().contains('\n'));
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), json!({"type": "state", "state": "listening"}));
    }

    #[test]
    fn start_complet_et_bornes() {
        let c = parse(r#"{"cmd":"start","vocabulary":[" Sténo ",""],"silence_ms":50,"keep_audio":true,"audio_dir":"/tmp/x","apps":["slack","slack"," "],"input_device":null,"room":true,"inconnu":1}"#).unwrap();
        let Command::Start(o) = c else { panic!() };
        assert_eq!(o.vocabulary, vec!["Sténo"]);
        assert_eq!(o.silence_ms, 300);
        assert!(o.keep_audio && o.room);
        assert_eq!(o.apps, vec!["slack"]);
        assert_eq!(o.input_device, Some(None));
        let Command::Start(o) = parse(r#"{"cmd":"start"}"#).unwrap() else { panic!() };
        assert_eq!(o.input_device, None);
        assert_eq!(o.silence_ms, 1000);
        let Command::Start(o) = parse(r#"{"cmd":"start","input_device":"alsa_input.usb"}"#).unwrap() else { panic!() };
        assert_eq!(o.input_device, Some(Some("alsa_input.usb".into())));
        // `language` is kept for the spelled-letters rule; empty means not sent.
        let Command::Start(o) = parse(r#"{"cmd":"start","language":" PT "}"#).unwrap() else { panic!() };
        assert_eq!(o.language.as_deref(), Some("pt"));
        assert_eq!(parse(r#"{"cmd":"start","language":""}"#).unwrap(), Command::Start(StartOptions::default()));
    }

    #[test]
    fn erreurs_de_commande() {
        assert_eq!(parse("pas du json"), Err(ParseError::InvalidJson));
        assert_eq!(parse(r#"{"x":1}"#), Err(ParseError::MissingCmd));
        assert_eq!(parse(r#"{"cmd":"vole"}"#), Err(ParseError::UnknownCommand("vole".into())));
        assert_eq!(parse(r#"{"cmd":"aside","on":"oui"}"#).unwrap_err().message(), "Commande \"aside\" : champ \"on\" absent ou invalide.");
        assert!(parse(r#"{"cmd":"set_input"}"#).is_err());
        assert_eq!(parse(r#"{"cmd":"set_input","device":null}"#), Ok(Command::SetInput(None)));
        assert!(parse(r#"{"cmd":"play","sound":"boum"}"#).is_err());
        assert_eq!(parse(r#"{"cmd":"play"}"#), Ok(Command::Play { sound: "detect".into(), device: None }));
        assert!(parse(r#"{"cmd":"diarize","meeting_id":"m","audio_dir":"/a","file":"x.wav"}"#).is_err());
        assert!(parse(r#"{"cmd":"request_permission","kind":"camera"}"#).is_err());
        assert!(parse(r#"{"cmd":"calendar_events","from":"hier"}"#).is_err());
        assert!(matches!(
            parse(r#"{"cmd":"calendar_events","from":"2026-11-27T08:00:00+01:00"}"#),
            Ok(Command::CalendarEvents { from: Some(_), to: None })
        ));
        assert_eq!(parse(r#"{"cmd":"wake_test","seconds":90}"#), Ok(Command::WakeTest { seconds: 30.0 }));
    }

    #[test]
    fn calendar_events_bounds_are_rfc_3339() {
        let at = |s: &str| Some(s.parse::<jiff::Timestamp>().unwrap());
        assert_eq!(
            parse(r#"{"cmd":"calendar_events","from":"2026-11-26T00:00:00+01:00","to":"2026-11-26T00:00:00Z"}"#),
            Ok(Command::CalendarEvents { from: at("2026-11-25T23:00:00Z"), to: at("2026-11-26T00:00:00Z") })
        );
        assert_eq!(
            parse(r#"{"cmd":"calendar_events","from":"2026-11-26T00:00:00.250-00:00"}"#),
            Ok(Command::CalendarEvents { from: at("2026-11-26T00:00:00.25Z"), to: None })
        );
        for bad in ["pas-une-date", "2026-11-26", "2026-11-26T10:00:00", "2026-11-26T10:00:00+01:00[Europe/Paris]", "20261126T100000Z"] {
            let line = format!(r#"{{"cmd":"calendar_events","from":"{bad}"}}"#);
            let expected = ParseError::InvalidField { command: "calendar_events".into(), field: "from".into() };
            assert_eq!(parse(&line), Err(expected), "{bad}");
        }
    }

    #[test]
    fn watch_filtre_les_entrees() {
        let Command::Watch(apps) = parse(r#"{"cmd":"watch","apps":[{"id":"teams","name":"Microsoft Teams","bundles":["teams-for-linux"]},{"id":"teams","bundles":["x"]},{"id":"vide","bundles":[]},{"bundles":["y"]},{"id":"slack","bundles":["slack"," slack "]}]}"#).unwrap() else { panic!() };
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[1].name, "slack");
        assert_eq!(apps[1].prefixes, vec!["slack"]);
        assert!(parse(r#"{"cmd":"watch"}"#).is_err());
    }

    #[test]
    fn retranscribe_items() {
        let c = parse(r#"{"cmd":"retranscribe","meeting_id":"m","audio_dir":"/a","language":"fr","vocabulary":["Atlas"],"items":[{"id":42,"file":"them.wav","t0":12.0,"t1":18.5}]}"#).unwrap();
        let Command::Retranscribe { items, .. } = c else { panic!() };
        assert_eq!(items[0].id, 42);
        assert!(parse(r#"{"cmd":"retranscribe","meeting_id":"m","audio_dir":"/a","language":"fr","items":[{"id":1,"file":"autre.wav","t0":0,"t1":1}]}"#).is_err());
    }

    #[test]
    fn correspondance_des_apps() {
        let apps = WatchedApp::linux_catalog();
        assert_eq!(WatchedApp::best_match("teams-for-linux", &apps).unwrap().0.id, "teams");
        assert_eq!(WatchedApp::best_match("ZoomWebviewHost", &apps).unwrap().0.id, "zoom");
        assert_eq!(WatchedApp::best_match("com.slack.Slack", &apps).unwrap().0.id, "slack");
        assert!(WatchedApp::best_match("pipewire", &apps).is_none());
        let (a, u) = WatchedApp::from_catalog("teams,slack,inconnue");
        assert_eq!(a.len(), 2);
        assert_eq!(u, vec!["inconnue"]);
    }

    /// The core's own commands (`fixtures/protocol/commands.jsonl`, written from its
    /// `SidecarCommand` type) are all understood by the Rust sidecars (Linux and Windows).
    #[test]
    fn every_command_of_the_golden_file_parses() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/protocol/commands.jsonl");
        let text = std::fs::read_to_string(&path).unwrap();
        let mut count = 0;
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            if let Err(e) = parse(line) {
                panic!("{line}: {}", e.message());
            }
            count += 1;
        }
        assert!(count >= 19, "{count} commands");
    }

    #[test]
    fn windows_executables_match_their_app_and_only_it() {
        let apps = WatchedApp::windows_catalog();
        let id = |exe: &str| WatchedApp::best_match(exe, &apps).map(|(a, _)| a.id.clone());
        for (exe, app) in [
            ("ms-teams.exe", "teams"),
            ("ms-teams_modulehost.exe", "teams"),
            ("Teams.exe", "teams"),
            ("Zoom.exe", "zoom"),
            ("slack.exe", "slack"),
            ("CiscoCollabHost.exe", "webex"),
            ("Discord.exe", "discord"),
            ("msedge.exe", "meet"),
            ("chrome.exe", "meet"),
        ] {
            assert_eq!(id(exe).as_deref(), Some(app), "{exe}");
        }
        // Teams' and other apps' embedded browser is not a browser call.
        for exe in ["msedgewebview2.exe", "TeamsSetup.exe", "audiodg.exe", "explorer.exe", "ZoomIt.exe"] {
            assert_eq!(id(exe), None, "{exe}");
        }
        assert_eq!(WatchedApp::windows_defaults().len(), 1);
        let ids: Vec<String> = apps.iter().map(|a| a.id.clone()).collect();
        let linux: Vec<String> = WatchedApp::linux_catalog().iter().map(|a| a.id.clone()).collect();
        assert_eq!(ids, linux, "the same app ids on every system");
    }
}
