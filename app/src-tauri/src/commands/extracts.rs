//! Extracts of a meeting (issue #947): saved passages of a transcript, listed, renamed, deleted,
//! exported as text, Markdown or a `.steno` file. Nothing is sent anywhere: the user saves a file
//! or copies the text.

use super::{R, e, er, main_window_only};
use crate::AppState;
use steno_core::model::Extract;
use tauri::{AppHandle, State};

#[tauri::command(async)]
pub(crate) fn list_extracts(st: State<'_, AppState>, meeting_id: Option<String>, project_id: Option<i64>) -> R<Vec<Extract>> {
    st.core.list_extracts(meeting_id.as_deref(), project_id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn create_extract(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    meeting_id: String,
    segment_ids: Option<Vec<i64>>,
    note_id: Option<i64>,
    title: Option<String>,
) -> R<Extract> {
    main_window_only(&window)?;
    let ids = segment_ids.unwrap_or_default();
    if ids.len() > steno_core::db::MAX_EXTRACT_SENTENCES {
        return Err(e(format!("un extrait a au plus {} phrases", steno_core::db::MAX_EXTRACT_SENTENCES)));
    }
    st.core.create_extract(&meeting_id, &ids, note_id, title.as_deref()).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn rename_extract(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64, title: Option<String>) -> R<Extract> {
    main_window_only(&window)?;
    st.core.rename_extract(id, title.as_deref().unwrap_or_default()).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn delete_extract(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.delete_extract(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn export_extract(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64, format: Option<String>) -> R<String> {
    main_window_only(&window)?;
    st.core.export_extract(id, format.as_deref().unwrap_or("txt")).map_err(er)
}

/// The "Save as…" window, opened on Downloads, with `name` proposed and only `ext` files shown;
/// the path chosen, `None` if cancelled.
async fn save_path(app: &AppHandle, title: String, name: String, filter: &str, ext: &str) -> R<Option<std::path::PathBuf>> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().set_title(title).set_file_name(name);
    if let Some(dl) = dirs::download_dir().filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(dl);
    }
    dialog.add_filter(filter, &[ext]).save_file(move |f| {
        let _ = tx.send(f);
    });
    Ok(rx.await.map_err(e)?.and_then(|p| p.into_path().ok()))
}

/// The extract as text or Markdown, written where the user chooses ("Save as…" window); the path,
/// or `None` if cancelled.
#[tauri::command]
pub(crate) async fn save_extract(
    window: tauri::WebviewWindow,
    app: AppHandle,
    st: State<'_, AppState>,
    id: i64,
    format: String,
) -> R<Option<String>> {
    main_window_only(&window)?;
    if !steno_core::core::EXTRACT_FORMATS.contains(&format.as_str()) {
        return Err(e(format!("format d'export inconnu : {format}")));
    }
    let ext = steno_core::export::extension(&format).map_err(er)?;
    let name = st.core.extract_file_name(id, &format).map_err(er)?;
    let title = steno_core::i18n::tr(st.core.settings().lang(), "Enregistrer l'extrait", "Save the extract");
    let Some(path) = save_path(&app, title, name, &ext.to_uppercase(), ext).await? else { return Ok(None) };
    st.core.write_extract_export(id, &format, &path).map_err(er)?;
    Ok(Some(path.display().to_string()))
}

/// The extract as a `.steno` file, in base64 (written off the main thread), protected by
/// `password` when there is one. Gives the extract its share id the first time: main window only.
#[tauri::command]
pub(crate) async fn export_extract_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: i64,
    password: Option<String>,
) -> R<String> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        core.export_extract_file(id, password.as_ref().map(|p| p.as_str())).map(|b| steno_core::share::encode_base64(&b))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(er)
}

/// The extract as a `.steno` file written where the user chooses ("Save as…" window), protected by
/// `password` when there is one; the path, or `None` if cancelled.
#[tauri::command]
pub(crate) async fn save_extract_file(
    window: tauri::WebviewWindow,
    app: AppHandle,
    st: State<'_, AppState>,
    id: i64,
    password: Option<String>,
) -> R<Option<String>> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let name = st.core.extract_file_name(id, "steno").map_err(er)?;
    // A password the core would refuse: said before the save window opens.
    if let Some(p) = &password {
        steno_core::share::crypt::check_password(p).map_err(er)?;
    }
    let title = steno_core::i18n::tr(st.core.settings().lang(), "Partager l'extrait en fichier Sténo", "Share the extract as a Sténo file");
    let Some(path) = save_path(&app, title, name, "Sténo", steno_core::share::EXTENSION).await? else { return Ok(None) };
    let core = st.core.clone();
    let target = path.clone();
    tauri::async_runtime::spawn_blocking(move || core.write_extract_file(id, password.as_ref().map(|p| p.as_str()), &target))
        .await
        .map_err(|e| e.to_string())?
        .map_err(er)?;
    Ok(Some(path.display().to_string()))
}

/// The extract's audio, cut from its meeting's kept audio (D-004), written where the user chooses
/// ("Save as…" window); the path, or `None` if cancelled. Refused before the window opens when the
/// meeting keeps no audio, is confidential, or none of the extract's sentences has audio. The audio
/// itself never goes through the API.
#[tauri::command]
pub(crate) async fn save_extract_audio(
    window: tauri::WebviewWindow,
    app: AppHandle,
    st: State<'_, AppState>,
    id: i64,
) -> R<Option<String>> {
    main_window_only(&window)?;
    let name = st.core.extract_audio_file_name(id).map_err(er)?;
    let ext = name.rsplit_once('.').map(|(_, ext)| ext.to_string()).unwrap_or_default();
    let title = steno_core::i18n::tr(st.core.settings().lang(), "Exporter l'audio de l'extrait", "Export the extract's audio");
    let Some(path) = save_path(&app, title, name, "Audio", &ext).await? else { return Ok(None) };
    let core = st.core.clone();
    let target = path.clone();
    tauri::async_runtime::spawn_blocking(move || core.write_extract_audio(id, &target)).await.map_err(|e| e.to_string())?.map_err(er)?;
    Ok(Some(path.display().to_string()))
}
