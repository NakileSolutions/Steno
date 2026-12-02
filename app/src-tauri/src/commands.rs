//! Commandes Tauri : l'API de docs/contracts.md §5, branchée sur `steno-core`.

use crate::AppState;
use serde::Serialize;
use steno_core::doctor::DoctorItem;
use steno_core::events::LiveState;
use steno_core::model::*;
use steno_core::settings::Settings;
use steno_core::wake::check::WakeCheck;
use steno_core::wake::variants::VariantCheck;
use tauri::{AppHandle, State};

type R<T> = Result<T, String>;

/// Cœur de l'app, pour lire la langue des réglages au moment de traduire une erreur.
static CORE: std::sync::OnceLock<steno_core::core::Core> = std::sync::OnceLock::new();

/// Branche la traduction des erreurs des commandes sur les réglages du cœur.
pub(crate) fn init(core: &steno_core::core::Core) {
    let _ = CORE.set(core.clone());
}

/// Erreur rendue à l'interface, dans la langue des réglages.
fn e(err: impl std::fmt::Display) -> String {
    let s = format!("{err:#}");
    tracing::warn!("commande en échec : {s}");
    match CORE.get() {
        Some(core) => steno_core::i18n_messages::localize(core.settings().lang(), &s),
        None => s,
    }
}

fn er(err: anyhow::Error) -> String {
    e(format!("{err:#}"))
}

/// Commands that change data, export, save or administer: reserved for the main window. The
/// menu bar panel (`#/tray`) only reads the state and calls the listening commands, `ask` on
/// the live meeting, `cancel_request`, `recent_requests` and `open_main`.
fn main_window_only(window: &tauri::WebviewWindow) -> R<()> {
    if window.label() == "main" { Ok(()) } else { Err(e("commande réservée à la fenêtre principale de Sténo")) }
}

// ------------------------------------------------------------------ direct

#[tauri::command]
pub(crate) fn live_state(st: State<'_, AppState>) -> LiveState {
    st.core.live_state()
}

#[tauri::command]
pub(crate) async fn start_meeting(
    st: State<'_, AppState>,
    title: Option<String>,
    in_person: Option<bool>,
    project_id: Option<i64>,
) -> R<Meeting> {
    st.core.start_meeting_in(title, in_person.unwrap_or(false), project_id).await.map_err(er)
}

#[tauri::command]
pub(crate) async fn stop_meeting(st: State<'_, AppState>) -> R<()> {
    st.core.stop_meeting().await.map_err(er)
}

#[tauri::command]
pub(crate) fn set_aside(st: State<'_, AppState>, on: bool) {
    st.core.set_aside(on);
}

#[tauri::command]
pub(crate) fn set_live_confidential(st: State<'_, AppState>, on: bool) -> R<()> {
    st.core.set_live_confidential(on).map_err(er)
}

#[tauri::command]
pub(crate) fn ask(window: tauri::WebviewWindow, st: State<'_, AppState>, query: String, meeting_id: Option<String>) -> R<Request> {
    // Menu bar panel: the live meeting only (« note que… » writes to it).
    if window.label() != "main" && meeting_id.is_some() {
        let live = st.core.db().live_meeting().map_err(er)?.map(|m| m.id);
        if live != meeting_id {
            return Err(e("commande réservée à la fenêtre principale de Sténo"));
        }
    }
    st.core.ask(&query, meeting_id.as_deref(), "text").map_err(er)
}

#[tauri::command]
pub(crate) fn ask_history(window: tauri::WebviewWindow, st: State<'_, AppState>, query: String, project_id: Option<i64>) -> R<Request> {
    main_window_only(&window)?;
    st.core.ask_history_in(&query, "text", project_id).map_err(er)
}

#[tauri::command]
pub(crate) fn cancel_request(st: State<'_, AppState>, id: String) -> R<()> {
    st.core.cancel_request(&id).map_err(er)
}

#[tauri::command]
pub(crate) fn recent_requests(st: State<'_, AppState>, limit: i64) -> R<Vec<Request>> {
    st.core.recent_requests(limit.clamp(1, 200)).map_err(er)
}

