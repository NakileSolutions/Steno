//! Répartiteur générique de l'API de l'app (docs/contracts.md §5) : nom de commande + arguments
//! JSON (camelCase, comme Tauri) → résultat JSON. Utilisé par `steno serve` (backend HTTP des
//! tests e2e et du développement sans Tauri). L'app Tauri expose les mêmes commandes, typées.

use crate::core::Core;
use crate::model::{ActionFilter, MeetingFilter, Repo, RequestScope, TestAgentResult, WakeDetect, WakeText};
use crate::settings::Settings;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// Commandes du contrat (l'ordre suit docs/contracts.md §5).
pub const COMMANDS: &[&str] = &[
    "live_state",
    "start_meeting",
    "stop_meeting",
    "take_stop_prompt",
    "resume_stopped_meeting",
    "set_aside",
    "set_live_confidential",
    "ask",
    "ask_history",
    "cancel_request",
    "recent_requests",
    "list_meetings",
    "get_meeting",
    "get_transcript",
    "get_report_version",
    "rename_meeting",
    "set_confidential",
    "get_meeting_audio",
    "set_keep_audio",
    "delete_meeting",
    "preview_delete_meetings",
    "delete_meetings",
    "rename_speaker",
    "add_note",
    "update_note",
    "delete_note",
    "mark_moment",
    "list_extracts",
    "create_extract",
    "rename_extract",
    "delete_extract",
    "export_extract",
    "save_extract",
    "export_extract_file",
    "save_extract_file",
    "save_extract_audio",
    "regenerate_report",
    "correlate",
    "export_meeting",
    "export_meeting_file",
    "inspect_meeting_file",
    "import_meeting_file",
    "merge_meeting_file",
    "save_meeting_file",
    "open_meeting_file",
    "take_opened_files",
    "pick_recording",
    "inspect_recording",
    "import_recording",
    "cancel_recording_import",
    "recording_import",
    "preview_share_selection",
    "export_selection_archive",
    "save_selection_archive",
    "inspect_archive",
    "import_archive",
    "search",
    "list_actions",
    "set_action_status",
    "list_decisions",
    "get_settings",
    "save_settings",
    "export_settings",
    "import_settings",
    "detect_agents",
    "list_audio_devices",
    "list_models",
    "test_agent",
    "list_connectors",
    "refresh_connectors",
    "update_connector",
    "list_repos",
    "add_repo",
    "update_repo",
    "remove_repo",
    "pick_folder",
    "check_wake_word",
    "generate_variants",
    "check_variants",
    "wake_detect",
    "wake_test_record",
    "doctor",
    "delete_all_data",
    "log_ui_error",
    "get_permissions",
    "request_permission",
    "open_permission_settings",
    "complete_onboarding",
    "delete_segment",
    "set_mic_muted",
    "save_export",
    "print_window",
    "open_main",
    "set_unsaved_changes",
    "pause_meeting",
    "resume_meeting",
    "get_meeting_context",
    "set_meeting_context",
    "add_context_file",
    "delete_context_file",
    "list_report_templates",
    "template_from_example",
    "steno_skill_status",
    "install_steno_skill",
    "report_now",
    "retry_with_agent",
    "get_update_status",
    "check_update",
    "install_update",
    "restart_app",
    "upcoming",
    "plan_meeting",
    "start_planned",
    "get_participants",
    "set_participants",
    "prepare_questions",
    "prepare_apply",
    "list_projects",
    "get_project",
    "create_project",
    "update_project",
    "set_project_archived",
    "delete_project",
    "preview_delete_projects",
    "delete_projects",
    "add_project_file",
    "delete_project_file",
    "list_project_reports",
    "set_meeting_project",
    "suggest_projects",
    "set_meetings_project",
    "dismiss_project_suggestion",
    "suggest_project",
    "set_project_settings",
    "export_project",
    "import_project",
    "preview_project_file",
    "export_project_file",
    "save_project_file",
    "import_project_file",
    "check_project_actions",
    "dismiss_action_check",
    "refresh_project_status",
    "apply_context_proposal",
    "dismiss_context_proposal",
    "restore_decision",
    "project_brief",
    "link_calendar_series",
    "unlink_calendar_series",
    "export_project_markdown",
    "merge_projects",
    "agent_capabilities",
    "local_model_status",
    "download_local_model",
    "delete_local_model",
];

/// Failure of [`dispatch`]. The message is in the language of the settings; the variant tells
/// the HTTP backend which status to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// `command` is not part of the API.
    UnknownCommand { command: String, message: String },
    /// An argument is missing or invalid.
    InvalidArgument(String),
    /// The command ran and failed.
    Failed(String),
    /// The command needs an agent feature the settings leave unavailable (the local model is
    /// the main engine: it only writes summaries).
    Unavailable(String),
    /// The `.steno` file is protected by a password and none was given: the interface asks for
    /// it ([`ApiError::code`]: `password_required`).
    PasswordRequired(String),
}

impl ApiError {
    fn message(&self) -> &str {
        match self {
            ApiError::UnknownCommand { message, .. }
            | ApiError::InvalidArgument(message)
            | ApiError::Failed(message)
            | ApiError::Unavailable(message)
            | ApiError::PasswordRequired(message) => message,
        }
    }

