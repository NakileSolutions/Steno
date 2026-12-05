//! Outcome of the actions started outside the windows: the menu bar menu, the global shortcuts
//! and the desktop actions (`steno-app --toggle`…). The windows show a failure in a toast; these
//! entry points have no screen, so a failure becomes a system notification. In both cases the
//! menu is then put back in line with the core: the toolkit toggles a check item itself when it
//! is clicked, even when the core refuses the change.

use steno_core::i18n::tr;
use tauri::{AppHandle, Manager};

/// What the user asked for from the menu, a shortcut or a desktop action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Start,
    StartInPerson,
    Stop,
    Pause,
    Resume,
    /// Make the meeting confidential (`true`) or not.
    Confidential(bool),
}

/// Title of the notification shown when `action` fails, in the settings language.
pub(crate) fn failure_title(lang: &str, action: Action) -> String {
    match action {
        Action::Start => tr(lang, "Impossible de démarrer l'écoute", "Could not start listening"),
        Action::StartInPerson => tr(lang, "Impossible de démarrer la réunion en présentiel", "Could not start the in-person meeting"),
        Action::Stop => tr(lang, "Impossible d'arrêter l'écoute", "Could not stop listening"),
        Action::Pause => tr(lang, "Impossible de mettre l'écoute en pause", "Could not pause listening"),
        Action::Resume => tr(lang, "Impossible de reprendre l'écoute", "Could not resume listening"),
        Action::Confidential(true) => tr(lang, "Impossible de rendre la réunion confidentielle", "Could not make the meeting confidential"),
        Action::Confidential(false) => tr(lang, "La réunion reste confidentielle", "The meeting stays confidential"),
    }
}

/// After an action from the menu, a shortcut or a desktop action: tells the user when it failed
/// (system notification with the core's error, opening the live screen), then rewrites the menu
/// from the core's state, failed or not.
pub(crate) fn finish(app: &AppHandle, action: Action, result: anyhow::Result<()>) {
    if let Err(err) = result {
        let raw = format!("{err:#}");
        tracing::warn!("{action:?} failed: {raw}");
        let lang = app.try_state::<crate::AppState>().map(|s| s.core.settings().lang()).unwrap_or("fr");
        let body = steno_core::i18n_messages::localize(lang, &raw);
        crate::notify::show(app, &failure_title(lang, action), &body, Some("/live"));
    }
    crate::tray::resync(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_titles_follow_the_settings_language() {
        assert_eq!(failure_title("fr", Action::Start), "Impossible de démarrer l'écoute");
        assert_eq!(failure_title("en", Action::Start), "Could not start listening");
        assert_eq!(failure_title("en", Action::Stop), "Could not stop listening");
        assert_eq!(failure_title("en", Action::Resume), "Could not resume listening");
        assert_eq!(failure_title("fr", Action::Confidential(false)), "La réunion reste confidentielle");
        assert_eq!(failure_title("en", Action::Confidential(true)), "Could not make the meeting confidential");
    }

    /// Every action has its own title, in both languages.
    #[test]
    fn every_failure_has_its_own_title() {
        let all = [
            Action::Start,
            Action::StartInPerson,
            Action::Stop,
            Action::Pause,
            Action::Resume,
            Action::Confidential(true),
            Action::Confidential(false),
        ];
        for lang in ["fr", "en"] {
            let titles: std::collections::HashSet<_> = all.iter().map(|a| failure_title(lang, *a)).collect();
            assert_eq!(titles.len(), all.len(), "{lang}");
        }
        for a in all {
            assert_ne!(failure_title("fr", a), failure_title("en", a), "{a:?}");
        }
    }
}
