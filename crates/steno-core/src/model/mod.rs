//! Types de données partagés (base, app, CLI). Voir docs/contracts.md §5.

mod domain;

pub use domain::{CheckStatus, CorrelationMode, JobKind, RequestScope};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Quick,
    Search,
    Summary,
}

impl Intent {
    /// The intent is answered by the agent (the others are handled by Sténo itself).
    pub(crate) fn needs_agent(self) -> bool {
        matches!(self, Intent::Search | Intent::Check | Intent::Recap | Intent::History)
    }
}

impl Tier {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Tier::Quick => "quick",
            Tier::Search => "search",
            Tier::Summary => "summary",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Intent {
    Search,
    Check,
    Note,
    Recap,
    Cancel,
    /// Arrêter l'écoute (« Sténo, arrête l'écoute »).
    Stop,
    /// Question sur l'historique des réunions (écran Recherche, `steno ask`).
    History,
}

impl Intent {
    pub fn as_str(&self) -> &'static str {
        match self {
            Intent::Search => "search",
            Intent::Check => "check",
            Intent::Note => "note",
            Intent::Recap => "recap",
            Intent::Cancel => "cancel",
            Intent::Stop => "stop",
            Intent::History => "history",
        }
    }
    pub(crate) fn parse(s: &str) -> Option<Intent> {
        Some(match s {
            "search" => Intent::Search,
            "check" => Intent::Check,
            "note" => Intent::Note,
            "recap" => Intent::Recap,
            "cancel" => Intent::Cancel,
            "stop" => Intent::Stop,
            "history" => Intent::History,
            _ => return None,
        })
    }
    /// Niveau de modèle utilisé pour cette intention.
    pub(crate) fn tier(&self) -> Tier {
        match self {
            Intent::Search | Intent::Check | Intent::History => Tier::Search,
            Intent::Note | Intent::Recap | Intent::Cancel | Intent::Stop => Tier::Quick,
        }
    }
}

/// Answer of `test_agent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestAgentResult {
    pub ok: bool,
    pub message: String,
    pub duration_ms: u128,
}

/// Answer of `wake_detect`: the voice command a sentence holds, if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WakeDetect {
    pub detected: bool,
    pub intent: Option<Intent>,
    pub query: Option<String>,
}

impl WakeDetect {
    #[must_use]
    pub fn new(command: Option<(Intent, String)>) -> Self {
        let (intent, query) = command.unzip();
        WakeDetect { detected: intent.is_some(), intent, query }
    }
}

/// Answer of `wake_test_record`: what was heard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WakeText {
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Meeting {
    pub id: String,
    pub title: Option<String>,
    pub title_source: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub status: String,
    pub confidential: bool,
    pub agent_provider: Option<String>,
    pub agent_session_id: Option<String>,
    pub correlation: Option<CorrelationMode>,
    /// App de visio de l'appel (teams, slack…), `room` pour une réunion en présentiel,
    /// `None` si l'écoute a démarré sans appel.
    #[serde(default)]
    pub call_app: Option<String>,
    /// Project the meeting belongs to (at most one), `None` without a project.
    #[serde(default)]
    pub project_id: Option<i64>,
}

/// `call_app` d'une réunion en présentiel : seul le micro du Mac est écouté.
pub(crate) const ROOM: &str = "room";

