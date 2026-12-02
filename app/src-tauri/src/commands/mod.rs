//! Commandes Tauri : l'API de docs/contracts.md §5, branchée sur `steno-core`.

mod live;
mod meetings;
mod projects;
mod settings;
mod system;

// Globs: each command comes with the hidden macro that `generate_handler!` looks up next to it.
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

/// Commands that change data, export, save or administer: reserved for the main window. The
/// menu bar panel (`#/tray`) only reads the state and calls the listening commands, `ask` on
/// the live meeting, `cancel_request`, `recent_requests` and `open_main`.
fn main_window_only(window: &tauri::WebviewWindow) -> R<()> {
    if window.label() == "main" { Ok(()) } else { Err(e("commande réservée à la fenêtre principale de Sténo")) }
}
