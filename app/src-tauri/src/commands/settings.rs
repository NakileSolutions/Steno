//! Settings, agents (the local model included), sources and voice.

use super::{R, e, er, main_window_only};
use crate::AppState;
use serde::Serialize;
use steno_core::model::{Connector, Repo};
use steno_core::settings::Settings;
use steno_core::wake::check::WakeCheck;
use steno_core::wake::variants::VariantCheck;
use tauri::{AppHandle, State};

#[tauri::command(async)]
pub(crate) fn get_settings(st: State<'_, AppState>) -> Settings {
    st.core.settings()
}

#[tauri::command(async)]
pub(crate) fn save_settings(window: tauri::WebviewWindow, st: State<'_, AppState>, settings: Settings) -> R<Settings> {
    main_window_only(&window)?;
    // Shortcuts, theme and launch at login follow through `CoreEvent::SettingsChanged` (`settings_changed`).
    st.core.save_settings(settings).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn export_settings(window: tauri::WebviewWindow, st: State<'_, AppState>) -> R<String> {
    main_window_only(&window)?;
    st.core.export_settings().map_err(er)
}

#[tauri::command(async)]
pub(crate) fn import_settings(window: tauri::WebviewWindow, st: State<'_, AppState>, toml: String) -> R<Settings> {
    main_window_only(&window)?;
    // Shortcuts, theme and launch at login follow through `CoreEvent::SettingsChanged` (`settings_changed`).
    st.core.import_settings(&toml).map_err(er)
}

#[tauri::command]
pub(crate) async fn detect_agents(st: State<'_, AppState>) -> R<Vec<steno_core::agents::AgentInfo>> {
    Ok(st.core.detect_agents().await)
}

#[tauri::command(async)]
pub(crate) fn list_audio_devices(st: State<'_, AppState>) -> steno_core::sidecar::AudioDevices {
    st.core.audio_devices()
}

#[tauri::command]
pub(crate) async fn list_models(st: State<'_, AppState>, provider: String) -> R<Vec<steno_core::agents::ModelInfo>> {
    st.core.list_models(&provider).await.map_err(er)
}

#[derive(Serialize)]
pub(crate) struct TestAgentResult {
    ok: bool,
    message: String,
    duration_ms: u128,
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

#[tauri::command(async)]
pub(crate) fn list_connectors(st: State<'_, AppState>) -> R<Vec<Connector>> {
    st.core.list_connectors().map_err(er)
}

#[tauri::command]
pub(crate) async fn refresh_connectors(window: tauri::WebviewWindow, st: State<'_, AppState>) -> R<Vec<Connector>> {
    main_window_only(&window)?;
    st.core.refresh_connectors().await.map_err(er)
}

#[tauri::command(async)]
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

#[tauri::command(async)]
pub(crate) fn list_repos(st: State<'_, AppState>) -> R<Vec<Repo>> {
    st.core.db().list_repos().map_err(er)
}

#[tauri::command(async)]
pub(crate) fn add_repo(window: tauri::WebviewWindow, st: State<'_, AppState>, path: String, label: Option<String>) -> R<Repo> {
    main_window_only(&window)?;
    let p = std::path::Path::new(&path);
    if !p.is_dir() {
        return Err(e(format!("dossier introuvable : {path}")));
    }
    let abs = p.canonicalize().map_err(e)?;
    let path = abs.display().to_string();
    // An explicit label renames a folder already listed; without one, its label stays (#479).
    match label.filter(|l| !l.trim().is_empty()) {
        Some(label) => st.core.db().add_repo(&path, &label),
        None => st.core.db().add_repo_keeping_label(&path, &abs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
    }
    .map_err(er)
}

#[tauri::command(async)]
pub(crate) fn update_repo(window: tauri::WebviewWindow, st: State<'_, AppState>, repo: Repo) -> R<Repo> {
    main_window_only(&window)?;
    st.core.db().update_repo(&repo).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn remove_repo(window: tauri::WebviewWindow, st: State<'_, AppState>, id: i64) -> R<()> {
    main_window_only(&window)?;
    st.core.db().remove_repo(id).map_err(er)
}

/// Title of the folder dialog that adds a repository (onboarding, Settings).
fn repo_picker_title(lang: &str) -> String {
    steno_core::i18n::tr(lang, "Choisir un dépôt", "Choose a repository")
}

#[tauri::command]
pub(crate) async fn pick_folder(window: tauri::WebviewWindow, app: AppHandle, st: State<'_, AppState>) -> R<Option<String>> {
    main_window_only(&window)?;
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let title = repo_picker_title(st.core.settings().lang());
    app.dialog().file().set_title(title).pick_folder(move |f| {
        let _ = tx.send(f);
    });
    let f = rx.await.map_err(e)?;
    Ok(f.and_then(|p| p.into_path().ok()).map(|p| p.display().to_string()))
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

#[tauri::command(async)]
pub(crate) fn check_wake_word(st: State<'_, AppState>, word: String, strict: bool) -> R<WakeCheck> {
    st.core.check_wake_word(&word, strict).map_err(er)
}

#[tauri::command(async)]
pub(crate) fn generate_variants(st: State<'_, AppState>, word: String) -> VariantCheck {
    st.core.generate_variants(&word)
}

#[tauri::command(async)]
pub(crate) fn check_variants(st: State<'_, AppState>, word: String, variants: Vec<String>) -> VariantCheck {
    st.core.check_variants(&word, &variants)
}

#[derive(Serialize)]
pub(crate) struct WakeDetect {
    detected: bool,
    intent: Option<String>,
    query: Option<String>,
}

#[tauri::command(async)]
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

/// Read-only: what the agents of the settings can do (the local model only writes summaries).
#[tauri::command(async)]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_picker_title_follows_settings_language() {
        assert_eq!(repo_picker_title("fr"), "Choisir un dépôt");
        assert_eq!(repo_picker_title("en"), "Choose a repository");
    }
}
