//! Projects.

use super::{R, er, main_window_only};
use crate::AppState;
use steno_core::model::*;
use tauri::State;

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
