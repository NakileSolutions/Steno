//! Événements émis par le cœur (l'app les relaie à la WebView et aux notifications).

use crate::model::{Request, Segment};
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Levels {
    pub me: f64,
    pub them: f64,
}

/// Appel en cours dans une app de visio surveillée (le plus récent s'il y en a plusieurs).
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct CallState {
    pub active: bool,
    pub app: Option<String>,
    pub app_name: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveState {
    pub state: String,
    pub meeting: Option<crate::model::Meeting>,
    pub levels: Levels,
    pub aside: bool,
    /// Micro coupé dans Sténo : vos paroles ne sont pas transcrites.
    pub mic_muted: bool,
    pub sidecar: String,
    pub last_error: Option<String>,
    pub pending_requests: i64,
    /// Appel détecté (l'écoute ne démarre jamais toute seule).
    pub call: CallState,
    /// The meeting being listened to keeps its audio once it ends (D-004): shown while on.
    pub keep_audio: bool,
}

impl Default for LiveState {
    fn default() -> Self {
        LiveState {
            state: "idle".into(),
            meeting: None,
            levels: Levels { me: -90.0, them: -90.0 },
            aside: false,
            mic_muted: false,
            sidecar: "stopped".into(),
            last_error: None,
            pending_requests: 0,
            call: CallState::default(),
            keep_audio: false,
        }
    }
}

/// Payload of `steno://navigate`, sent by the desktop app to a window already open.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Navigate {
    pub route: String,
}

/// Size of a camera notch, in logical points.
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Notch {
    pub width: f64,
    pub height: f64,
}

/// Payload of `steno://island`, sent by the macOS app to its island window.
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct IslandState {
    pub expanded: bool,
    /// The camera notch the island merges with.
    pub notch: Option<Notch>,
}

#[derive(Debug, Clone)]
pub enum CoreEvent {
    Live(LiveState),
    Segment(Segment),
    /// Phrase retirée de la transcription (jamais dite).
    SegmentDeleted {
        meeting_id: String,
        id: i64,
    },
    Request(Request),
    Report {
        meeting_id: String,
        version: i64,
    },
    MeetingsChanged,
    /// The user stopped listening and the window offering context and the summary is to be shown:
    /// the app brings the main window forward, which takes the request (`take_stop_prompt`).
    StopPrompt,
    /// Notification système à afficher (titre, corps, route à ouvrir au clic).
    Notify {
        title: String,
        body: String,
        route: Option<String>,
    },
    /// Une commande vocale vient d'être détectée. `played` : le sidecar a déjà joué le signal
    /// (sinon l'app peut le jouer elle-même).
    CommandDetected {
        played: bool,
    },
    /// État des mises à jour (nouvelle version, installation en cours ou terminée).
    Update(crate::updates::UpdateStatus),
    /// Settings saved: the other windows (menu bar panel) and the native menu follow the
    /// language, wake word and shortcuts.
    SettingsChanged(Box<crate::settings::Settings>),
    /// Download of the local summary model: progress, check, end.
    LocalModel(crate::local_model::Download),
    /// Recording import: progress, then its end (`crate::recording_import`).
    RecordingImport(crate::recording_import::RecordingImport),
    /// A note of the meeting was added or deleted elsewhere than in the notepad showing it (voice,
    /// "mark this moment" shortcut, island, another window): the notepad reads them again.
    Notes {
        meeting_id: String,
    },
}

impl CoreEvent {
    /// Nom et charge de l'événement envoyé à l'interface (docs/contracts.md §5), ou `None`
    /// pour les événements internes (notifications système, retour sonore).
    pub fn to_wire(&self) -> Option<(&'static str, serde_json::Value)> {
        Some(match self {
            CoreEvent::Live(st) => ("steno://live", serde_json::to_value(st).ok()?),
            CoreEvent::Segment(s) => ("steno://segment", serde_json::to_value(s).ok()?),
            CoreEvent::SegmentDeleted { meeting_id, id } => {
                ("steno://segment_deleted", serde_json::json!({ "meeting_id": meeting_id, "id": id }))
            }
            CoreEvent::Request(r) => ("steno://request", serde_json::to_value(r).ok()?),
            CoreEvent::Report { meeting_id, version } => {
                ("steno://report", serde_json::json!({ "meeting_id": meeting_id, "version": version }))
            }
            CoreEvent::MeetingsChanged => ("steno://meetings", serde_json::Value::Null),
            CoreEvent::StopPrompt => ("steno://stop-prompt", serde_json::Value::Null),
            CoreEvent::Update(u) => ("steno://update", serde_json::to_value(u).ok()?),
            CoreEvent::SettingsChanged(s) => ("steno://settings", serde_json::to_value(s).ok()?),
            CoreEvent::LocalModel(d) => ("steno://local-model", serde_json::to_value(d).ok()?),
            CoreEvent::RecordingImport(r) => ("steno://recording-import", serde_json::to_value(r).ok()?),
            CoreEvent::Notes { meeting_id } => ("steno://notes", serde_json::json!({ "meeting_id": meeting_id })),
            CoreEvent::Notify { .. } | CoreEvent::CommandDetected { .. } => return None,
        })
    }
}
