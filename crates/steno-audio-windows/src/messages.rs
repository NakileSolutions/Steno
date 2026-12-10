//! What the sidecar tells the user (`error.message`), in French, the source language: the core
//! translates them by pattern (`steno-core`, `i18n_messages.rs`). Most are the other sidecars'
//! wording, so they are already translated; the new ones are added there.

/// `tap_failed` at `start`: no call app is watched.
pub const NO_WATCHED_APP: &str = "Aucune app de visio n'est surveillée : seul le micro est capté, pas le son des participants.";

/// `tap_failed` at `start`: none of the watched apps runs (the macOS sidecar's wording).
pub fn no_app_process(apps: &str) -> String {
    format!(
        "Aucun processus audio de {apps} : l'app n'est pas lancée ou n'a pas encore ouvert l'audio. Le micro est capté ; le son des participants le sera dès que {apps} apparaîtra."
    )
}

/// `tap_failed`: an app's capture could not be opened, retried later.
pub fn app_capture_failed(apps: &str, cause: &str) -> String {
    format!("Capture du son de {apps} impossible ({cause}). Nouvel essai en cours.")
}

/// `tap_failed`: the output device's capture could not be opened, retried later.
pub fn system_capture_failed(cause: &str) -> String {
    format!("Capture du son du système impossible ({cause}). Nouvel essai en cours.")
}

/// `tap_failed` (recoverable): the app's own capture stays silent while it plays, so the whole
/// output is captured instead (`fallback.rs`).
pub fn fallback_to_output(app: &str) -> String {
    format!(
        "Le son de {app} reste muet en capture directe : tout le son de la sortie audio est capté à la place, notifications et autres apps comprises."
    )
}

/// `device_missing`: the chosen microphone is not plugged in.
pub fn microphone_missing(id: &str) -> String {
    format!("Micro « {id} » introuvable : micro par défaut utilisé.")
}

/// `device_changed`: the microphone could not be opened, retried every 5 s.
pub fn microphone_failed(cause: &str) -> String {
    format!("Démarrage du micro impossible ({cause}). Nouvel essai toutes les 5 s.")
}

/// `wake_test_failed`: no microphone for the wake word test.
pub fn wake_test_microphone(cause: &str) -> String {
    format!("Micro indisponible pour le test : {cause}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The patterns the core translates: a change here needs the same change in
    /// `crates/steno-core/src/i18n_messages.rs`.
    #[test]
    fn wording_matches_the_core_translations() {
        assert_eq!(
            no_app_process("Teams"),
            "Aucun processus audio de Teams : l'app n'est pas lancée ou n'a pas encore ouvert l'audio. Le micro est capté ; le son des participants le sera dès que Teams apparaîtra."
        );
        assert_eq!(
            app_capture_failed("Teams, Slack", "0x88890004"),
            "Capture du son de Teams, Slack impossible (0x88890004). Nouvel essai en cours."
        );
        assert_eq!(system_capture_failed("x"), "Capture du son du système impossible (x). Nouvel essai en cours.");
        assert_eq!(microphone_missing("{0.0.1.00000000}.{aa}"), "Micro « {0.0.1.00000000}.{aa} » introuvable : micro par défaut utilisé.");
        assert_eq!(microphone_failed("x"), "Démarrage du micro impossible (x). Nouvel essai toutes les 5 s.");
        assert_eq!(wake_test_microphone("x"), "Micro indisponible pour le test : x");
        assert!(fallback_to_output("Teams").starts_with("Le son de Teams reste muet en capture directe"));
    }
}