// ------------------------------------------------------------------ réunions

#[tauri::command]
pub(crate) fn list_meetings(st: State<'_, AppState>, filter: Option<MeetingFilter>) -> R<Vec<MeetingSummary>> {
    st.core.db().list_meetings(&filter.unwrap_or_default()).map_err(er)
}

#[tauri::command]
pub(crate) fn get_meeting(st: State<'_, AppState>, id: String) -> R<MeetingDetail> {
    st.core.db().meeting_detail(&id).map_err(er)?.ok_or_else(|| e("réunion introuvable"))
}

#[tauri::command]
pub(crate) fn get_transcript(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String, include_private: bool) -> R<Vec<Segment>> {
    if include_private {
        main_window_only(&window)?;
    }
    st.core.db().segments(&id, include_private, true).map_err(er)
}

#[tauri::command]
pub(crate) fn get_report_version(st: State<'_, AppState>, id: String, version: i64) -> R<Report> {
    st.core.db().get_report_version(&id, version).map_err(er)?.ok_or_else(|| e("version introuvable"))
}

#[tauri::command]
pub(crate) fn rename_meeting(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String, title: String) -> R<()> {
    main_window_only(&window)?;
    st.core.rename_meeting(&id, &title).map_err(er)
}

#[tauri::command]
pub(crate) fn set_confidential(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String, on: bool) -> R<()> {
    main_window_only(&window)?;
    st.core.set_confidential(&id, on).map_err(er)
}

#[tauri::command]
pub(crate) fn delete_meeting(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<()> {
    main_window_only(&window)?;
    st.core.delete_meeting(&id).map_err(er)
}

#[tauri::command]
pub(crate) fn rename_speaker(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    meeting_id: String,
    label: String,
    display_name: String,
) -> R<()> {
    main_window_only(&window)?;
    st.core.db().rename_speaker(&meeting_id, &label, &display_name).map_err(er)
}

#[tauri::command]
pub(crate) fn add_note(window: tauri::WebviewWindow, st: State<'_, AppState>, meeting_id: String, text: String) -> R<Note> {
    main_window_only(&window)?;
    st.core.add_note(&meeting_id, &text).map_err(er)
}

#[tauri::command]
pub(crate) fn update_note(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64, text: String) -> R<()> {
    main_window_only(&window)?;
    st.core.db().update_note(id, &text).map_err(er)
}

#[tauri::command]
pub(crate) fn delete_note(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.db().delete_note(id).map_err(er)
}

#[tauri::command]
pub(crate) fn regenerate_report(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<()> {
    main_window_only(&window)?;
    st.core.regenerate_report(&id).map_err(er)
}

#[tauri::command]
pub(crate) fn get_meeting_context(st: State<'_, AppState>, id: String) -> R<steno_core::context::MeetingContext> {
    st.core.meeting_context(&id).map_err(er)
}

#[tauri::command]
pub(crate) fn set_meeting_context(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: String,
    text: String,
    template: Option<String>,
) -> R<steno_core::context::MeetingContext> {
    main_window_only(&window)?;
    st.core.set_meeting_context(&id, &text, template.as_deref()).map_err(er)
}

/// Extraction du texte (PDF, classeurs) hors du fil principal.
#[tauri::command]
pub(crate) async fn add_context_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: String,
    name: String,
    data: String,
) -> R<steno_core::context::ContextFile> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.add_context_file(&id, &name, &data)).await.map_err(|e| e.to_string())?.map_err(er)
}

#[tauri::command]
pub(crate) fn delete_context_file(window: tauri::WebviewWindow, st: State<'_, AppState>, file_id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.delete_context_file(file_id).map_err(er)
}

#[tauri::command]
pub(crate) async fn upcoming(st: State<'_, AppState>, days: Option<i64>) -> R<steno_core::planning::Upcoming> {
    st.core.upcoming(days.unwrap_or(7)).await.map_err(er)
}