impl Meeting {
    /// Réunion en présentiel : toutes les voix passent par le micro (pas de son d'app).
    pub(crate) fn in_person(&self) -> bool {
        self.call_app.as_deref() == Some(ROOM)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingSummary {
    #[serde(flatten)]
    pub meeting: Meeting,
    pub correlated: bool,
    pub open_actions: i64,
    pub segment_count: i64,
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Segment {
    pub id: i64,
    pub meeting_id: String,
    pub seq: i64,
    pub ts: String,
    pub t0: Option<f64>,
    pub t1: Option<f64>,
    pub channel: String,
    pub speaker: String,
    pub text: String,
    pub private: bool,
    pub is_echo: bool,
    pub request_id: Option<String>,
}

/// Kept audio of a meeting (D-004), as the interface shows it. Never part of an export, a `.steno`
/// file or the MCP server: only the interface plays it, through its own stream.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MeetingAudio {
    pub meeting_id: String,
    /// `off` (not kept), `on` (kept once the meeting ends: being recorded or encoded), `kept`
    /// (playable), `failed` (could not be kept: `error`).
    pub state: String,
    /// Size of the file on disk, in bytes (0 until it is kept).
    pub bytes: u64,
    /// Length of the kept audio, in seconds, asides cut.
    pub duration_s: f64,
    /// Media type of the file (`audio/mp4` on macOS, `audio/ogg` on Linux), once kept.
    pub mime: Option<String>,
    /// Spans of the recording, on the sentences' clock (seconds), cut from the file (asides):
    /// a sentence at `t` plays at `t` minus the cut time before it.
    pub cuts: Vec<[f64; 2]>,
    pub error: Option<String>,
    /// Sentences the kept audio has nothing for (ids): those a merge added from a received `.steno`
    /// file. Never played: the meeting's audio at their time is someone else's speech.
    #[serde(default)]
    pub no_audio: Vec<i64>,
}

impl MeetingAudio {
    /// Keeping is off for the meeting.
    pub fn off(meeting_id: &str) -> Self {
        MeetingAudio {
            meeting_id: meeting_id.into(),
            state: "off".into(),
            bytes: 0,
            duration_s: 0.0,
            mime: None,
            cuts: vec![],
            error: None,
            no_audio: vec![],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Speaker {
    pub label: String,
    pub display_name: Option<String>,
}

/// A line of the user's notepad (`notes`, issue #944): typed or dictated, while listening or after.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    pub id: i64,
    pub meeting_id: String,
    /// When the note was started (RFC 3339).
    pub ts: String,
    /// Markdown kept as typed: a `#` heading or a `-` list item keeps the user's outline.
    pub text: String,
    /// `user` (typed), `voice` (dictated to Sténo), `shared` (from a `.steno` file).
    pub source: String,
    /// Seconds on the transcript's timeline (the base of `Segment::t0`) when the note was started
    /// while listening; `None` for a note added after the meeting. With `meeting_id`, it addresses
    /// the moment: the sentences around it are read again from the transcript at that time, so the
    /// link survives re-transcription.
    #[serde(default)]
    pub at_s: Option<f64>,
    /// [`NOTE_TEXT`] or [`NOTE_MARK`].
    #[serde(default = "note_kind_text")]
    pub kind: String,
    /// Typed during an aside: shown to the user only, never in the summary, the exports, a shared
    /// file, the MCP server or what the agent reads.
    #[serde(default)]
    pub private: bool,
}

/// A passage of a meeting's transcript the user saved (issue #947): it points at its sentences,
/// whose text and speaker names are read as they are now (a retranscription or a renamed speaker
/// shows in it). Never an aside sentence or an echo; never of a confidential meeting.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Extract {
    pub id: i64,
    pub meeting_id: String,
    /// The meeting's title (`None`: untitled).
    pub meeting_title: Option<String>,
    /// The meeting's start (RFC 3339, local time).
    pub meeting_started_at: String,
    pub project_id: Option<i64>,
    /// Start and end of the passage on the transcript's timeline (the base of `Segment::t0`);
    /// `None` when its sentences have no time.
    pub t0: Option<f64>,
    pub t1: Option<f64>,
    /// The user's one-line title or comment (`None`: none).
    pub title: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Its sentences in the transcript's order, asides and echoes never among them. Empty when the
    /// passage is no longer in the transcript (deleted sentences, transcript purged).
    pub sentences: Vec<ExtractSentence>,
}

/// A sentence of an [`Extract`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtractSentence {
    pub segment_id: i64,
    pub ts: String,
    pub t0: Option<f64>,
    pub t1: Option<f64>,
    /// The speaker's label (`Moi`, `Eux-2`…).
    pub speaker: String,
    /// The name the user gave that speaker, if any.
    pub display_name: Option<String>,
    pub text: String,
}

/// `Note::kind` of a line of text.
pub const NOTE_TEXT: &str = "text";
/// `Note::kind` of a "mark this moment" line: `at_s` is the point, the text an optional label.
pub const NOTE_MARK: &str = "mark";

fn note_kind_text() -> String {
    NOTE_TEXT.into()
}

impl Note {
    /// A "mark this moment" line.
    pub fn is_mark(&self) -> bool {
        self.kind == NOTE_MARK
    }

    /// Its time on the transcript as the transcript shows it (`12:34`, `1:02:03`), if it has one.
    pub fn at_clock(&self) -> Option<String> {
        self.at_s.map(|t| crate::prompts::clock(Some(t)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    pub meeting_id: Option<String>,
    pub created_at: String,
    pub origin: String,
    pub intent: String,
    pub query: String,
    pub context_seconds: Option<i64>,
    pub tier: String,
    pub status: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error: Option<String>,
    pub summary: Option<String>,
    pub answer_md: Option<String>,
    pub tools_used: Vec<String>,
    /// Question about this project's meetings only (`ask_history` with `projectId`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub meeting_id: String,
    pub markdown: String,
    pub generated_at: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub correlated: bool,
    pub version: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportVersion {
    pub version: i64,
    pub generated_at: String,
    pub correlated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReportRef {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub kind: String,
    #[serde(rename = "ref", default)]
    pub reference: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Decision {
    pub id: i64,
    pub meeting_id: String,
    pub text: String,
    pub created_at: String,
    /// Meeting of the project whose decision replaced this one; `None` while it stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_in: Option<String>,
    /// Text of the decision that replaced it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
    /// Title of its meeting, given by `list_decisions` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Action {
    pub id: i64,
    pub meeting_id: String,
    pub owner: Option<String>,
    pub text: String,
    pub due: Option<String>,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meeting_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meeting_started_at: Option<String>,
    /// Name given to the owner's speaker label in its meeting (« Eux-2 » → « Sacha »), when there
    /// is one: listed actions only, the meeting's own page has its speakers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_display_name: Option<String>,
    /// Last agent check of the action, a suggestion the user confirms (`check_project_actions`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<ActionCheck>,
}

/// Action about to be saved with its meeting's summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewAction {
    pub owner: Option<String>,
    pub text: String,
    pub due: Option<String>,
}

/// Earlier decision that a meeting replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplacedDecision {
    pub id: i64,
    /// Text of the new decision.
    pub by: String,
}

/// What the agent found about an open action in the project's readable sources.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActionCheck {
    pub status: CheckStatus,
    pub evidence: String,
    pub url: Option<String>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Draft {
    pub id: i64,
    pub kind: String,
    pub target: Option<String>,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingDetail {
    pub meeting: Meeting,
    pub speakers: Vec<Speaker>,
    pub notes: Vec<Note>,
    pub requests: Vec<Request>,
    pub report: Option<Report>,
    pub report_versions: Vec<ReportVersion>,
    pub refs: Vec<ReportRef>,
    pub decisions: Vec<Decision>,
    pub actions: Vec<Action>,
    pub drafts: Vec<Draft>,
    /// Where the meeting came from when it was imported from a `.steno` file; absent for the
    /// user's own meetings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<MeetingImport>,
}

/// An imported meeting's origin (`.steno` file, see `crate::share`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MeetingImport {
    /// Name of the person who shared it, when the file gives one.
    pub from: Option<String>,
    /// When it was imported (first time).
    pub imported_at: String,
    /// When the file it was last imported or updated from was written (RFC 3339, UTC).
    pub exported_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub meeting_id: String,
    pub title: Option<String>,
    pub started_at: String,
    pub kind: String,
    pub snippet: String,
    pub ts: Option<String>,
    /// The sentence a `segment` hit comes from (the transcript opens at it), or an `extract` hit's
    /// first sentence; `None` for a report.
    #[serde(default)]
    pub segment_id: Option<i64>,
    /// The extract an `extract` hit is; `None` for the other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Repo {
    pub id: i64,
    pub label: String,
    pub path: String,
    pub use_live: bool,
    pub use_correlation: bool,
    pub exclude_globs: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Connector {
    pub id: i64,
    pub provider: String,
    pub name: String,
    pub status: String,
    pub detected_at: String,
    pub use_live: bool,
    pub use_correlation: bool,
    pub write_blockable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: JobKind,
    pub meeting_id: Option<String>,
    pub payload: serde_json::Value,
    pub status: String,
    pub attempts: i64,
    pub created_at: String,
    pub error: Option<String>,
    /// Earliest start (UTC, RFC 3339): a summary's context delay, an agent's quota, a deferral.
    pub not_before: Option<String>,
    /// Claim this run of the job was started under (`Db::claim_job`).
    #[serde(skip)]
    pub claim: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingFilter {
    pub query: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub correlated: Option<bool>,
    pub open_actions: Option<bool>,
    /// `false`: leaves out the planned meetings (status `planned`, `started_at` = the time
    /// they are planned for); `true`: only them.
    pub planned: Option<bool>,
    /// Meetings of this project only.
    pub project_id: Option<i64>,
    /// Meetings without a project only (ignored with `project_id`).
    pub no_project: Option<bool>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionFilter {
    pub status: Option<String>,
    pub owner: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    /// Actions of this project's meetings only.
    pub project_id: Option<i64>,
}

/// Project: meetings grouped by hand, with a base context reused for each of them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Project {
    pub id: i64,
    pub name: String,
    /// Base context (free text), sent with each meeting of the project.
    pub context: String,
    /// Report format of the project's meetings (`None` = the settings' default).
    pub template: Option<String>,
    pub archived: bool,
    pub created_at: String,
    pub updated_at: Option<String>,
    /// Spoken language of the project's meetings (ISO 639-1), `None` = the settings'.
    #[serde(default)]
    pub language: Option<String>,
    /// Readable repositories (ids), among those checked in Settings; `None` = all of them.
    #[serde(default)]
    pub repo_ids: Option<Vec<i64>>,
    /// Connectors (names), among those checked in Settings; `None` = all of them.
    #[serde(default)]
    pub connectors: Option<Vec<String>>,
    /// Correlation of the project's meetings, `None` = the meeting's.
    #[serde(default)]
    pub correlation: Option<CorrelationMode>,
    /// Confidential project: its meetings are confidential (no AI call).
    #[serde(default)]
    pub confidential: bool,
    /// Transcript retention (days) of the project's meetings, never longer than the settings'.
    #[serde(default)]
    pub retention_days: Option<i64>,
    /// Agent, model and reasoning effort per use for the project's meetings; empty fields =
    /// the settings'.
    #[serde(default)]
    pub agent: Option<crate::settings::TierChoices>,
}

/// Settings of a project that narrow the global ones (`set_project_settings`). Read from a request,
/// every field but `agent` must be there (`null` when it sets nothing) and no other one may be: a
/// field left out or misspelt would mean "everything the settings allow".
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectSettings {
    #[serde(deserialize_with = "present")]
    pub repo_ids: Option<Vec<i64>>,
    #[serde(deserialize_with = "present")]
    pub connectors: Option<Vec<String>>,
    #[serde(deserialize_with = "present")]
    pub correlation: Option<CorrelationMode>,
    pub confidential: bool,
    #[serde(deserialize_with = "present")]
    pub retention_days: Option<i64>,
    #[serde(default, deserialize_with = "strict_agent")]
    pub agent: Option<crate::settings::TierChoices>,
}

/// A project's template: what a project means, never what belongs to one computer or one person
/// (repositories, connectors, documents, meetings, dates). Written by `export_project` (TOML) and in
/// the `project.json` of a `.steno` project file (JSON); read from either, its fields are narrowed
/// before use (`import_project`), never trusted as they are.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProjectTemplate {
    pub name: String,
    pub context: String,
    pub template: Option<String>,
    pub language: Option<String>,
    /// Text of the file, which may come from another version: one that names no mode is dropped.
    pub correlation: Option<String>,
    pub confidential: bool,
    pub retention_days: Option<i64>,
    pub agent: Option<crate::settings::TierChoices>,
}

/// A field that may be `null` but not left out.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::deserialize(d)
}

/// The agent choices of a request, without unknown or missing fields: the settings' own type reads
/// older and newer files, and lets both through.
fn strict_agent<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<crate::settings::TierChoices>, D::Error> {
    use crate::settings::{TierChoice, TierChoices};
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Choice {
        agent: String,
        model: String,
        effort: String,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Choices {
        search: Choice,
        summary: Choice,
        quick: Choice,
    }
    let choice = |c: Choice| TierChoice { agent: c.agent, model: c.model, effort: c.effort };
    Ok(Option::<Choices>::deserialize(d)?.map(|c| TierChoices {
        search: choice(c.search),
        summary: choice(c.summary),
        quick: choice(c.quick),
    }))
}

/// A project in the list, with its counters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSummary {
    #[serde(flatten)]
    pub project: Project,
    /// Meetings that took place (planned ones excluded).
    pub meeting_count: i64,
    pub open_actions: i64,
    /// Start of the latest meeting that took place.
    pub last_meeting_at: Option<String>,
    /// Next planned meeting.
    pub next_meeting_at: Option<String>,
}

/// Document of a project's base context (without its text).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectFile {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    /// `pdf | tableur | csv | document | texte`.
    pub kind: String,
    /// Size of the original file (bytes).
    pub size: i64,
    /// Length of the extracted text (characters).
    pub chars: i64,
    pub truncated: bool,
    pub added_at: String,
}

/// A project with its documents and the size of its base context.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDetail {
    #[serde(flatten)]
    pub project: Project,
    pub files: Vec<ProjectFile>,
    /// Characters of the documents' text.
    pub doc_chars: i64,
    /// Characters of documents sent with each report: beyond, the last documents are left out.
    pub doc_limit: i64,
    /// Where the project stands, written by the agent (`refresh_project_status`); `None` until
    /// the user first asks for it.
    #[serde(default)]
    pub status: Option<ProjectStatus>,
    /// Calendar series whose occurrences join the project.
    #[serde(default)]
    pub series: Vec<ProjectSeries>,
    /// Last status update (`project_status` job) while it waits or runs, or when it failed.
    #[serde(default)]
    pub status_job: Option<ProjectJob>,
    /// Last check of the open actions (`check_actions` job) while it waits or runs, or when it
    /// failed.
    #[serde(default)]
    pub check_job: Option<ProjectJob>,
}

/// A project's job ([`ProjectDetail::status_job`], [`ProjectDetail::check_job`]): the last one of
/// its kind, shown until a run of it ends well (or is cancelled).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectJob {
    /// `pending | running | error`.
    pub state: String,
    /// Why it failed (`error`), or why it waits (`pending`: its agent is out of quota), in the
    /// user's language.
    pub error: Option<String>,
    /// When it failed (`error`).
    pub finished_at: Option<String>,
}

/// A calendar series linked to a project: every occurrence of the recurring event joins it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectSeries {
    pub series: String,
    /// Title of the event when it was linked.
    pub title: String,
}

/// What to know before a project's next meeting, put together without AI: what the last
/// meeting decided and left open, and the open actions with their checks.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectBrief {
    /// Last meeting of the project before the one being prepared (or before now).
    pub last_meeting: Option<BriefMeeting>,
    /// Its decisions that still stand.
    pub decisions: Vec<Decision>,
    /// "Open questions" section of its summary (markdown, empty if none).
    pub questions: String,
    /// Open actions of the project (not from confidential meetings), with their checks.
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BriefMeeting {
    pub id: String,
    pub title: Option<String>,
    pub started_at: String,
}

/// Status of a project written by the agent, with the base context update it suggests.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectStatus {
    pub markdown: String,
    pub updated_at: String,
    /// New base context suggested by the agent, applied only when the user accepts it.
    pub context_proposal: Option<String>,
    /// A summary of the project was written after this status.
    #[serde(default)]
    pub stale: bool,
}

/// Report of one of a project's meetings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectReport {
    pub meeting_id: String,
    pub title: Option<String>,
    pub started_at: String,
    pub version: i64,
    pub generated_at: String,
    pub markdown: String,
}

/// Meetings without a project that look like one series (same title once dates and numbers are
/// left out): offered as a project, to create or to join, after the user reviews them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectSuggestion {
    /// Normalized title shared by the meetings (also the key to dismiss the suggestion).
    pub key: String,
    /// Proposed project name, from the most recent meeting's title.
    pub name: String,
    /// Existing project with the same name: the meetings would join it.
    pub project_id: Option<i64>,
    /// Newest first.
    pub meetings: Vec<SuggestedMeeting>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SuggestedMeeting {
    pub id: String,
    pub title: Option<String>,
    pub started_at: String,
}
