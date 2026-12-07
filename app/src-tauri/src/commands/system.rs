//! Updates, windows, diagnosis, permissions and data deletion.

use super::{R, e, er, main_window_only};
use crate::AppState;
use steno_core::doctor::DoctorItem;
use tauri::{AppHandle, State};

#[tauri::command(async)]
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
/// Asynchronous: the restart waits for the core to wind down on Tauri's runtime, as "Quit
/// Sténo" does (`crate::restart`); the answer comes back before the app restarts.
#[tauri::command]
pub(crate) async fn restart_app(window: tauri::WebviewWindow, app: AppHandle, st: State<'_, AppState>) -> R<()> {
    main_window_only(&window)?;
    if st.core.db().live_meeting().map_err(er)?.is_some() {
        return Err(e("une réunion est en cours : redémarrez après la réunion"));
    }
    crate::restart(&app);
    Ok(())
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

/// The main window's page has changes the user has not saved (Settings), or no longer does: the
/// window is then kept while hidden (`windows.rs`). Synchronous, so that "on" then "off" apply in
/// the order they were sent.
#[tauri::command]
pub(crate) fn set_unsaved_changes(window: tauri::WebviewWindow, on: bool) -> R<()> {
    main_window_only(&window)?;
    crate::windows::set_unsaved_changes(on);
    Ok(())
}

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

/// Off the UI thread: on Linux, reading the sound server state runs `pactl`.
#[tauri::command]
pub(crate) async fn get_permissions(st: State<'_, AppState>) -> R<steno_core::permissions::Permissions> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.permissions()).await.map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub(crate) fn request_permission(window: tauri::WebviewWindow, st: State<'_, AppState>, kind: String) -> R<()> {
    main_window_only(&window)?;
    st.core.request_permission(&kind).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn open_permission_settings(window: tauri::WebviewWindow, st: State<'_, AppState>, kind: String) -> R<()> {
    main_window_only(&window)?;
    st.core.open_permission_settings(&kind).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn complete_onboarding(window: tauri::WebviewWindow, st: State<'_, AppState>) -> R<()> {
    main_window_only(&window)?;
    st.core.complete_onboarding().map_err(er)
}

#[tauri::command]
pub(crate) fn log_ui_error(message: String) {
    steno_core::core::log_ui_error(&message);
}