#[tauri::command]
pub(crate) fn plan_meeting(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    title: String,
    scheduled_at: String,
    event_id: Option<String>,
) -> R<Meeting> {
    main_window_only(&window)?;
    st.core.plan_meeting(&title, &scheduled_at, event_id.as_deref()).map_err(er)
}

#[tauri::command]
pub(crate) async fn start_planned(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: String,
    in_person: Option<bool>,
) -> R<Meeting> {
    main_window_only(&window)?;
    st.core.start_planned(&id, in_person.unwrap_or(false)).await.map_err(er)
}

#[tauri::command]
pub(crate) fn get_participants(st: State<'_, AppState>, id: String) -> R<Vec<steno_core::planning::Participant>> {
    st.core.participants(&id).map_err(er)
}

#[tauri::command]
pub(crate) fn set_participants(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: String,
    participants: Vec<steno_core::planning::Participant>,
) -> R<Vec<steno_core::planning::Participant>> {
    main_window_only(&window)?;
    st.core.set_participants(&id, &participants).map_err(er)
}

#[tauri::command]
pub(crate) async fn prepare_questions(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<Vec<String>> {
    main_window_only(&window)?;
    st.core.prepare_questions(&id).await.map_err(er)
}

#[tauri::command]
pub(crate) async fn prepare_apply(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: String,
    answers: Vec<steno_core::planning::PrepAnswer>,
) -> R<steno_core::context::MeetingContext> {
    main_window_only(&window)?;
    st.core.prepare_apply(&id, &answers).await.map_err(er)
}

#[tauri::command]
pub(crate) fn get_update_status(st: State<'_, AppState>) -> steno_core::updates::UpdateStatus {
    st.core.update_status()
}

#[tauri::command]
pub(crate) async fn check_update(st: State<'_, AppState>) -> R<steno_core::updates::UpdateStatus> {
    st.core.check_update().await.map_err(er)
}

/// Asynchrone : l'installation est lancée sur le moteur de Tauri (une commande synchrone
/// tourne sur le fil principal, sans moteur asynchrone).
#[tauri::command]
pub(crate) async fn install_update(window: tauri::WebviewWindow, st: State<'_, AppState>, prebuilt: Option<bool>) -> R<()> {
    main_window_only(&window)?;
    st.core.install_update(prebuilt.unwrap_or(false)).map_err(er)
}

/// Redémarre l'app (nouvelle version installée par `make install`).
#[tauri::command]
pub(crate) fn restart_app(window: tauri::WebviewWindow, app: AppHandle, st: State<'_, AppState>) -> R<()> {
    main_window_only(&window)?;
    if st.core.db().live_meeting().map_err(er)?.is_some() {
        return Err(e("une réunion est en cours : redémarrez après la réunion"));
    }
    crate::shutdown_core(&app);
    app.restart();
}

#[tauri::command]
pub(crate) fn report_now(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<()> {
    main_window_only(&window)?;
    st.core.report_now(&id).map_err(er)
}

#[tauri::command]
pub(crate) async fn retry_with_agent(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String, agent: String) -> R<()> {
    main_window_only(&window)?;
    st.core.retry_with_agent(&id, &agent).await.map_err(er)
}

#[tauri::command]
pub(crate) fn list_report_templates(st: State<'_, AppState>) -> Vec<steno_core::report::Template> {
    st.core.report_templates()
}

#[tauri::command]
pub(crate) async fn steno_skill_status(st: State<'_, AppState>) -> R<steno_core::agents::skill::SkillStatus> {
    Ok(st.core.steno_skill_status().await)
}

#[tauri::command]
pub(crate) async fn install_steno_skill(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
) -> R<steno_core::agents::skill::SkillStatus> {
    main_window_only(&window)?;
    st.core.install_steno_skill().await.map_err(er)
}

#[tauri::command]
pub(crate) async fn template_from_example(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    example: String,
) -> R<steno_core::report::TemplateDraft> {
    main_window_only(&window)?;
    st.core.template_from_example(&example).await.map_err(er)
}

#[tauri::command]
pub(crate) fn correlate(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<()> {
    main_window_only(&window)?;
    st.core.correlate(&id).map_err(er)
}

#[tauri::command]
pub(crate) fn export_meeting(st: State<'_, AppState>, id: String, format: Option<String>) -> R<String> {
    st.core.export_meeting_as(&id, format.as_deref().unwrap_or("markdown")).map_err(er)
}

/// Fenêtre « Enregistrer sous… » puis écriture de l'export ; chemin choisi, ou null si annulé.
#[tauri::command]
pub(crate) async fn save_export(
    window: tauri::WebviewWindow,
    app: AppHandle,
    st: State<'_, AppState>,
    id: String,
    format: String,
) -> R<Option<String>> {
    main_window_only(&window)?;
    use tauri_plugin_dialog::DialogExt;
    let name = st.core.export_file_name(&id, &format).map_err(er)?;
    let ext = steno_core::export::extension(&format).map_err(er)?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let title = steno_core::i18n::tr(st.core.settings().lang(), "Enregistrer l'export", "Save export");
    let mut dialog = app.dialog().file().set_title(title).set_file_name(name);
    // Ouvert sur Téléchargements par défaut (dossier XDG sous Linux ; macOS retient ensuite le
    // dernier dossier choisi).
    if let Some(dl) = dirs::download_dir().filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(dl);
    }
    dialog.add_filter(ext.to_uppercase(), &[ext]).save_file(move |f| {
        let _ = tx.send(f);
    });
    let Some(path) = rx.await.map_err(e)?.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    st.core.write_export(&id, &format, &path).map_err(er)?;
    Ok(Some(path.display().to_string()))
}

/// The meeting as a `.steno` file, in base64 (written off the main thread). Gives the meeting its
/// share id the first time: main window only.
#[tauri::command]
pub(crate) async fn export_meeting_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: String,
    transcript: Option<bool>,
) -> R<String> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        core.export_meeting_file(&id, transcript.unwrap_or(false)).map(|b| steno_core::share::encode_base64(&b))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(er)
}

