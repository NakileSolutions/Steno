//! Projects.

use super::{CodedError, R, coded, e, er, main_window_only};
use crate::AppState;
use steno_core::model::*;
use tauri::{AppHandle, State};

#[tauri::command(async)]
pub(crate) fn list_projects(st: State<'_, AppState>, include_archived: Option<bool>) -> R<Vec<ProjectSummary>> {
    st.core.list_projects(include_archived.unwrap_or(false)).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn get_project(st: State<'_, AppState>, id: i64) -> R<ProjectDetail> {
    st.core.project_detail(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn create_project(window: tauri::WebviewWindow, st: State<'_, AppState>, name: String) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.create_project(&name).map_err(er)
}

#[tauri::command(async)]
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

#[tauri::command(async)]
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

/// What deleting these projects would delete and leave out; nothing is deleted.
#[tauri::command]
pub(crate) async fn preview_delete_projects(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    ids: Vec<i64>,
    delete_meetings: Option<bool>,
) -> R<steno_core::core::BulkOutcome<i64>> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.preview_delete_projects(&ids, delete_meetings.unwrap_or(false)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(er)
}

/// Deleting the meetings too removes their folders: off the main thread.
#[tauri::command]
pub(crate) async fn delete_projects(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    ids: Vec<i64>,
    delete_meetings: Option<bool>,
) -> R<steno_core::core::BulkOutcome<i64>> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.delete_projects(&ids, delete_meetings.unwrap_or(false)))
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

#[tauri::command(async)]
pub(crate) fn delete_project_file(window: tauri::WebviewWindow, st: State<'_, AppState>, file_id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.delete_project_file(file_id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn list_project_reports(st: State<'_, AppState>, id: i64) -> R<Vec<ProjectReport>> {
    st.core.project_reports(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn suggest_projects(st: State<'_, AppState>) -> R<Vec<ProjectSuggestion>> {
    st.core.suggest_projects().map_err(er)
}

#[tauri::command(async)]
pub(crate) fn set_meetings_project(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    meeting_ids: Vec<String>,
    project_id: Option<i64>,
) -> R<usize> {
    main_window_only(&window)?;
    st.core.set_meetings_project(&meeting_ids, project_id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn set_project_settings(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: i64,
    settings: ProjectSettings,
) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.set_project_settings(id, &settings).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn export_project(st: State<'_, AppState>, id: i64) -> R<String> {
    st.core.export_project(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn merge_projects(window: tauri::WebviewWindow, st: State<'_, AppState>, from: i64, into: i64) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.merge_projects(from, into).map_err(er)
}

/// Read-only.
#[tauri::command(async)]
pub(crate) fn export_project_markdown(st: State<'_, AppState>, id: i64) -> R<String> {
    st.core.export_project_markdown(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn import_project(window: tauri::WebviewWindow, st: State<'_, AppState>, toml: String) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.import_project(&toml).map_err(er)
}

/// What the project's `.steno` file would hold now (how many meetings, those left out). Read-only.
#[tauri::command(async)]
pub(crate) fn preview_project_file(st: State<'_, AppState>, id: i64) -> R<steno_core::share::ProjectFilePreview> {
    st.core.preview_project_file(id).map_err(er)
}

/// The project as a `.steno` file, in base64 (written off the main thread), with the meetings left
/// out of it; protected by `password` when there is one. Gives the project and its meetings their
/// share id the first time: main window only.
#[tauri::command]
pub(crate) async fn export_project_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: i64,
    transcript: Option<bool>,
    password: Option<String>,
) -> R<steno_core::share::EncodedProjectFile> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        core.export_project_file(id, transcript.unwrap_or(false), password.as_ref().map(|p| p.as_str()))
            .map(steno_core::share::ProjectFileExport::encoded)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(er)
}

/// "Save as…" window, then the project written as a `.steno` file by the core, protected by
/// `password` when there is one; the chosen path, or null if cancelled. The core refuses a
/// confidential project, and a password of fewer than 8 or more than 1,024 characters, once the path
/// is chosen, writing nothing.
#[tauri::command]
pub(crate) async fn save_project_file(
    window: tauri::WebviewWindow,
    app: AppHandle,
    st: State<'_, AppState>,
    id: i64,
    transcript: Option<bool>,
    password: Option<String>,
) -> R<Option<String>> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    use tauri_plugin_dialog::DialogExt;
    let name = st.core.project_file_name(id).map_err(er)?;
    // A password the core would refuse: said before the save window opens.
    if let Some(p) = &password {
        steno_core::share::crypt::check_password(p).map_err(er)?;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let title = steno_core::i18n::tr(st.core.settings().lang(), "Partager le projet en fichier Sténo", "Share the project as a Sténo file");
    let mut dialog = app.dialog().file().set_title(title).set_file_name(name);
    if let Some(dl) = dirs::download_dir().filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(dl);
    }
    dialog.add_filter("Sténo", &[steno_core::share::EXTENSION]).save_file(move |f| {
        let _ = tx.send(f);
    });
    let Some(path) = rx.await.map_err(e)?.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    let core = st.core.clone();
    let target = path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        core.write_project_file(id, transcript.unwrap_or(false), password.as_ref().map(|p| p.as_str()), &target)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(er)?;
    Ok(Some(path.display().to_string()))
}

/// Imports a `.steno` project file (base64), off the main thread (decrypted with `password` when it
/// is protected): into an existing project (`project_id`) or a new one made of its template.
#[tauri::command]
pub(crate) async fn import_project_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    data: String,
    password: Option<String>,
    project_id: Option<i64>,
    confidential: Option<bool>,
    update: Option<bool>,
) -> Result<steno_core::share::ProjectImportOutcome, CodedError> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let core = st.core.clone();
    let options = steno_core::share::ProjectImportOptions {
        target: project_id.map_or(steno_core::share::ProjectTarget::New, steno_core::share::ProjectTarget::Existing),
        confidential: confidential.unwrap_or(false),
        update: update.unwrap_or(false),
    };
    tauri::async_runtime::spawn_blocking(move || {
        steno_core::share::decode_base64(&data).and_then(|b| core.import_project_file(&b, password.as_ref().map(|p| p.as_str()), &options))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(coded)
}

#[tauri::command(async)]
pub(crate) fn check_project_actions(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.check_project_actions(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn refresh_project_status(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.refresh_project_status(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn apply_context_proposal(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: i64,
    proposal: Option<String>,
) -> R<ProjectDetail> {
    main_window_only(&window)?;
    st.core.apply_context_proposal(id, proposal.as_deref()).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn dismiss_context_proposal(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.dismiss_context_proposal(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn link_calendar_series(window: tauri::WebviewWindow, st: State<'_, AppState>, meeting_id: String, link: bool) -> R<usize> {
    main_window_only(&window)?;
    st.core.link_calendar_series(&meeting_id, link).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn unlink_calendar_series(window: tauri::WebviewWindow, st: State<'_, AppState>, series: String) -> R<()> {
    main_window_only(&window)?;
    st.core.unlink_calendar_series(&series).map_err(er)
}

/// Read-only.
#[tauri::command(async)]
pub(crate) fn project_brief(st: State<'_, AppState>, id: i64, meeting_id: Option<String>) -> R<ProjectBrief> {
    st.core.project_brief(id, meeting_id.as_deref()).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn restore_decision(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.restore_decision(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn dismiss_action_check(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.dismiss_action_check(id).map_err(er)
}

/// Read-only: also called by the menu bar panel before it starts listening.
#[tauri::command(async)]
pub(crate) fn suggest_project(st: State<'_, AppState>, title: Option<String>, meeting_id: Option<String>) -> R<Option<i64>> {
    st.core.suggest_project(title.as_deref(), meeting_id.as_deref()).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn dismiss_project_suggestion(window: tauri::WebviewWindow, st: State<'_, AppState>, key: String) -> R<()> {
    main_window_only(&window)?;
    st.core.dismiss_project_suggestion(&key).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn set_meeting_project(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    meeting_id: String,
    project_id: Option<i64>,
) -> R<()> {
    main_window_only(&window)?;
    st.core.set_meeting_project(&meeting_id, project_id).map_err(er)
}
