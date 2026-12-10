//! Meetings: transcript, notes, summary, context, planning, export, search, actions and decisions.

use super::{CodedError, R, coded, e, er, main_window_only};
use crate::AppState;
use steno_core::model::*;
use tauri::{AppHandle, State};

#[tauri::command(async)]
pub(crate) fn list_meetings(st: State<'_, AppState>, filter: Option<MeetingFilter>) -> R<Vec<MeetingSummary>> {
    st.core.db().list_meetings(&filter.unwrap_or_default()).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn get_meeting(st: State<'_, AppState>, id: String) -> R<MeetingDetail> {
    st.core.meeting_detail(&id).map_err(er)?.ok_or_else(|| e("réunion introuvable"))
}

#[tauri::command(async)]
pub(crate) fn get_transcript(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String, include_private: bool) -> R<Vec<Segment>> {
    if include_private {
        main_window_only(&window)?;
    }
    st.core.db().segments(&id, include_private, true).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn delete_segment(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.delete_segment(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn get_report_version(st: State<'_, AppState>, id: String, version: i64) -> R<Report> {
    st.core.db().get_report_version(&id, version).map_err(er)?.ok_or_else(|| e("version introuvable"))
}

#[tauri::command(async)]
pub(crate) fn rename_meeting(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String, title: String) -> R<()> {
    main_window_only(&window)?;
    st.core.rename_meeting(&id, &title).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn set_confidential(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String, on: bool) -> R<()> {
    main_window_only(&window)?;
    st.core.set_confidential(&id, on).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn get_meeting_audio(st: State<'_, AppState>, id: String) -> R<MeetingAudio> {
    st.core.meeting_audio(&id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn set_keep_audio(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String, on: bool) -> R<MeetingAudio> {
    main_window_only(&window)?;
    st.core.set_keep_audio(&id, on).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn delete_meeting(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<()> {
    main_window_only(&window)?;
    st.core.delete_meeting(&id).map_err(er)
}

/// What deleting these meetings would delete and leave out; nothing is deleted.
#[tauri::command]
pub(crate) async fn preview_delete_meetings(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    ids: Vec<String>,
) -> R<steno_core::core::BulkOutcome<String>> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.preview_delete_meetings(&ids)).await.map_err(|e| e.to_string())?.map_err(er)
}

/// Deleting meetings removes their folders: off the main thread.
#[tauri::command]
pub(crate) async fn delete_meetings(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    ids: Vec<String>,
) -> R<steno_core::core::BulkOutcome<String>> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.delete_meetings(&ids)).await.map_err(|e| e.to_string())?.map_err(er)
}

#[tauri::command(async)]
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

/// The island's quick-add line (macOS) adds to the live meeting only.
#[tauri::command(async)]
pub(crate) fn add_note(window: tauri::WebviewWindow, st: State<'_, AppState>, meeting_id: String, text: String) -> R<Note> {
    if window.label() != "main" {
        let live = st.core.db().live_meeting().map_err(er)?.map(|m| m.id);
        if live.as_deref() != Some(meeting_id.as_str()) {
            return Err(e("commande réservée à la fenêtre principale de Sténo"));
        }
    }
    st.core.add_note(&meeting_id, &text).map_err(er)
}

/// "Mark this moment": from the main window (Live screen) or the island, always the meeting being
/// listened to when the island asks.
#[tauri::command(async)]
pub(crate) fn mark_moment(window: tauri::WebviewWindow, st: State<'_, AppState>, meeting_id: Option<String>) -> R<Note> {
    let meeting_id = if window.label() == "main" { meeting_id } else { None };
    st.core.mark_moment(meeting_id.as_deref()).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn update_note(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64, text: String) -> R<()> {
    main_window_only(&window)?;
    st.core.update_note(id, &text).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn delete_note(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.delete_note(id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn regenerate_report(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<()> {
    main_window_only(&window)?;
    st.core.regenerate_report(&id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn report_now(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<()> {
    main_window_only(&window)?;
    st.core.report_now(&id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn get_meeting_context(st: State<'_, AppState>, id: String) -> R<steno_core::context::MeetingContext> {
    st.core.meeting_context(&id).map_err(er)
}

#[tauri::command(async)]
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

#[tauri::command(async)]
pub(crate) fn delete_context_file(window: tauri::WebviewWindow, st: State<'_, AppState>, file_id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.delete_context_file(file_id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn list_report_templates(st: State<'_, AppState>) -> Vec<steno_core::report::Template> {
    st.core.report_templates()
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
pub(crate) async fn upcoming(st: State<'_, AppState>, days: Option<i64>) -> R<steno_core::planning::Upcoming> {
    st.core.upcoming(days.unwrap_or(7)).await.map_err(er)
}

#[tauri::command(async)]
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

#[tauri::command(async)]
pub(crate) fn get_participants(st: State<'_, AppState>, id: String) -> R<Vec<steno_core::planning::Participant>> {
    st.core.participants(&id).map_err(er)
}

#[tauri::command(async)]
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

#[tauri::command(async)]
pub(crate) fn correlate(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<()> {
    main_window_only(&window)?;
    st.core.correlate(&id).map_err(er)
}

#[tauri::command]
pub(crate) async fn retry_with_agent(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String, agent: String) -> R<()> {
    main_window_only(&window)?;
    st.core.retry_with_agent(&id, &agent).await.map_err(er)
}

#[tauri::command(async)]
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

/// The meeting as a `.steno` file, in base64 (written off the main thread), protected by
/// `password` when there is one. Gives the meeting its share id the first time: main window only.
#[tauri::command]
pub(crate) async fn export_meeting_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    id: String,
    transcript: Option<bool>,
    password: Option<String>,
) -> R<String> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        core.export_meeting_file(&id, transcript.unwrap_or(false), password.as_ref().map(|p| p.as_str()))
            .map(|b| steno_core::share::encode_base64(&b))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(er)
}

/// What a `.steno` file (base64) holds, read off the main thread (decrypted with `password` when
/// it is protected); writes nothing. A protected file without a password fails with the code
/// `password_required`.
#[tauri::command]
pub(crate) async fn inspect_meeting_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    data: String,
    password: Option<String>,
) -> Result<steno_core::share::SharePreview, CodedError> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        steno_core::share::decode_base64(&data).and_then(|b| core.inspect_meeting_file(&b, password.as_ref().map(|p| p.as_str())))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(coded)
}

/// Imports a `.steno` file (base64), off the main thread (decrypted with `password` when it is
/// protected).
#[tauri::command]
pub(crate) async fn import_meeting_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    data: String,
    password: Option<String>,
    project_id: Option<i64>,
    confidential: Option<bool>,
    update: Option<bool>,
) -> Result<steno_core::share::ImportOutcome, CodedError> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let core = st.core.clone();
    let options =
        steno_core::share::ImportOptions { project_id, confidential: confidential.unwrap_or(false), update: update.unwrap_or(false) };
    tauri::async_runtime::spawn_blocking(move || {
        steno_core::share::decode_base64(&data).and_then(|b| core.import_meeting_file(&b, password.as_ref().map(|p| p.as_str()), &options))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(coded)
}

/// Merges a `.steno` meeting file (base64) into the meeting `meeting_id`, off the main thread
/// (decrypted with `password` when it is protected); queues its new summary as « Régénérer » does.
#[tauri::command]
pub(crate) async fn merge_meeting_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    data: String,
    password: Option<String>,
    meeting_id: String,
) -> Result<steno_core::share::MergeOutcome, CodedError> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        steno_core::share::decode_base64(&data)
            .and_then(|b| core.merge_meeting_file(&b, password.as_ref().map(|p| p.as_str()), &meeting_id))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(coded)
}

/// "Save as…" window, then the meeting written as a `.steno` file by the core (the binary
/// counterpart of `save_export`), protected by `password` when there is one; the chosen path, or
/// null if cancelled. The core refuses a confidential, planned or live meeting, and a password of
/// fewer than 8 or more than 1,024 characters, once the path is chosen, writing nothing.
#[tauri::command]
pub(crate) async fn save_meeting_file(
    window: tauri::WebviewWindow,
    app: AppHandle,
    st: State<'_, AppState>,
    id: String,
    transcript: Option<bool>,
    password: Option<String>,
) -> R<Option<String>> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    use tauri_plugin_dialog::DialogExt;
    let name = st.core.meeting_file_name(&id).map_err(er)?;
    // A password the core would refuse: said before the save window opens.
    if let Some(p) = &password {
        steno_core::share::crypt::check_password(p).map_err(er)?;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let title = steno_core::i18n::tr(st.core.settings().lang(), "Partager en fichier Sténo", "Share as a Sténo file");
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
        core.write_meeting_file(&id, transcript.unwrap_or(false), password.as_ref().map(|p| p.as_str()), &target)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(er)?;
    Ok(Some(path.display().to_string()))
}

/// What the `.steno` file at `path` holds and its content (base64, as read), read by the core off
/// the main thread: only a regular `*.steno` file, with a bound, decrypted with `password` when it
/// is protected. Writes nothing. A protected file without a password fails with the code
/// `password_required`.
#[tauri::command]
pub(crate) async fn open_meeting_file(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    path: String,
    password: Option<String>,
) -> Result<steno_core::share::OpenedFile, CodedError> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.open_meeting_file(std::path::Path::new(&path), password.as_ref().map(|p| p.as_str())))
        .await
        .map_err(|e| e.to_string())?
        .map_err(coded)
}

/// The `.steno` files the OS asked Sténo to open since the last call (`crate::opened`); the list
/// is emptied. A path that is not valid UTF-8 cannot reach the interface and is left out.
#[tauri::command]
pub(crate) async fn take_opened_files(window: tauri::WebviewWindow, files: State<'_, crate::opened::OpenedFiles>) -> R<Vec<String>> {
    main_window_only(&window)?;
    Ok(files
        .take()
        .into_iter()
        .filter_map(|p| {
            let s = p.to_str().map(str::to_string);
            if s.is_none() {
                tracing::warn!("a .steno file whose path is not UTF-8 was left out");
            }
            s
        })
        .collect())
}

/// The items of a share of several: the meeting ids or the project ids, exactly one of them (the
/// core checks each list: its length, each id).
fn selection(meeting_ids: Option<Vec<String>>, project_ids: Option<Vec<i64>>) -> R<steno_core::share::archive::Selection> {
    use steno_core::share::archive::Selection;
    match (meeting_ids, project_ids) {
        (Some(ids), None) => Ok(Selection::Meetings(ids)),
        (None, Some(ids)) => Ok(Selection::Projects(ids)),
        _ => Err(e("précisez meetingIds ou projectIds, l'un des deux")),
    }
}

/// What sharing these meetings (or projects) at once would do: how many `.steno` files, what is
/// left out and why. Read-only, off the main thread.
#[tauri::command]
pub(crate) async fn preview_share_selection(
    st: State<'_, AppState>,
    meeting_ids: Option<Vec<String>>,
    project_ids: Option<Vec<i64>>,
) -> R<steno_core::share::archive::SelectionShare> {
    let selection = selection(meeting_ids, project_ids)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.preview_share_selection(&selection)).await.map_err(|e| e.to_string())?.map_err(er)
}

/// These meetings (or projects) as a `.zip` of `.steno` files, in base64 (written off the main
/// thread), each file protected by `password` when there is one. Gives them their share id the
/// first time: main window only.
#[tauri::command]
pub(crate) async fn export_selection_archive(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    meeting_ids: Option<Vec<String>>,
    project_ids: Option<Vec<i64>>,
    transcript: Option<bool>,
    password: Option<String>,
) -> R<steno_core::share::archive::EncodedSelectionArchive> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let selection = selection(meeting_ids, project_ids)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        core.export_selection_archive(&selection, transcript.unwrap_or(false), password.as_ref().map(|p| p.as_str()))
            .map(steno_core::share::archive::SelectionArchive::encoded)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(er)
}

/// "Save as…" window, then the archive of these meetings (or projects) written by the core, each
/// file protected by `password` when there is one; where it was written and what it holds, or null
/// if cancelled. The core leaves out what cannot be shared, once the path is chosen; a password of
/// fewer than 8 or more than 1,024 characters is refused before the window opens.
#[tauri::command]
pub(crate) async fn save_selection_archive(
    window: tauri::WebviewWindow,
    app: AppHandle,
    st: State<'_, AppState>,
    meeting_ids: Option<Vec<String>>,
    project_ids: Option<Vec<i64>>,
    transcript: Option<bool>,
    password: Option<String>,
) -> R<Option<steno_core::share::archive::SavedSelectionArchive>> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    use tauri_plugin_dialog::DialogExt;
    let selection = selection(meeting_ids, project_ids)?;
    if let Some(p) = &password {
        steno_core::share::crypt::check_password(p).map_err(er)?;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let title =
        steno_core::i18n::tr(st.core.settings().lang(), "Partager la sélection en fichiers Sténo", "Share the selection as Sténo files");
    let mut dialog = app.dialog().file().set_title(title).set_file_name(st.core.selection_archive_name(&selection));
    if let Some(dl) = dirs::download_dir().filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(dl);
    }
    dialog.add_filter("Zip", &[steno_core::share::archive::ARCHIVE_EXTENSION]).save_file(move |f| {
        let _ = tx.send(f);
    });
    let Some(path) = rx.await.map_err(e)?.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    let core = st.core.clone();
    let target = path.clone();
    let share = tauri::async_runtime::spawn_blocking(move || {
        core.write_selection_archive(&selection, transcript.unwrap_or(false), password.as_ref().map(|p| p.as_str()), &target)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(er)?;
    Ok(Some(steno_core::share::archive::SavedSelectionArchive { path: path.display().to_string(), share }))
}

/// What a `.zip` of `.steno` files (base64) holds, read off the main thread (its protected files
/// decrypted with `password`); writes nothing. An archive holding a protected file, without a
/// password, fails with the code `password_required`.
#[tauri::command]
pub(crate) async fn inspect_archive(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    data: String,
    password: Option<String>,
) -> Result<steno_core::share::archive::ArchivePreview, CodedError> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        steno_core::share::archive::decode_base64(&data).and_then(|b| core.inspect_archive(&b, password.as_ref().map(|p| p.as_str())))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(coded)
}

/// Imports the files of a `.zip` of `.steno` files (base64), off the main thread: the meetings into
/// `project_id` (or none), each project into a new one or the one already imported from it.
#[tauri::command]
pub(crate) async fn import_archive(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    data: String,
    password: Option<String>,
    project_id: Option<i64>,
    confidential: Option<bool>,
    update: Option<bool>,
) -> Result<steno_core::share::archive::ArchiveImportOutcome, CodedError> {
    let password = password.map(steno_core::share::Password::new);
    main_window_only(&window)?;
    let core = st.core.clone();
    let options =
        steno_core::share::ImportOptions { project_id, confidential: confidential.unwrap_or(false), update: update.unwrap_or(false) };
    tauri::async_runtime::spawn_blocking(move || {
        steno_core::share::archive::decode_base64(&data)
            .and_then(|b| core.import_archive(&b, password.as_ref().map(|p| p.as_str()), &options))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(coded)
}

#[tauri::command(async)]
pub(crate) fn search(st: State<'_, AppState>, query: String, project_id: Option<i64>) -> R<Vec<SearchHit>> {
    st.core.db().search_in(&query, 100, project_id).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn list_actions(st: State<'_, AppState>, filter: Option<ActionFilter>) -> R<Vec<Action>> {
    st.core.db().list_actions(&filter.unwrap_or_default()).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn set_action_status(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64, status: String) -> R<()> {
    main_window_only(&window)?;
    if status != "open" && status != "done" {
        return Err(e("statut inconnu"));
    }
    st.core.db().set_action_status(id, &status).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn list_decisions(st: State<'_, AppState>, since: Option<String>, project_id: Option<i64>) -> R<Vec<Decision>> {
    st.core.db().list_decisions(since.as_deref(), project_id).map_err(er)
}

/// Title of the file dialog that picks a recording to import.
fn recording_picker_title(lang: &str) -> String {
    steno_core::i18n::tr(lang, "Importer un enregistrement", "Import a recording")
}

/// The audio or video file picked in the system's file dialog (`None` when cancelled).
#[tauri::command]
pub(crate) async fn pick_recording(window: tauri::WebviewWindow, app: AppHandle, st: State<'_, AppState>) -> R<Option<String>> {
    main_window_only(&window)?;
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let lang = st.core.settings().lang();
    let filter = steno_core::i18n::tr(lang, "Audio et vidéo", "Audio and video");
    app.dialog().file().set_title(recording_picker_title(lang)).add_filter(filter, steno_core::recording_import::EXTENSIONS).pick_file(
        move |f| {
            let _ = tx.send(f);
        },
    );
    let f = rx.await.map_err(e)?;
    Ok(f.and_then(|p| p.into_path().ok()).map(|p| p.display().to_string()))
}

/// What the import window shows of a recording; reads only its name, size and dates.
#[tauri::command]
pub(crate) async fn inspect_recording(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    path: String,
) -> R<steno_core::recording_import::RecordingPreview> {
    main_window_only(&window)?;
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || core.inspect_recording(&path)).await.map_err(e)?.map_err(er)
}

/// Starts importing a recording; progress comes as `steno://recording-import`.
#[tauri::command]
#[expect(clippy::too_many_arguments, reason = "one parameter per argument of the command (docs/contracts.md §5)")]
pub(crate) async fn import_recording(
    window: tauri::WebviewWindow,
    st: State<'_, AppState>,
    path: String,
    title: Option<String>,
    started_at: Option<String>,
    project_id: Option<i64>,
    confidential: Option<bool>,
    context: Option<String>,
) -> R<steno_core::recording_import::RecordingImport> {
    main_window_only(&window)?;
    let request = steno_core::recording_import::RecordingImportRequest {
        path,
        title,
        started_at,
        project_id,
        confidential: confidential.unwrap_or(false),
        context,
    };
    st.core.import_recording(&request).map_err(er)
}

#[tauri::command]
pub(crate) async fn cancel_recording_import(window: tauri::WebviewWindow, st: State<'_, AppState>, id: String) -> R<()> {
    main_window_only(&window)?;
    st.core.cancel_recording_import(&id);
    Ok(())
}

#[tauri::command]
pub(crate) async fn recording_import(st: State<'_, AppState>) -> R<Option<steno_core::recording_import::RecordingImport>> {
    Ok(st.core.recording_import())
}