/// What a `.steno` file (base64) holds, read off the main thread; writes nothing.
#[tauri::command]
pub(crate) async fn inspect_meeting_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    data: String,
) -> R<steno_core::share::SharePreview> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || steno_core::share::decode_base64(&data).and_then(|b| core.inspect_meeting_file(&b)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(er)
}

/// Imports a `.steno` file (base64), off the main thread.
#[tauri::command]
pub(crate) async fn import_meeting_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    data: String,
    project_id: Option<i64>,
    confidential: Option<bool>,
    update: Option<bool>,
) -> R<steno_core::share::ImportOutcome> {
    main_window_only(&window)?;
    let core = st.core.clone();
    let options =
        steno_core::share::ImportOptions { project_id, confidential: confidential.unwrap_or(false), update: update.unwrap_or(false) };
    tauri::async_runtime::spawn_blocking(move || {
        steno_core::share::decode_base64(&data).and_then(|b| core.import_meeting_file(&b, &options))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(er)
}

/// Impression de la fenêtre principale (« Enregistrer au format PDF » dans la fenêtre système).
#[tauri::command]
pub(crate) fn print_window(window: tauri::WebviewWindow) -> R<()> {
    window.print().map_err(e)
}

/// Shows the main window (and the Dock icon) and opens `route` in it. Called by the menu bar
/// panel, which cannot change the app's activation policy on its own.
#[tauri::command]
pub(crate) fn open_main(app: AppHandle, route: Option<String>) {
    crate::tray::show_main(&app, route.as_deref());
}

#[tauri::command]
pub(crate) fn search(st: State<'_, AppState>, query: String, project_id: Option<i64>) -> R<Vec<SearchHit>> {
    st.core.db().search_in(&query, 100, project_id).map_err(er)
}

#[tauri::command]
pub(crate) fn list_actions(st: State<'_, AppState>, filter: Option<ActionFilter>) -> R<Vec<Action>> {
    st.core.db().list_actions(&filter.unwrap_or_default()).map_err(er)
}

#[tauri::command]
pub(crate) fn set_action_status(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64, status: String) -> R<()> {
    main_window_only(&window)?;
    if status != "open" && status != "done" {
        return Err(e("statut inconnu"));
    }
    st.core.db().set_action_status(id, &status).map_err(er)
}

#[tauri::command]
pub(crate) fn list_decisions(st: State<'_, AppState>, since: Option<String>, project_id: Option<i64>) -> R<Vec<Decision>> {
    st.core.db().list_decisions(since.as_deref(), project_id).map_err(er)
}

// ------------------------------------------------------------------ projets

#[tauri::command]
pub(crate) fn list_projects(st: State<'_, AppState>, include_archived: Option<bool>) -> R<Vec<ProjectSummary>> {
    st.core.list_projects(include_archived.unwrap_or(false)).map_err(er)
}

#[tauri::command]
pub(crate) fn get_project(st: State<'_, AppState>, id: i64) -> R<ProjectDetail> {
    st.core.project_detail(id).map_err(er)
}

#[tauri::command]
pub(crate) fn create_project(window: tauri::WebviewWindow, st: State<'_, AppState>, name: String) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.create_project(&name).map_err(er)
}

#[tauri::command]
pub(crate) fn update_project(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: i64,
    name: String,
    context: Option<String>,
    template: Option<String>,
    language: Option<String>,
) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.update_project(id, &name, context.as_deref(), template.as_deref(), language.as_deref()).map_err(er)
}

#[tauri::command]
pub(crate) fn set_project_archived(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64, on: bool) -> R<()> {
    main_window_only(&window)?;
    st.core.set_project_archived(id, on).map_err(er)
}

/// Deleting the meetings too removes their folders: off the main thread.
#[tauri::command]
pub(crate) async fn delete_project(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64, delete_meetings: Option<bool>) -> R<()> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.delete_project(id, delete_meetings.unwrap_or(false)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(er)
}

/// Extraction du texte (PDF, classeurs) hors du fil principal.
#[tauri::command]
pub(crate) async fn add_project_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: i64,
    name: String,
    data: String,
) -> R<ProjectFile> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.add_project_file(id, &name, &data)).await.map_err(|e| e.to_string())?.map_err(er)
}

