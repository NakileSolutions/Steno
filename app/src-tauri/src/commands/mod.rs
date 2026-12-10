//! Commandes Tauri : l'API de docs/contracts.md §5, branchée sur `steno-core`.

mod extracts;
mod live;
mod meetings;
mod projects;
mod settings;
mod system;

// Globs: each command comes with the hidden macro that `generate_handler!` looks up next to it.
pub(crate) use extracts::*;
pub(crate) use live::*;
pub(crate) use meetings::*;
pub(crate) use projects::*;
pub(crate) use settings::*;
pub(crate) use system::*;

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

/// Error of a command whose failures the interface tells apart: the message, as [`e`] gives it,
/// and a stable code (`steno_core::api::ApiError::code`), never the text. Serialized
/// `{ "message": "…", "code": "password_required" | null }`.
#[derive(Debug, serde::Serialize)]
pub(crate) struct CodedError {
    message: String,
    code: Option<&'static str>,
}

impl From<String> for CodedError {
    fn from(message: String) -> Self {
        Self { message, code: None }
    }
}

/// [`er`], with the code of a protected `.steno` file read without its password.
fn coded(err: anyhow::Error) -> CodedError {
    let code = steno_core::share::PasswordRequired::find(&err).then_some(steno_core::share::PasswordRequired::CODE);
    CodedError { message: er(err), code }
}

/// Error of a command called by a window that may not call it.
pub(crate) fn reserved_to_main_window() -> String {
    e("commande réservée à la fenêtre principale de Sténo")
}

/// Commands that change data, export, save or administer: reserved for the main window. Second
/// line of defence: `window_commands.rs` already refuses, before any command runs, every command
/// not listed for the menu bar panel or the island.
fn main_window_only(window: &tauri::WebviewWindow) -> R<()> {
    if window.label() == "main" { Ok(()) } else { Err(reserved_to_main_window()) }
}
