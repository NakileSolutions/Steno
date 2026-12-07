//! Listening and requests.

use super::{R, e, er, main_window_only};
use crate::AppState;
use steno_core::events::LiveState;
use steno_core::model::{Meeting, Request, RequestScope};
use tauri::State;

#[tauri::command(async)]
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

#[tauri::command(async)]
pub(crate) fn take_stop_prompt(window: tauri::WebviewWindow, st: State<'_, AppState>) -> R<Option<String>> {
    main_window_only(&window)?;
    st.core.take_stop_prompt().map_err(er)
}

/// Listens to the meeting just stopped again, asked from the main window.
#[tauri::command]
pub(crate) async fn resume_stopped_meeting(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<Meeting> {
    main_window_only(&window)?;
    st.core.resume_stopped_meeting(&id).await.map_err(er)
}

#[tauri::command(async)]
pub(crate) fn pause_meeting(st: State<'_, AppState>) -> R<()> {
    st.core.pause_meeting(true).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn resume_meeting(st: State<'_, AppState>) -> R<()> {
    st.core.pause_meeting(false).map_err(er)
}

#[tauri::command]
pub(crate) fn set_aside(st: State<'_, AppState>, on: bool) {
    st.core.set_aside(on);
}

#[tauri::command(async)]
pub(crate) fn set_live_confidential(st: State<'_, AppState>, on: bool) -> R<()> {
    st.core.set_live_confidential(on).map_err(er)
}

#[tauri::command]
pub(crate) fn set_mic_muted(st: State<'_, AppState>, on: bool) {
    st.core.set_mic_muted(on);
}

#[tauri::command(async)]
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

#[tauri::command(async)]
pub(crate) fn ask_history(window: tauri::WebviewWindow, st: State<'_, AppState>, query: String, project_id: Option<i64>) -> R<Request> {
    main_window_only(&window)?;
    st.core.ask_history_in(&query, "text", RequestScope::asked(project_id)).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn cancel_request(st: State<'_, AppState>, id: String) -> R<()> {
    st.core.cancel_request(&id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn recent_requests(st: State<'_, AppState>, limit: i64) -> R<Vec<Request>> {
    st.core.recent_requests(limit.clamp(1, 200)).map_err(er)
}