#[tauri::command]
pub(crate) fn delete_project_file(window: tauri::WebviewWindow, st: State<'_, AppState>, file_id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.delete_project_file(file_id).map_err(er)
}

#[tauri::command]
pub(crate) fn list_project_reports(st: State<'_, AppState>, id: i64) -> R<Vec<ProjectReport>> {
    st.core.project_reports(id).map_err(er)
}

#[tauri::command]
pub(crate) fn suggest_projects(st: State<'_, AppState>) -> R<Vec<ProjectSuggestion>> {
    st.core.suggest_projects().map_err(er)
}

#[tauri::command]
pub(crate) fn set_meetings_project(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    meeting_ids: Vec<String>,
    project_id: Option<i64>,
) -> R<usize> {
    main_window_only(&window)?;
    st.core.set_meetings_project(&meeting_ids, project_id).map_err(er)
}

#[tauri::command]
pub(crate) fn set_project_settings(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: i64,
    settings: ProjectSettings,
) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.set_project_settings(id, &settings).map_err(er)
}

#[tauri::command]
pub(crate) fn export_project(st: State<'_, AppState>, id: i64) -> R<String> {
    st.core.export_project(id).map_err(er)
}

#[tauri::command]
pub(crate) fn merge_projects(window: tauri::WebviewWindow, st: State<'_, AppState>, from: i64, into: i64) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.merge_projects(from, into).map_err(er)
}

/// Read-only.
#[tauri::command]
pub(crate) fn export_project_markdown(st: State<'_, AppState>, id: i64) -> R<String> {
    st.core.export_project_markdown(id).map_err(er)
}

#[tauri::command]
pub(crate) fn import_project(window: tauri::WebviewWindow, st: State<'_, AppState>, toml: String) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.import_project(&toml).map_err(er)
}