    /// Stable code of the failures the interface tells apart (the message is for people, never
    /// matched): `password_required` ([`crate::share::PasswordRequired::CODE`]).
    #[must_use]
    pub fn code(&self) -> Option<&'static str> {
        match self {
            ApiError::PasswordRequired(_) => Some(crate::share::PasswordRequired::CODE),
            _ => None,
        }
    }

    fn localized(self, lang: &str) -> ApiError {
        let tr = |m: &str| crate::i18n_messages::localize(lang, m);
        match self {
            ApiError::UnknownCommand { command, message } => ApiError::UnknownCommand { message: tr(&message), command },
            ApiError::InvalidArgument(m) => ApiError::InvalidArgument(tr(&m)),
            ApiError::Failed(m) => ApiError::Failed(tr(&m)),
            ApiError::Unavailable(m) => ApiError::Unavailable(tr(&m)),
            ApiError::PasswordRequired(m) => ApiError::PasswordRequired(tr(&m)),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for ApiError {}

impl From<String> for ApiError {
    fn from(message: String) -> Self {
        ApiError::Failed(message)
    }
}

impl From<&str> for ApiError {
    fn from(message: &str) -> Self {
        ApiError::Failed(message.into())
    }
}

struct Args(Value);

impl Args {
    fn get<T: DeserializeOwned>(&self, k: &str) -> Result<T, ApiError> {
        let v = self.0.get(k).cloned().unwrap_or(Value::Null);
        serde_json::from_value(v).map_err(|e| ApiError::InvalidArgument(format!("argument « {k} » invalide : {e}")))
    }
    fn opt<T: DeserializeOwned>(&self, k: &str) -> Result<Option<T>, ApiError> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => serde_json::from_value(v.clone())
                .map(Some)
                .map_err(|e| ApiError::InvalidArgument(format!("argument « {k} » invalide : {e}"))),
        }
    }
    fn s(&self, k: &str) -> Result<String, ApiError> {
        self.get::<String>(k)
    }
    /// The ids of a bulk action (deletion, sharing): a list read with a bound
    /// (`inbound::list::bounded`: at most `MAX_BULK_IDS` and one more items kept), then refused by
    /// `check` over its limit or with an invalid id, as an invalid argument.
    fn ids<T: DeserializeOwned>(&self, k: &str, check: impl Fn(&[T]) -> anyhow::Result<Vec<T>>) -> Result<Vec<T>, ApiError> {
        let invalid = |m: String| ApiError::InvalidArgument(format!("argument « {k} » invalide : {m}"));
        let v = self.0.get(k).unwrap_or(&Value::Null);
        let items: Vec<T> = crate::inbound::list::bounded(v, crate::core::MAX_BULK_IDS).map_err(|e| invalid(e.to_string()))?;
        check(&items).map_err(|e| invalid(e.to_string()))
    }

    /// [`Args::ids`] for an optional list: `None` when `k` is absent or `null`.
    fn opt_ids<T: DeserializeOwned>(&self, k: &str, check: impl Fn(&[T]) -> anyhow::Result<Vec<T>>) -> Result<Option<Vec<T>>, ApiError> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => self.ids(k, check).map(Some),
        }
    }

    /// The items a share of several takes: `meetingIds` or `projectIds`, exactly one of them, each
    /// list bounded and checked as it is read.
    fn selection(&self) -> Result<crate::share::archive::Selection, ApiError> {
        use crate::share::archive::Selection;
        let meetings = self.opt_ids("meetingIds", crate::core::checked_archive_meeting_ids)?;
        let projects = self.opt_ids("projectIds", crate::core::checked_archive_project_ids)?;
        match (meetings, projects) {
            (Some(ids), None) => Ok(Selection::Meetings(ids)),
            (None, Some(ids)) => Ok(Selection::Projects(ids)),
            _ => Err(ApiError::InvalidArgument("précisez meetingIds ou projectIds, l'un des deux".into())),
        }
    }

    /// The optional password `k`, taken out of the arguments: the copy returned is the only one
    /// left in them, and it is wiped once dropped ([`crate::share::Password`]).
    fn password(&mut self, k: &str) -> Result<Option<crate::share::Password>, ApiError> {
        match self.0.get_mut(k).map(Value::take) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(crate::share::Password::new(s))),
            Some(_) => Err(ApiError::InvalidArgument(format!("argument « {k} » invalide : texte attendu"))),
        }
    }
}

fn ok<T: serde::Serialize>(v: T) -> Result<Value, ApiError> {
    serde_json::to_value(v).map_err(|e| ApiError::Failed(e.to_string()))
}

fn e(err: anyhow::Error) -> ApiError {
    if crate::core::LocalOnly::find(&err) {
        return ApiError::Unavailable(format!("{err:#}"));
    }
    if crate::share::PasswordRequired::find(&err) {
        return ApiError::PasswordRequired(format!("{err:#}"));
    }
    ApiError::Failed(format!("{err:#}"))
}

/// Runs blocking work (document parsing, child processes, directory removal) on the blocking
/// pool, off the async workers that serve the other requests.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f).await.map_err(|err| ApiError::Failed(err.to_string()))
}

/// Exécute une commande. Erreur = message dans la langue des réglages.
///
/// # Errors
///
/// [`ApiError::UnknownCommand`] for a command outside [`COMMANDS`],
/// [`ApiError::InvalidArgument`] for a missing or invalid argument, [`ApiError::Unavailable`]
/// for an agent feature the local model does not offer, [`ApiError::PasswordRequired`] for a
/// protected `.steno` file read without a password, [`ApiError::Failed`] when the command itself
/// fails.
pub async fn dispatch(core: &Core, cmd: &str, args: Value) -> Result<Value, ApiError> {
    run(core, cmd, args).await.map_err(|err| err.localized(core.settings().lang()))
}