#[tauri::command]
pub(crate) fn check_project_actions(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.check_project_actions(id).map_err(er)
}

#[tauri::command]
pub(crate) fn refresh_project_status(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.refresh_project_status(id).map_err(er)
}

#[tauri::command]
pub(crate) fn apply_context_proposal(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: i64,
    proposal: Option<String>,
) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.apply_context_proposal(id, proposal.as_deref()).map_err(er)
}

#[tauri::command]
pub(crate) fn dismiss_context_proposal(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.dismiss_context_proposal(id).map_err(er)
}

#[tauri::command]
pub(crate) fn link_calendar_series(window: tauri::WebviewWindow, st: State<'_, AppState>, meeting_id: String, link: bool) -> R<usize> {
    main_window_only(&window)?;
    st.core.link_calendar_series(&meeting_id, link).map_err(er)
}

#[tauri::command]
pub(crate) fn unlink_calendar_series(window: tauri::WebviewWindow, st: State<'_, AppState>, series: String) -> R<()> {
    main_window_only(&window)?;
    st.core.unlink_calendar_series(&series).map_err(er)
}

/// Read-only.
#[tauri::command]
pub(crate) fn project_brief(st: State<'_, AppState>, id: i64, meeting_id: Option<String>) -> R<ProjectBrief> {
    st.core.project_brief(id, meeting_id.as_deref()).map_err(er)
}

#[tauri::command]
pub(crate) fn restore_decision(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.restore_decision(id).map_err(er)
}

#[tauri::command]
pub(crate) fn dismiss_action_check(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.dismiss_action_check(id).map_err(er)
}

/// Read-only: also called by the menu bar panel before it starts listening.
#[tauri::command]
pub(crate) fn suggest_project(st: State<'_, AppState>, title: Option<String>, meeting_id: Option<String>) -> R<Option<i64>> {
    st.core.suggest_project(title.as_deref(), meeting_id.as_deref()).map_err(er)
}

#[tauri::command]
pub(crate) fn dismiss_project_suggestion(window: tauri::WebviewWindow, st: State<'_, AppState>, key: String) -> R<()> {
    main_window_only(&window)?;
    st.core.dismiss_project_suggestion(&key).map_err(er)
}

#[tauri::command]
pub(crate) fn set_meeting_project(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    meeting_id: String,
    project_id: Option<i64>,
) -> R<()> {
    main_window_only(&window)?;
    st.core.set_meeting_project(&meeting_id, project_id).map_err(er)
}

// ------------------------------------------------------------------ réglages

#[tauri::command]
pub(crate) fn get_settings(st: State<'_, AppState>) -> Settings {
    st.core.settings()
}

#[tauri::command]
pub(crate) fn save_settings(window: tauri::WebviewWindow, app: AppHandle, st: State<'_, AppState>, settings: Settings) -> R<Settings> {
    main_window_only(&window)?;
    let s = st.core.save_settings(settings).map_err(er)?;
    crate::shortcuts::register(&app, &st.core);
    crate::apply_theme(&app, &s.profile.theme);
    Ok(s)
}

#[tauri::command]
pub(crate) fn export_settings(window: tauri::WebviewWindow, st: State<'_, AppState>) -> R<String> {
    main_window_only(&window)?;
    st.core.export_settings().map_err(er)
}

#[tauri::command]
pub(crate) fn import_settings(window: tauri::WebviewWindow, app: AppHandle, st: State<'_, AppState>, toml: String) -> R<Settings> {
    main_window_only(&window)?;
    let s = st.core.import_settings(&toml).map_err(er)?;
    crate::shortcuts::register(&app, &st.core);
    crate::apply_theme(&app, &s.profile.theme);
    Ok(s)
}

#[tauri::command]
pub(crate) async fn detect_agents(st: State<'_, AppState>) -> R<Vec<steno_core::agents::AgentInfo>> {
    Ok(st.core.detect_agents().await)
}

#[derive(Serialize)]
pub(crate) struct TestAgentResult {
    ok: bool,
    message: String,
    duration_ms: u128,
}

#[tauri::command]
pub(crate) fn list_audio_devices(st: State<'_, AppState>) -> steno_core::sidecar::AudioDevices {
    st.core.audio_devices()
}

#[tauri::command]
pub(crate) async fn list_models(st: State<'_, AppState>, provider: String) -> R<Vec<steno_core::agents::ModelInfo>> {
    st.core.list_models(&provider).await.map_err(er)
}

#[tauri::command]
pub(crate) async fn test_agent(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    provider: String,
    model: Option<String>,
    effort: Option<String>,
) -> R<TestAgentResult> {
    main_window_only(&window)?;
    let (ok, message, duration_ms) = st.core.test_agent_with(&provider, model, effort).await.map_err(er)?;
    Ok(TestAgentResult { ok, message, duration_ms })
}

#[tauri::command]
pub(crate) fn list_connectors(st: State<'_, AppState>) -> R<Vec<Connector>> {
    st.core.list_connectors().map_err(er)
}

#[tauri::command]
pub(crate) async fn refresh_connectors(window: tauri::WebviewWindow, st: State<'_, AppState>) -> R<Vec<Connector>> {
    main_window_only(&window)?;
    st.core.refresh_connectors().await.map_err(er)
}

#[tauri::command]
pub(crate) fn update_connector(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: i64,
    use_live: bool,
    use_correlation: bool,
) -> R<Connector> {
    main_window_only(&window)?;
    st.core.db().update_connector(id, use_live, use_correlation).map_err(er)
}

#[tauri::command]
pub(crate) fn list_repos(st: State<'_, AppState>) -> R<Vec<Repo>> {
    st.core.db().list_repos().map_err(er)
}