async fn run(core: &Core, cmd: &str, args: Value) -> Result<Value, ApiError> {
    let mut a = Args(if args.is_null() { json!({}) } else { args });
    let db = core.db();
    match cmd {
        "live_state" => ok(core.live_state()),
        "start_meeting" => {
            ok(core.start_meeting_in(a.opt("title")?, a.opt("inPerson")?.unwrap_or(false), a.opt("projectId")?).await.map_err(e)?)
        }
        "stop_meeting" => ok(core.stop_meeting().await.map_err(e)?),
        "take_stop_prompt" => ok(core.take_stop_prompt().map_err(e)?),
        "resume_stopped_meeting" => ok(core.resume_stopped_meeting(&a.s("id")?).await.map_err(e)?),
        "set_aside" => {
            core.set_aside(a.get("on")?);
            ok(())
        }
        "set_live_confidential" => ok(core.set_live_confidential(a.get("on")?).map_err(e)?),
        "ask" => ok(core.ask(&a.s("query")?, a.opt::<String>("meetingId")?.as_deref(), "text").map_err(e)?),
        "ask_history" => ok(core.ask_history_in(&a.s("query")?, "text", RequestScope::asked(a.opt("projectId")?)).map_err(e)?),
        "cancel_request" => ok(core.cancel_request(&a.s("id")?).map_err(e)?),
        "recent_requests" => ok(core.recent_requests(a.opt::<i64>("limit")?.unwrap_or(5).clamp(1, 200)).map_err(e)?),
        "list_meetings" => ok(db.list_meetings(&a.opt::<MeetingFilter>("filter")?.unwrap_or_default()).map_err(e)?),
        "get_meeting" => ok(core.meeting_detail(&a.s("id")?).map_err(e)?.ok_or("réunion introuvable")?),
        "get_transcript" => ok(db.segments(&a.s("id")?, a.opt("includePrivate")?.unwrap_or(false), true).map_err(e)?),
        "get_report_version" => ok(db.get_report_version(&a.s("id")?, a.get("version")?).map_err(e)?.ok_or("version introuvable")?),
        "rename_meeting" => ok(core.rename_meeting(&a.s("id")?, &a.s("title")?).map_err(e)?),
        "set_confidential" => ok(core.set_confidential(&a.s("id")?, a.get("on")?).map_err(e)?),
        "get_meeting_audio" => ok(core.meeting_audio(&a.s("id")?).map_err(e)?),
        "set_keep_audio" => ok(core.set_keep_audio(&a.s("id")?, a.get("on")?).map_err(e)?),
        "delete_meeting" => ok(core.delete_meeting(&a.s("id")?).map_err(e)?),
        // Bulk deletion: ids bounded and checked as they are read; removing folders is blocking work.
        "preview_delete_meetings" => {
            let (c, ids) = (core.clone(), a.ids("ids", crate::core::checked_meeting_ids)?);
            ok(blocking(move || c.preview_delete_meetings(&ids)).await?.map_err(e)?)
        }
        "delete_meetings" => {
            let (c, ids) = (core.clone(), a.ids("ids", crate::core::checked_meeting_ids)?);
            ok(blocking(move || c.delete_meetings(&ids)).await?.map_err(e)?)
        }
        "rename_speaker" => ok(db.rename_speaker(&a.s("meetingId")?, &a.s("label")?, &a.s("displayName")?).map_err(e)?),
        "add_note" => ok(core.add_note(&a.s("meetingId")?, &a.s("text")?).map_err(e)?),
        "update_note" => ok(core.update_note(a.get("id")?, &a.s("text")?).map_err(e)?),
        "delete_note" => ok(core.delete_note(a.get("id")?).map_err(e)?),
        "mark_moment" => ok(core.mark_moment(a.opt::<String>("meetingId")?.as_deref()).map_err(e)?),
        "list_extracts" => ok(core.list_extracts(a.opt::<String>("meetingId")?.as_deref(), a.opt("projectId")?).map_err(e)?),
        "create_extract" => {
            let ids: Vec<i64> = match a.0.get("segmentIds") {
                None | Some(Value::Null) => vec![],
                Some(v) => crate::inbound::list::bounded(v, crate::db::MAX_EXTRACT_SENTENCES)
                    .map_err(|err| ApiError::InvalidArgument(format!("argument « segmentIds » invalide : {err}")))?,
            };
            let title: Option<String> = a.opt("title")?;
            ok(core.create_extract(&a.s("meetingId")?, &ids, a.opt("noteId")?, title.as_deref()).map_err(e)?)
        }
        "rename_extract" => ok(core.rename_extract(a.get("id")?, &a.opt::<String>("title")?.unwrap_or_default()).map_err(e)?),
        "delete_extract" => ok(core.delete_extract(a.get("id")?).map_err(e)?),
        "export_extract" => {
            let format: Option<String> = a.opt("format")?;
            ok(core.export_extract(a.get("id")?, format.as_deref().unwrap_or("txt")).map_err(e)?)
        }
        "export_extract_file" => {
            let (c, id, pw) = (core.clone(), a.get::<i64>("id")?, a.password("password")?);
            let export = move || c.export_extract_file(id, pw.as_ref().map(|p| p.as_str()));
            ok(blocking(move || export().map(|b| crate::share::encode_base64(&b))).await?.map_err(e)?)
        }
        "regenerate_report" => ok(core.regenerate_report(&a.s("id")?).map_err(e)?),
        "get_meeting_context" => ok(core.meeting_context(&a.s("id")?).map_err(e)?),
        "set_meeting_context" => {
            let template: Option<String> = a.opt("template")?;
            ok(core.set_meeting_context(&a.s("id")?, &a.s("text")?, template.as_deref()).map_err(e)?)
        }
        "add_context_file" => {
            let (c, id, name, data) = (core.clone(), a.s("id")?, a.s("name")?, a.s("data")?);
            ok(blocking(move || c.add_context_file(&id, &name, &data)).await?.map_err(e)?)
        }
        "delete_context_file" => ok(core.delete_context_file(a.get("fileId")?).map_err(e)?),
        "list_report_templates" => ok(core.report_templates()),
        "steno_skill_status" => ok(core.steno_skill_status().await),
        "install_steno_skill" => ok(core.install_steno_skill().await.map_err(e)?),
        "template_from_example" => ok(core.template_from_example(&a.s("example")?).await.map_err(e)?),
        "report_now" => ok(core.report_now(&a.s("id")?).map_err(e)?),
        "retry_with_agent" => ok(core.retry_with_agent(&a.s("id")?, &a.s("agent")?).await.map_err(e)?),
        "get_update_status" => ok(core.update_status()),
        "upcoming" => {
            let days: Option<i64> = a.opt("days")?;
            ok(core.upcoming(days.unwrap_or(7)).await.map_err(e)?)
        }
        "plan_meeting" => {
            let event_id: Option<String> = a.opt("eventId")?;
            ok(core.plan_meeting(&a.s("title")?, &a.s("scheduledAt")?, event_id.as_deref()).map_err(e)?)
        }
        "start_planned" => {
            let in_person: Option<bool> = a.opt("inPerson")?;
            ok(core.start_planned(&a.s("id")?, in_person.unwrap_or(false)).await.map_err(e)?)
        }
        "get_participants" => ok(core.participants(&a.s("id")?).map_err(e)?),
        "set_participants" => {
            let list: Vec<crate::planning::Participant> = a.get("participants")?;
            ok(core.set_participants(&a.s("id")?, &list).map_err(e)?)
        }
        "prepare_questions" => ok(core.prepare_questions(&a.s("id")?).await.map_err(e)?),
        "prepare_apply" => {
            let answers: Vec<crate::planning::PrepAnswer> = a.get("answers")?;
            ok(core.prepare_apply(&a.s("id")?, &answers).await.map_err(e)?)
        }
        "check_update" => ok(core.check_update().await.map_err(e)?),
        "install_update" => ok(core.install_update(a.opt::<bool>("prebuilt")?.unwrap_or(false)).map_err(e)?),
        // Redémarrage : propre à l'app Tauri.
        "restart_app" => Ok(Value::Null),
        "correlate" => ok(core.correlate(&a.s("id")?).map_err(e)?),
        "export_meeting" => {
            let format: Option<String> = a.opt("format")?;
            ok(core.export_meeting_as(&a.s("id")?, format.as_deref().unwrap_or("markdown")).map_err(e)?)
        }
        // `.steno` files travel in base64; zipping, encrypting and reading them is blocking work.
        // A password is never logged, and is wiped once used (`share::Password`).
        "export_meeting_file" => {
            let (c, id, transcript, pw) = (core.clone(), a.s("id")?, a.opt("transcript")?.unwrap_or(false), a.password("password")?);
            let export = move || c.export_meeting_file(&id, transcript, pw.as_ref().map(|p| p.as_str()));
            ok(blocking(move || export().map(|b| crate::share::encode_base64(&b))).await?.map_err(e)?)
        }
        "inspect_meeting_file" => {
            let (c, data, pw) = (core.clone(), a.s("data")?, a.password("password")?);
            let inspect = move |b: Vec<u8>| c.inspect_meeting_file(&b, pw.as_ref().map(|p| p.as_str()));
            ok(blocking(move || crate::share::decode_base64(&data).and_then(inspect)).await?.map_err(e)?)
        }
        "import_meeting_file" => {
            let options = crate::share::ImportOptions {
                project_id: a.opt("projectId")?,
                confidential: a.opt("confidential")?.unwrap_or(false),
                update: a.opt("update")?.unwrap_or(false),
            };
            let (c, data, pw) = (core.clone(), a.s("data")?, a.password("password")?);
            let import = move |b: Vec<u8>| c.import_meeting_file(&b, pw.as_ref().map(|p| p.as_str()), &options);
            ok(blocking(move || crate::share::decode_base64(&data).and_then(import)).await?.map_err(e)?)
        }
        "merge_meeting_file" => {
            let (c, data, pw, target) = (core.clone(), a.s("data")?, a.password("password")?, a.s("meetingId")?);
            let merge = move |b: Vec<u8>| c.merge_meeting_file(&b, pw.as_ref().map(|p| p.as_str()), &target);
            ok(blocking(move || crate::share::decode_base64(&data).and_then(merge)).await?.map_err(e)?)
        }
        "open_meeting_file" => {
            let (c, path, pw) = (core.clone(), std::path::PathBuf::from(a.s("path")?), a.password("password")?);
            ok(blocking(move || c.open_meeting_file(&path, pw.as_ref().map(|p| p.as_str()))).await?.map_err(e)?)
        }
        // Files the OS asks the app to open: none outside the app.
        "take_opened_files" => ok(Vec::<String>::new()),
        // No file picker outside the app: the interface offers to type the path.
        "pick_recording" => ok(Value::Null),
        "inspect_recording" => {
            let (c, path) = (core.clone(), a.s("path")?);
            ok(blocking(move || c.inspect_recording(&path)).await?.map_err(e)?)
        }
        "import_recording" => {
            let request = crate::recording_import::RecordingImportRequest {
                path: a.s("path")?,
                title: a.opt("title")?,
                started_at: a.opt("startedAt")?,
                project_id: a.opt("projectId")?,
                confidential: a.opt("confidential")?.unwrap_or(false),
                context: a.opt("context")?,
            };
            ok(core.import_recording(&request).map_err(e)?)
        }
        "cancel_recording_import" => {
            core.cancel_recording_import(&a.s("id")?);
            ok(Value::Null)
        }
        "recording_import" => ok(core.recording_import()),
        // Several meetings or projects shared at once: a `.zip` of `.steno` files, in base64 (the
        // same rules as one file: blocking work, a password wiped once used).
        "preview_share_selection" => {
            let (c, selection) = (core.clone(), a.selection()?);
            ok(blocking(move || c.preview_share_selection(&selection)).await?.map_err(e)?)
        }
        "export_selection_archive" => {
            let (c, selection, transcript, pw) =
                (core.clone(), a.selection()?, a.opt("transcript")?.unwrap_or(false), a.password("password")?);
            let export = move || c.export_selection_archive(&selection, transcript, pw.as_ref().map(|p| p.as_str()));
            ok(blocking(move || export().map(crate::share::archive::SelectionArchive::encoded)).await?.map_err(e)?)
        }
        "inspect_archive" => {
            let (c, data, pw) = (core.clone(), a.s("data")?, a.password("password")?);
            let inspect = move |b: Vec<u8>| c.inspect_archive(&b, pw.as_ref().map(|p| p.as_str()));
            ok(blocking(move || crate::share::archive::decode_base64(&data).and_then(inspect)).await?.map_err(e)?)
        }
        "import_archive" => {
            let options = crate::share::ImportOptions {
                project_id: a.opt("projectId")?,
                confidential: a.opt("confidential")?.unwrap_or(false),
                update: a.opt("update")?.unwrap_or(false),
            };
            let (c, data, pw) = (core.clone(), a.s("data")?, a.password("password")?);
            let import = move |b: Vec<u8>| c.import_archive(&b, pw.as_ref().map(|p| p.as_str()), &options);
            ok(blocking(move || crate::share::archive::decode_base64(&data).and_then(import)).await?.map_err(e)?)
        }
        // Save dialog, printing and showing the main window: app only (the web UI downloads
        // the file, calls `window.print()` or navigates by itself). An extract's audio is never
        // sent through the API (D-004): only the app's "Save as…" window writes it.
        "save_export"
        | "save_meeting_file"
        | "save_selection_archive"
        | "save_extract"
        | "save_extract_file"
        | "save_extract_audio"
        | "print_window"
        | "open_main"
        | "set_unsaved_changes" => ok(Value::Null),
        "search" => ok(db.search_in(&a.s("query")?, 100, a.opt("projectId")?).map_err(e)?),
        "list_actions" => ok(db.list_actions(&a.opt::<ActionFilter>("filter")?.unwrap_or_default()).map_err(e)?),
        "set_action_status" => {
            let st = a.s("status")?;
            if st != "open" && st != "done" {
                return Err(ApiError::InvalidArgument("statut inconnu".into()));
            }
            ok(db.set_action_status(a.get("id")?, &st).map_err(e)?)
        }
        "list_decisions" => ok(db.list_decisions(a.opt::<String>("since")?.as_deref(), a.opt("projectId")?).map_err(e)?),
        "list_projects" => ok(core.list_projects(a.opt("includeArchived")?.unwrap_or(false)).map_err(e)?),
        "get_project" => ok(core.project_detail(a.get("id")?).map_err(e)?),
        "create_project" => ok(core.create_project(&a.s("name")?).map_err(e)?),
        "update_project" => {
            let template: Option<String> = a.opt("template")?;
            let language: Option<String> = a.opt("language")?;
            let context: Option<String> = a.opt("context")?;
            ok(core.update_project(a.get("id")?, &a.s("name")?, context.as_deref(), template.as_deref(), language.as_deref()).map_err(e)?)
        }
        "set_project_archived" => ok(core.set_project_archived(a.get("id")?, a.get("on")?).map_err(e)?),
        "delete_project" => ok(core.delete_project(a.get("id")?, a.opt("deleteMeetings")?.unwrap_or(false)).map_err(e)?),
        "preview_delete_projects" => {
            let (c, ids, with) = (core.clone(), a.ids("ids", crate::core::checked_project_ids)?, a.opt("deleteMeetings")?.unwrap_or(false));
            ok(blocking(move || c.preview_delete_projects(&ids, with)).await?.map_err(e)?)
        }
        "delete_projects" => {
            let (c, ids, with) = (core.clone(), a.ids("ids", crate::core::checked_project_ids)?, a.opt("deleteMeetings")?.unwrap_or(false));
            ok(blocking(move || c.delete_projects(&ids, with)).await?.map_err(e)?)
        }
        "add_project_file" => {
            let (c, id, name, data) = (core.clone(), a.get::<i64>("id")?, a.s("name")?, a.s("data")?);
            ok(blocking(move || c.add_project_file(id, &name, &data)).await?.map_err(e)?)
        }
        "delete_project_file" => ok(core.delete_project_file(a.get("fileId")?).map_err(e)?),
        "list_project_reports" => ok(core.project_reports(a.get("id")?).map_err(e)?),
        "set_meeting_project" => ok(core.set_meeting_project(&a.s("meetingId")?, a.opt("projectId")?).map_err(e)?),
        "suggest_projects" => ok(core.suggest_projects().map_err(e)?),
        "set_meetings_project" => {
            let ids: Vec<String> = a.get("meetingIds")?;
            ok(core.set_meetings_project(&ids, a.opt("projectId")?).map_err(e)?)
        }
        "set_project_settings" => {
            let s: crate::model::ProjectSettings = a.get("settings")?;
            ok(core.set_project_settings(a.get("id")?, &s).map_err(e)?)
        }
        "export_project" => ok(core.export_project(a.get("id")?).map_err(e)?),
        "import_project" => ok(core.import_project(&a.s("toml")?).map_err(e)?),
        // A project as a `.steno` file: the same rules as a meeting's (base64, blocking work, a
        // password wiped once used); its file is opened with `inspect_meeting_file` /
        // `open_meeting_file`, whatever its kind.
        "preview_project_file" => ok(core.preview_project_file(a.get("id")?).map_err(e)?),
        "export_project_file" => {
            let (c, id, transcript, pw) =
                (core.clone(), a.get::<i64>("id")?, a.opt("transcript")?.unwrap_or(false), a.password("password")?);
            let export = move || c.export_project_file(id, transcript, pw.as_ref().map(|p| p.as_str()));
            ok(blocking(move || export().map(crate::share::ProjectFileExport::encoded)).await?.map_err(e)?)
        }
        // The save window: app only (the web UI downloads the file).
        "save_project_file" => ok(Value::Null),
        "import_project_file" => {
            let options = crate::share::ProjectImportOptions {
                target: a.opt("projectId")?.map_or(crate::share::ProjectTarget::New, crate::share::ProjectTarget::Existing),
                confidential: a.opt("confidential")?.unwrap_or(false),
                update: a.opt("update")?.unwrap_or(false),
            };
            let (c, data, pw) = (core.clone(), a.s("data")?, a.password("password")?);
            let import = move |b: Vec<u8>| c.import_project_file(&b, pw.as_ref().map(|p| p.as_str()), &options);
            ok(blocking(move || crate::share::decode_base64(&data).and_then(import)).await?.map_err(e)?)
        }
        "check_project_actions" => ok(core.check_project_actions(a.get("id")?).map_err(e)?),
        "dismiss_action_check" => ok(core.dismiss_action_check(a.get("id")?).map_err(e)?),
        "refresh_project_status" => ok(core.refresh_project_status(a.get("id")?).map_err(e)?),
        "apply_context_proposal" => ok(core.apply_context_proposal(a.get("id")?, a.opt::<String>("proposal")?.as_deref()).map_err(e)?),
        "dismiss_context_proposal" => ok(core.dismiss_context_proposal(a.get("id")?).map_err(e)?),
        "restore_decision" => ok(core.restore_decision(a.get("id")?).map_err(e)?),
        "merge_projects" => ok(core.merge_projects(a.get("from")?, a.get("into")?).map_err(e)?),
        "export_project_markdown" => ok(core.export_project_markdown(a.get("id")?).map_err(e)?),
        "link_calendar_series" => ok(core.link_calendar_series(&a.s("meetingId")?, a.get("link")?).map_err(e)?),
        "unlink_calendar_series" => ok(core.unlink_calendar_series(&a.s("series")?).map_err(e)?),
        "project_brief" => ok(core.project_brief(a.get("id")?, a.opt::<String>("meetingId")?.as_deref()).map_err(e)?),
        "suggest_project" => {
            let (title, meeting_id): (Option<String>, Option<String>) = (a.opt("title")?, a.opt("meetingId")?);
            ok(core.suggest_project(title.as_deref(), meeting_id.as_deref()).map_err(e)?)
        }
        "dismiss_project_suggestion" => ok(core.dismiss_project_suggestion(&a.s("key")?).map_err(e)?),
        "get_settings" => ok(core.settings()),
        "save_settings" => ok(core.save_settings(a.get::<Settings>("settings")?).map_err(e)?),
        "export_settings" => ok(core.export_settings().map_err(e)?),
        "import_settings" => ok(core.import_settings(&a.s("toml")?).map_err(e)?),
        "detect_agents" => ok(core.detect_agents().await),
        "list_audio_devices" => ok(core.audio_devices()),
        "list_models" => ok(core.list_models(&a.s("provider")?).await.map_err(e)?),
        "test_agent" => {
            let (passed, message, duration_ms) =
                core.test_agent_with(&a.s("provider")?, a.opt("model")?, a.opt("effort")?).await.map_err(e)?;
            ok(TestAgentResult { ok: passed, message, duration_ms })
        }
        "list_connectors" => ok(core.list_connectors().map_err(e)?),
        "refresh_connectors" => ok(core.refresh_connectors().await.map_err(e)?),
        "update_connector" => ok(db.update_connector(a.get("id")?, a.get("useLive")?, a.get("useCorrelation")?).map_err(e)?),
        "list_repos" => ok(db.list_repos().map_err(e)?),
        "add_repo" => {
            let path = a.s("path")?;
            let p = std::path::Path::new(&path);
            if !p.is_dir() {
                return Err(ApiError::InvalidArgument(format!("dossier introuvable : {path}")));
            }
            let abs = p.canonicalize().map_err(|x| x.to_string())?;
            let path = abs.display().to_string();
            // An explicit label renames a folder already listed; without one, its label stays (#479).
            let repo = match a.opt::<String>("label")?.filter(|l| !l.trim().is_empty()) {
                Some(label) => db.add_repo(&path, &label),
                None => db.add_repo_keeping_label(&path, &abs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
            };
            ok(repo.map_err(e)?)
        }
        "update_repo" => ok(db.update_repo(&a.get::<Repo>("repo")?).map_err(e)?),
        "remove_repo" => ok(db.remove_repo(a.get("id")?).map_err(e)?),
        // Pas de sélecteur de dossier hors de l'app : l'interface propose la saisie du chemin.
        "pick_folder" => ok(Value::Null),
        "check_wake_word" => ok(core.check_wake_word(&a.s("word")?, a.opt("strict")?.unwrap_or(false)).map_err(e)?),
        "generate_variants" => ok(core.generate_variants(&a.s("word")?)),
        "check_variants" => ok(core.check_variants(&a.s("word")?, &a.get::<Vec<String>>("variants")?)),
        "wake_detect" => ok(WakeDetect::new(core.wake_detect(&a.s("text")?).map(|d| (d.intent, d.query)))),
        "wake_test_record" => {
            let text = core.wake_test_record(a.opt("seconds")?.unwrap_or(5)).await.map_err(e)?;
            ok(WakeText { text })
        }
        "doctor" => ok(crate::doctor::run(core, false).await),
        "delete_all_data" => {
            let c = core.clone();
            ok(blocking(move || c.delete_all_data()).await?.map_err(e)?)
        }
        "get_permissions" => {
            let c = core.clone();
            ok(blocking(move || c.permissions()).await?)
        }
        "request_permission" => ok(core.request_permission(&a.get::<String>("kind")?).map_err(e)?),
        "open_permission_settings" => ok(core.open_permission_settings(&a.get::<String>("kind")?).map_err(e)?),
        "complete_onboarding" => ok(core.complete_onboarding().map_err(e)?),
        "pause_meeting" => ok(core.pause_meeting(true).map_err(e)?),
        "resume_meeting" => ok(core.pause_meeting(false).map_err(e)?),
        "set_mic_muted" => {
            core.set_mic_muted(a.get("on")?);
            ok(())
        }
        "delete_segment" => ok(core.delete_segment(a.get::<i64>("id")?).map_err(e)?),
        "agent_capabilities" => ok(core.agent_capabilities()),
        "local_model_status" => {
            let c = core.clone();
            ok(blocking(move || c.local_model_status()).await?)
        }
        "download_local_model" => ok(core.download_local_model(&a.s("id")?).map_err(e)?),
        "delete_local_model" => ok(core.delete_local_model(&a.s("id")?).map_err(e)?),
        "log_ui_error" => {
            crate::core::log_ui_error(&a.s("message").unwrap_or_default());
            ok(())
        }
        other => Err(ApiError::UnknownCommand { command: other.into(), message: format!("commande inconnue : {other}") }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Commands the contract test checks by name without running them: they touch the system, the
    /// user's agents or the network, which a test suite must not need (#198).
    const NOT_RUN_BY_TESTS: &[&str] = &[
        "delete_all_data",
        "start_meeting",
        "stop_meeting",
        "wake_test_record",
        "detect_agents",
        "doctor",
        "refresh_connectors",
        "test_agent",
        "list_models",
        // Download (network) or delete a model file.
        "download_local_model",
        "delete_local_model",
        // Écrivent dans la configuration des agents de l'utilisateur.
        "install_steno_skill",
        "steno_skill_status",
        // Asks GitHub for the latest release (curl, up to 20 s offline).
        "check_update",
    ];

    /// Every command the contract test skips is still a command: a renamed one is not silently
    /// run, or left out, by mistake.
    #[test]
    fn commands_not_run_by_tests_exist() {
        for c in NOT_RUN_BY_TESTS {
            assert!(COMMANDS.contains(c), "{c} is not a command");
        }
    }

    /// Command names of the "Commands" table of docs/contracts.md §5: the backticked name in
    /// the first cell of each row, from `### Commands` to the next heading.
    fn contract_commands(contract: &str) -> Vec<&str> {
        contract
            .lines()
            .skip_while(|l| l.trim() != "### Commands")
            .skip(1)
            .take_while(|l| !l.starts_with('#'))
            .filter_map(|l| l.strip_prefix("| `"))
            .filter_map(|l| l.split_once('`').map(|(name, _)| name))
            .collect()
    }

    /// The §5 table lists exactly the dispatcher's commands (#178): a row lost in a merge, or
    /// left behind for a renamed or removed command, fails. A name quoted elsewhere in the
    /// contract does not count.
    #[test]
    fn contract_table_lists_exactly_the_commands() {
        let table = contract_commands(include_str!("../../../docs/contracts.md"));
        let mut listed = table.clone();
        listed.sort_unstable();
        let before = listed.len();
        listed.dedup();
        assert_eq!(listed.len(), before, "a command has two rows in docs/contracts.md §5: {table:?}");
        let mut known = COMMANDS.to_vec();
        known.sort_unstable();
        let missing: Vec<_> = known.iter().filter(|c| !listed.contains(c)).collect();
        let stale: Vec<_> = listed.iter().filter(|c| !known.contains(c)).collect();
        assert!(
            missing.is_empty() && stale.is_empty(),
            "docs/contracts.md §5 — missing rows: {missing:?}; rows for unknown commands: {stale:?}"
        );
    }

    #[test]
    fn contract_commands_reads_only_the_table() {
        let doc = "## 5\n`quoted_elsewhere`\n### Commands\n\n| Command | Arguments | Returns |\n|---|---|---|\n| `first` | — | `null` |\n| `second` | `id` | `Meeting` |\n\n### Events\n| `event_row` | — | — |\n";
        assert_eq!(contract_commands(doc), ["first", "second"]);
    }

    #[tokio::test]
    async fn toutes_les_commandes_du_contrat_sont_connues() {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        // The contract lists each command (`contract_table_lists_exactly_the_commands`); the
        // dispatcher must know each of them.
        for c in COMMANDS {
            // Arguments vides : erreur d'argument possible, mais jamais « commande inconnue ».
            if NOT_RUN_BY_TESTS.contains(c) {
                continue;
            }
            if let Err(m) = dispatch(&core, c, json!({})).await {
                assert!(!matches!(m, ApiError::UnknownCommand { .. }), "{c} : {m}");
                let m = m.to_string();
                assert!(!m.contains("commande inconnue") && !m.contains("unknown command"), "{c} : {m}");
            }
        }
        let unknown = dispatch(&core, "nope", json!({})).await.unwrap_err();
        assert!(matches!(&unknown, ApiError::UnknownCommand { command, .. } if command == "nope"), "{unknown}");
        let unknown = unknown.to_string();
        assert!(unknown.contains("inconnue") || unknown.contains("unknown command"), "{unknown}");
        let s = dispatch(&core, "get_settings", Value::Null).await.unwrap();
        assert_eq!(s["voice"]["wake_word"], "Sténo");
        let d = dispatch(&core, "wake_detect", json!({"text": "Sténo, arrête l'écoute"})).await.unwrap();
        assert_eq!(d["intent"], "stop");
    }

    /// Saving settings notifies every window (`steno://settings`): the menu bar panel and the
    /// native menu follow the language, wake word and shortcuts.
    #[tokio::test]
    async fn saving_settings_broadcasts_steno_settings() {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut rx = core.subscribe();
        let mut s = core.settings();
        s.voice.wake_word = "Greffier".into();
        dispatch(&core, "save_settings", json!({ "settings": s })).await.unwrap();
        loop {
            let ev = rx.try_recv().expect("steno://settings event expected");
            if let Some(("steno://settings", payload)) = ev.to_wire() {
                assert_eq!(payload["voice"]["wake_word"], "Greffier");
                break;
            }
        }
    }

    /// `add_repo` on a folder already listed returns the same entry with the label the user gave
    /// it, not the folder name again (issue #479); a label passed explicitly still renames it.
    #[tokio::test]
    async fn adding_a_listed_folder_keeps_its_label() {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let web = dir.path().join("web");
        std::fs::create_dir(&web).unwrap();
        let path = web.display().to_string();
        let mut first = dispatch(&core, "add_repo", json!({ "path": path })).await.unwrap();
        assert_eq!(first["label"], "web");
        first["label"] = "Mon front".into();
        dispatch(&core, "update_repo", json!({ "repo": first })).await.unwrap();
        for args in [json!({ "path": path }), json!({ "path": path, "label": "  " })] {
            let again = dispatch(&core, "add_repo", args).await.unwrap();
            assert_eq!((&again["id"], &again["label"]), (&first["id"], &json!("Mon front")));
        }
        let renamed = dispatch(&core, "add_repo", json!({ "path": path, "label": "Portail" })).await.unwrap();
        assert_eq!((&renamed["id"], &renamed["label"]), (&first["id"], &json!("Portail")));
        assert_eq!(dispatch(&core, "list_repos", Value::Null).await.unwrap().as_array().map(Vec::len), Some(1));
    }

    /// With the local AI as the main engine, every agent feature is refused by the core itself,
    /// with a typed error (`Unavailable`, HTTP 409) in the interface language; notes and the
    /// summaries' own commands still work.
    #[tokio::test]
    async fn agent_features_are_refused_with_the_local_ai_alone() {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut s = core.settings();
        s.agent.provider = "local".into();
        s.profile.language = "en".into();
        core.save_settings(s).unwrap();
        let caps = dispatch(&core, "agent_capabilities", Value::Null).await.unwrap();
        assert_eq!((caps["local_only"].as_bool(), caps["agent_features"].as_bool()), (Some(true), Some(false)));
        for (cmd, args) in [
            ("ask", json!({ "query": "où en est APP-12 ?" })),
            ("ask", json!({ "query": "vérifie que la MR est fusionnée" })),
            ("ask_history", json!({ "query": "qu'a-t-on décidé ?" })),
            ("ask_history", json!({ "query": "qu'a-t-on décidé ?", "projectId": 1 })),
            ("correlate", json!({ "id": "m1" })),
            ("check_project_actions", json!({ "id": 1 })),
            ("refresh_project_status", json!({ "id": 1 })),
            ("prepare_questions", json!({ "id": "m1" })),
            ("prepare_apply", json!({ "id": "m1", "answers": [] })),
            ("template_from_example", json!({ "example": "x".repeat(60) })),
        ] {
            let err = dispatch(&core, cmd, args).await.unwrap_err();
            assert!(matches!(&err, ApiError::Unavailable(m) if m.starts_with("unavailable with the local AI")), "{cmd}: {err:?}");
        }
        // Not an agent feature: stopping, cancelling, reading.
        assert!(dispatch(&core, "ask", json!({ "query": "annule" })).await.is_ok());
        assert!(dispatch(&core, "local_model_status", Value::Null).await.is_ok());
        // A cloud agent for questions and searches: nothing is refused any more.
        let mut s = core.settings();
        s.agent.tiers.quick.agent = "codex".into();
        s.agent.tiers.search.agent = "codex".into();
        core.save_settings(s).unwrap();
        let caps = dispatch(&core, "agent_capabilities", Value::Null).await.unwrap();
        assert_eq!((caps["local_only"].as_bool(), caps["local_summary"].as_bool()), (Some(false), Some(true)));
        assert!(dispatch(&core, "ask", json!({ "query": "où en est APP-12 ?" })).await.is_ok());
    }

    /// Bulk deletion through the API: the ids are bounded and checked as they are read (an invalid
    /// argument, nothing deleted), the preview deletes nothing, `deleteMeetings` is read.
    #[tokio::test]
    async fn bulk_deletion_reads_bounded_ids() {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        for (id, status) in [("m1", "done"), ("m2", "done"), ("live", "live")] {
            core.db()
                .insert_meeting(&crate::model::Meeting {
                    id: id.into(),
                    title: Some(format!("Revue {id}")),
                    title_source: Some("user".into()),
                    started_at: "2026-11-24T10:00:00+01:00".into(),
                    ended_at: None,
                    status: status.into(),
                    confidential: false,
                    agent_provider: None,
                    agent_session_id: None,
                    correlation: None,
                    call_app: None,
                    project_id: None,
                })
                .unwrap();
        }
        let too_many: Vec<String> = (0..=crate::core::MAX_BULK_IDS).map(|i| format!("m{i}")).collect();
        for (cmd, args) in [
            ("delete_meetings", json!({ "ids": too_many })),
            ("delete_meetings", json!({ "ids": ["m1", "../m2"] })),
            ("delete_meetings", json!({ "ids": "m1" })),
            ("delete_meetings", json!({ "ids": ["m1", 2] })),
            ("preview_delete_meetings", json!({ "ids": ["m1", ""] })),
            ("delete_projects", json!({ "ids": [1, 0] })),
            ("delete_projects", json!({ "ids": ["1"] })),
        ] {
            let err = dispatch(&core, cmd, args.clone()).await.unwrap_err();
            assert!(matches!(err, ApiError::InvalidArgument(_)), "{cmd} {args}: {err:?}");
        }
        let err = dispatch(&core, "delete_meetings", json!({ "ids": ["m1", "../m2"] })).await.unwrap_err().to_string();
        assert_eq!(err, "argument « ids » invalide : identifiant invalide dans ids : « ../m2 »");
        assert!(core.db().get_meeting("m1").unwrap().is_some(), "nothing deleted");

        let asked = json!({ "ids": ["m1", "live", "m2", "gone"] });
        let preview = dispatch(&core, "preview_delete_meetings", asked.clone()).await.unwrap();
        assert_eq!(preview["deleted"], json!(["m1", "m2"]));
        assert_eq!(
            preview["skipped"],
            json!([
                { "id": "live", "title": "Revue live", "reason": "live" },
                { "id": "gone", "title": null, "reason": "not_found" },
            ])
        );
        assert!(core.db().get_meeting("m1").unwrap().is_some(), "the preview deletes nothing");
        assert_eq!(dispatch(&core, "delete_meetings", asked).await.unwrap(), preview);
        assert!(core.db().get_meeting("m1").unwrap().is_none() && core.db().get_meeting("live").unwrap().is_some());

        let p = core.create_project("Nova").unwrap().project.id;
        core.set_meeting_project("live", Some(p)).unwrap();
        let with = json!({ "ids": [p], "deleteMeetings": true });
        let preview = dispatch(&core, "preview_delete_projects", with.clone()).await.unwrap();
        assert_eq!(preview, json!({ "deleted": [], "skipped": [{ "id": p, "title": "Nova", "reason": "live" }], "meetings": 0 }));
        assert_eq!(dispatch(&core, "delete_projects", with).await.unwrap(), preview);
        let out = dispatch(&core, "delete_projects", json!({ "ids": [p] })).await.unwrap();
        assert_eq!(out, json!({ "deleted": [p], "skipped": [], "meetings": 1 }), "detached by default");
        assert_eq!(core.db().get_meeting("live").unwrap().unwrap().project_id, None);
    }

    /// The arguments `types.ts` types as `ShareSelection` are not serialized by a core type, so
    /// the samples of `tests/api_samples.rs` are checked here by having the core read them.
    #[tokio::test]
    async fn the_share_selection_samples_are_accepted() {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let samples: Value = serde_json::from_str(include_str!("../../../fixtures/api/samples.json")).unwrap();
        let selections = samples["ShareSelection"].as_array().unwrap();
        assert_eq!(selections.len(), 2, "meetings and projects");
        for args in selections {
            let share = dispatch(&core, "preview_share_selection", args.clone()).await.unwrap();
            assert_eq!(share["left_out"].as_array().map(Vec::len), Some(1), "{args}: the ids were read");
        }
    }

    #[tokio::test]
    async fn errors_are_typed_and_localized() {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut s = core.settings();
        s.profile.language = "en".into();
        core.save_settings(s).unwrap();
        let err = dispatch(&core, "get_meeting", json!({ "id": 42 })).await.unwrap_err();
        assert!(matches!(&err, ApiError::InvalidArgument(m) if m.starts_with("invalid argument “id”")), "{err}");
        let err = dispatch(&core, "set_action_status", json!({ "id": 1, "status": "maybe" })).await.unwrap_err();
        assert!(matches!(err, ApiError::InvalidArgument(_)), "{err}");
        let err = dispatch(&core, "get_meeting", json!({ "id": "absent" })).await.unwrap_err();
        assert_eq!(err, ApiError::Failed("meeting not found".into()));
        let err = dispatch(&core, "nope", Value::Null).await.unwrap_err();
        assert_eq!(err, ApiError::UnknownCommand { command: "nope".into(), message: "unknown command: nope".into() });
    }

    /// An unknown id gets a translated "not found", not SQLite's text, and an empty title or note
    /// is refused (#205).
    #[tokio::test]
    async fn unknown_ids_and_empty_texts_are_refused_in_the_interface_language() {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut s = core.settings();
        s.profile.language = "en".into();
        core.save_settings(s).unwrap();
        let failed = |m: &str| ApiError::Failed(m.into());
        for (cmd, args, expected) in [
            ("add_note", json!({ "meetingId": "absent", "text": "Relire le devis" }), "meeting not found"),
            ("rename_speaker", json!({ "meetingId": "absent", "label": "Eux-1", "displayName": "Lena" }), "meeting not found"),
            ("rename_meeting", json!({ "id": "absent", "title": "Point Nova" }), "meeting not found"),
            ("update_connector", json!({ "id": 999, "useLive": true, "useCorrelation": true }), "connector not found"),
            (
                "update_repo",
                json!({ "repo": { "id": 999, "label": "nova", "path": "/tmp/nova", "use_live": true, "use_correlation": true, "exclude_globs": "" } }),
                "repository not found",
            ),
        ] {
            assert_eq!(dispatch(&core, cmd, args).await.unwrap_err(), failed(expected), "{cmd}");
        }

        let mut m = crate::model::Meeting {
            id: "m".into(),
            title: Some("Point Nova".into()),
            title_source: Some("call_window".into()),
            started_at: "2026-11-30T10:00:00+01:00".into(),
            ended_at: None,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        };
        core.db().insert_meeting(&m).unwrap();
        let err = dispatch(&core, "rename_meeting", json!({ "id": "m", "title": "  " })).await.unwrap_err();
        assert_eq!(err, failed("the title is empty"));
        let err = dispatch(&core, "add_note", json!({ "meetingId": "m", "text": " " })).await.unwrap_err();
        assert_eq!(err, failed("the note is empty"));
        m = core.db().get_meeting("m").unwrap().unwrap();
        assert_eq!((m.title.as_deref(), m.title_source.as_deref()), (Some("Point Nova"), Some("call_window")), "unchanged");

        let nova = core.db().add_repo("/tmp/nova", "nova").unwrap();
        let orion = core.db().add_repo("/tmp/orion", "orion").unwrap();
        let taken = json!({ "repo": { "id": orion.id, "label": "orion", "path": nova.path, "use_live": true, "use_correlation": true, "exclude_globs": "" } });
        let err = dispatch(&core, "update_repo", taken).await.unwrap_err();
        assert_eq!(err, failed("this folder is already in the repository list"));
        let renamed = json!({ "repo": { "id": orion.id, "label": "Orion", "path": orion.path, "use_live": false, "use_correlation": true, "exclude_globs": "" } });
        assert_eq!(dispatch(&core, "update_repo", renamed).await.unwrap()["label"], "Orion");
    }
}