#[tauri::command]
pub(crate) fn add_repo(window: tauri::WebviewWindow, st: State<'_, AppState>, path: String, label: Option<String>) -> R<Repo> {
    main_window_only(&window)?;
    let p = std::path::Path::new(&path);
    if !p.is_dir() {
        return Err(e(format!("dossier introuvable : {path}")));
    }
    let abs = p.canonicalize().map_err(e)?;
    let label =
        label.filter(|l| !l.trim().is_empty()).or_else(|| abs.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_default();
    st.core.db().add_repo(&abs.display().to_string(), &label).map_err(er)
}

#[tauri::command]
pub(crate) fn update_repo(window: tauri::WebviewWindow, st: State<'_, AppState>, repo: Repo) -> R<Repo> {
    main_window_only(&window)?;
    st.core.db().update_repo(&repo).map_err(er)
}

#[tauri::command]
pub(crate) fn remove_repo(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.db().remove_repo(id).map_err(er)
}

#[tauri::command]
pub(crate) async fn pick_folder(window: tauri::WebviewWindow, app: AppHandle) -> R<Option<String>> {
    main_window_only(&window)?;
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title("Choisir un dépôt").pick_folder(move |f| {
        let _ = tx.send(f);
    });
    let f = rx.await.map_err(e)?;
    Ok(f.and_then(|p| p.into_path().ok()).map(|p| p.display().to_string()))
}

// ------------------------------------------------------------------ voix

#[tauri::command]
pub(crate) fn check_wake_word(st: State<'_, AppState>, word: String, strict: bool) -> R<WakeCheck> {
    st.core.check_wake_word(&word, strict).map_err(er)
}

#[tauri::command]
pub(crate) fn generate_variants(st: State<'_, AppState>, word: String) -> VariantCheck {
    st.core.generate_variants(&word)
}

#[tauri::command]
pub(crate) fn check_variants(st: State<'_, AppState>, word: String, variants: Vec<String>) -> VariantCheck {
    st.core.check_variants(&word, &variants)
}

#[derive(Serialize)]
pub(crate) struct WakeDetect {
    detected: bool,
    intent: Option<String>,
    query: Option<String>,
}

#[tauri::command]
pub(crate) fn wake_detect(st: State<'_, AppState>, text: String) -> WakeDetect {
    match st.core.wake_detect(&text) {
        Some(d) => WakeDetect { detected: true, intent: Some(d.intent.as_str().into()), query: Some(d.query) },
        None => WakeDetect { detected: false, intent: None, query: None },
    }
}

#[derive(Serialize)]
pub(crate) struct WakeText {
    text: String,
}

#[tauri::command]
pub(crate) async fn wake_test_record(window: tauri::WebviewWindow, st: State<'_, AppState>, seconds: Option<u32>) -> R<WakeText> {
    main_window_only(&window)?;
    let text = st.core.wake_test_record(seconds.unwrap_or(5)).await.map_err(er)?;
    Ok(WakeText { text })
}

// ------------------------------------------------------------------ divers

#[tauri::command]
pub(crate) async fn doctor(st: State<'_, AppState>) -> R<Vec<DoctorItem>> {
    Ok(steno_core::doctor::run(&st.core, false).await)
}

/// Removes files and rewrites the database off the UI thread.
#[tauri::command]
pub(crate) async fn delete_all_data(window: tauri::WebviewWindow, st: State<'_, AppState>) -> R<()> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.delete_all_data()).await.map_err(|e| e.to_string())?.map_err(er)
}

// ------------------------------------------------------------------ permissions (macOS) et état du son (Linux)

/// Off the UI thread: on Linux, reading the sound server state runs `pactl`.
#[tauri::command]
pub(crate) async fn get_permissions(st: State<'_, AppState>) -> R<steno_core::permissions::Permissions> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.permissions()).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn request_permission(window: tauri::WebviewWindow, st: State<'_, AppState>, kind: String) -> R<()> {
    main_window_only(&window)?;
    st.core.request_permission(&kind).map_err(er)
}

#[tauri::command]
pub(crate) fn open_permission_settings(window: tauri::WebviewWindow, st: State<'_, AppState>, kind: String) -> R<()> {
    main_window_only(&window)?;
    st.core.open_permission_settings(&kind).map_err(er)
}

#[tauri::command]
pub(crate) fn pause_meeting(st: State<'_, AppState>) -> R<()> {
    st.core.pause_meeting(true).map_err(er)
}

#[tauri::command]
pub(crate) fn resume_meeting(st: State<'_, AppState>) -> R<()> {
    st.core.pause_meeting(false).map_err(er)
}

#[tauri::command]
pub(crate) fn set_mic_muted(st: State<'_, AppState>, on: bool) {
    st.core.set_mic_muted(on);
}

#[tauri::command]
pub(crate) fn delete_segment(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.delete_segment(id).map_err(er)
}

#[tauri::command]
pub(crate) fn complete_onboarding(window: tauri::WebviewWindow, st: State<'_, AppState>) -> R<()> {
    main_window_only(&window)?;
    st.core.complete_onboarding().map_err(er)
}

#[tauri::command]
pub(crate) fn log_ui_error(message: String) {
    steno_core::core::log_ui_error(&message);
}

// ------------------------------------------------------------------ local model (summaries)

/// Read-only: what the agents of the settings can do (the local model only writes summaries).
#[tauri::command]
pub(crate) fn agent_capabilities(st: State<'_, AppState>) -> steno_core::core::AgentCapabilities {
    st.core.agent_capabilities()
}

/// Read-only (reads the model file and the machine's memory, off the main thread).
#[tauri::command]
pub(crate) async fn local_model_status(st: State<'_, AppState>) -> R<steno_core::local_model::LocalModelStatus> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.local_model_status()).await.map_err(e)
}

/// Async: the download runs on the app's runtime (progress: `steno://local-model`).
#[tauri::command]
pub(crate) async fn download_local_model(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: String,
) -> R<steno_core::local_model::LocalModelStatus> {
    main_window_only(&window)?;
    st.core.download_local_model(&id).map_err(er)
}

#[tauri::command]
pub(crate) async fn delete_local_model(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: String,
) -> R<steno_core::local_model::LocalModelStatus> {
    main_window_only(&window)?;
    st.core.delete_local_model(&id).map_err(er)
}
