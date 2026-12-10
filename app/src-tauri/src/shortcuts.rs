//! Raccourcis globaux (réglables) : démarrer/arrêter, aparté (maintenir), note rapide, marquer ce
//! moment.
//!
//! Sous Wayland, les raccourcis globaux d'une app ne fonctionnent pas (le greffon passe par
//! X11). Les mêmes actions existent donc en ligne de commande, transmises à l'instance déjà
//! lancée (`tauri-plugin-single-instance`) : `steno-app --toggle`, `--aside` (bascule l'aparté),
//! `--note`, `--mark`, `--show`. L'utilisateur les lie à un raccourci personnalisé du bureau (GNOME :
//! Paramètres › Clavier › Raccourcis personnalisés). L'état des raccourcis globaux et la
//! commande à lier sont notés dans `runtime.app_shortcuts` (lus par `doctor` et l'interface).

use crate::actions::Action;
use std::sync::Mutex;
use steno_core::core::Core;
use steno_core::i18n::tr;
use steno_core::permissions::AppShortcuts;
use steno_core::settings::Shortcuts;
use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// Action demandée en ligne de commande (ou par un raccourci du bureau).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CliAction {
    /// Démarrer ou arrêter l'écoute.
    Toggle,
    /// Activer ou désactiver l'aparté.
    Aside,
    /// Panneau de note / demande rapide.
    Note,
    /// "Mark this moment" in the meeting being listened to.
    Mark,
    /// Afficher la fenêtre principale.
    Show,
}

/// Première action reconnue dans les arguments (le premier, nom du programme, est ignoré).
pub(crate) fn cli_action(args: &[String]) -> Option<CliAction> {
    args.iter().skip(1).find_map(|a| match a.as_str() {
        "--toggle" => Some(CliAction::Toggle),
        "--aside" => Some(CliAction::Aside),
        "--note" | "--quick-note" => Some(CliAction::Note),
        "--mark" => Some(CliAction::Mark),
        "--show" => Some(CliAction::Show),
        _ => None,
    })
}

/// Starts listening if nothing is listening, otherwise stops it (menu, shortcut, desktop
/// action). A failure is notified.
pub(crate) fn toggle_listening(app: &AppHandle, core: &Core) {
    let (app, c) = (app.clone(), core.clone());
    tauri::async_runtime::spawn(async move {
        let (action, r) = if c.live_state().meeting.is_some() {
            (Action::Stop, c.stop_meeting().await)
        } else {
            (Action::Start, c.start_meeting(None).await.map(|_| ()))
        };
        crate::actions::finish(&app, action, r);
    });
}

/// "Mark this moment" in the meeting being listened to, from a shortcut: a short notification says
/// it was marked (it holds no text of the meeting), or that nothing is being listened to.
pub(crate) fn mark_moment(app: &AppHandle, core: &Core) {
    let lang = core.settings().lang().to_string();
    match core.mark_moment(None) {
        Ok(n) => {
            let at = n.at_clock().map(|c| format!(" ({c})")).unwrap_or_default();
            let body = tr(&lang, "Ajouté aux notes de la réunion.", "Added to the meeting's notes.");
            crate::notify::show(app, &format!("⏱ {}{at}", tr(&lang, "Moment marqué", "Moment marked")), &body, Some("/live"));
        }
        Err(err) => {
            tracing::info!("mark this moment: {err:#}");
            let body = tr(&lang, "Aucune réunion n’est écoutée.", "No meeting is being listened to.");
            crate::notify::show(app, &tr(&lang, "Rien à marquer", "Nothing to mark"), &body, None);
        }
    }
}

/// Exécute une action demandée en ligne de commande.
pub(crate) fn run_action(app: &AppHandle, core: &Core, action: CliAction) {
    tracing::info!("action en ligne de commande : {action:?}");
    match action {
        CliAction::Toggle => toggle_listening(app, core),
        CliAction::Aside => core.toggle_aside(),
        CliAction::Note => crate::tray::show_panel(app),
        CliAction::Mark => mark_moment(app, core),
        CliAction::Show => crate::tray::show_main(app, None),
    }
}

/// Ligne de commande de l'app à lier à un raccourci du bureau : l'AppImage elle-même si l'app
/// en vient, sinon l'exécutable courant (entre guillemets s'il contient une espace).
pub(crate) fn app_command() -> String {
    let exe = std::env::var("APPIMAGE")
        .ok()
        .filter(|p| !p.is_empty())
        .or_else(|| std::env::current_exe().ok().map(|p| p.display().to_string()))
        .unwrap_or_else(|| "steno-app".into());
    quote(&exe)
}

fn quote(path: &str) -> String {
    if path.chars().any(|c| c.is_whitespace() || c == '\'' || c == '"') {
        format!("'{}'", path.replace('\'', r"'\''"))
    } else {
        path.to_string()
    }
}

/// « Ctrl+Alt+Space » → format du greffon (« Control+Alt+Space »).
fn normalize(s: &str) -> String {
    s.split('+')
        .map(|p| match p.trim().to_lowercase().as_str() {
            "ctrl" | "control" | "⌃" => "Control".to_string(),
            "alt" | "option" | "opt" | "⌥" => "Alt".to_string(),
            "cmd" | "command" | "meta" | "super" | "⌘" => "Super".to_string(),
            "shift" | "⇧" => "Shift".to_string(),
            "espace" | "space" => "Space".to_string(),
            other if other.len() == 1 => other.to_uppercase(),
            _ => p.trim().to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// One of the global shortcuts (Settings › Audio & transcription).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Which {
    Aside,
    Toggle,
    QuickNote,
    Mark,
}

impl Which {
    /// Name of the field in Settings, in the settings language.
    fn label(self, lang: &str) -> String {
        match self {
            Which::Toggle => tr(lang, "Démarrer / arrêter l’écoute", "Start / stop listening"),
            Which::Aside => tr(lang, "Aparté (maintenir)", "Aside (hold)"),
            Which::QuickNote => tr(lang, "Note rapide", "Quick note"),
            Which::Mark => tr(lang, "Marquer ce moment", "Mark this moment"),
        }
    }
}

/// A shortcut the plugin refused (misspelled, or already taken by another app): which one,
/// and the text typed in Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refused {
    which: Which,
    text: String,
}

/// Shortcuts refused by the last [`register`]: the tray drops the hint of a refused toggle
/// shortcut, and a refusal is only notified once.
static REFUSED: Mutex<Vec<Refused>> = Mutex::new(Vec::new());

fn refused() -> std::sync::MutexGuard<'static, Vec<Refused>> {
    REFUSED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The "start / stop listening" shortcut was not refused by the last registration.
pub(crate) fn toggle_registered() -> bool {
    !refused().iter().any(|r| r.which == Which::Toggle)
}

/// Tries every non-empty shortcut with `try_one` and returns those it refused.
fn try_all(sc: &Shortcuts, mut try_one: impl FnMut(Which, &str) -> Result<(), String>) -> Vec<Refused> {
    let mut out = Vec::new();
    for (which, text) in
        [(Which::Aside, &sc.aside), (Which::Toggle, &sc.toggle), (Which::QuickNote, &sc.quick_note), (Which::Mark, &sc.mark)]
    {
        if text.trim().is_empty() {
            continue;
        }
        if let Err(err) = try_one(which, text) {
            tracing::warn!("shortcut {which:?} \"{text}\" refused: {err}");
            out.push(Refused { which, text: text.clone() });
        }
    }
    out
}

/// Refusals that the user was not told about yet (the previous registration did not have them).
fn newly_refused(previous: &[Refused], current: &[Refused]) -> Vec<Refused> {
    current.iter().filter(|r| !previous.contains(r)).cloned().collect()
}

/// Notification (title, body) naming the refused shortcuts and pointing to Settings.
fn refusal_notice(lang: &str, refused: &[Refused]) -> Option<(String, String)> {
    let (last, rest) = refused.split_last()?;
    let en = lang == "en";
    let name = |r: &Refused| {
        if en { format!("“{}” ({})", r.which.label(lang), r.text) } else { format!("« {} » ({})", r.which.label(lang), r.text) }
    };
    let names = if rest.is_empty() {
        name(last)
    } else {
        let head = rest.iter().map(name).collect::<Vec<_>>().join(", ");
        format!("{head} {} {}", tr(lang, "et", "and"), name(last))
    };
    Some(if rest.is_empty() {
        (
            tr(lang, "Raccourci indisponible", "Shortcut unavailable"),
            format!(
                "{names} {}",
                tr(
                    lang,
                    "n’a pas pu être activé : il est déjà pris par une autre app, ou mal écrit. Choisissez-en un autre dans Réglages › Audio & transcription.",
                    "could not be turned on: another app already uses it, or it is misspelled. Pick another one in Settings › Audio & transcription."
                )
            ),
        )
    } else {
        (
            tr(lang, "Raccourcis indisponibles", "Shortcuts unavailable"),
            format!(
                "{names} {}",
                tr(
                    lang,
                    "n’ont pas pu être activés : ils sont déjà pris par une autre app, ou mal écrits. Choisissez-en d’autres dans Réglages › Audio & transcription.",
                    "could not be turned on: another app already uses them, or they are misspelled. Pick others in Settings › Audio & transcription."
                )
            ),
        )
    })
}

/// Shortcuts of the last registration (`None` before the first one).
static REGISTERED: Mutex<Option<Shortcuts>> = Mutex::new(None);

/// True when `wanted` must be registered: nothing registered yet, or other shortcuts.
fn needs_registration(registered: Option<&Shortcuts>, wanted: &Shortcuts) -> bool {
    registered != Some(wanted)
}

/// Registers the shortcuts of the current settings unless they are already the registered
/// ones, whichever process saved them. Main thread (setup, or `run_on_main_thread`).
pub(crate) fn register_if_changed(app: &AppHandle, core: &Core) {
    let wanted = core.settings().audio.shortcuts;
    let mut registered = REGISTERED.lock().unwrap_or_else(|e| e.into_inner());
    if !needs_registration(registered.as_ref(), &wanted) {
        return;
    }
    register(app, core, &wanted);
    *registered = Some(wanted);
}

/// Registers the global shortcuts. A failure (shortcut already taken or misspelled, no X server)
/// blocks nothing: the actions stay available from the menu and the command line. A refused
/// shortcut is notified once (outside Wayland, where the Settings screen explains the
/// desktop shortcuts instead) and the menu stops advertising it.
fn register(app: &AppHandle, core: &Core, sc: &Shortcuts) {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let now_refused = try_all(sc, |which, text| {
        let c = core.clone();
        let accel = normalize(text);
        let r = match which {
            Which::Aside => gs.on_shortcut(accel.as_str(), move |_app, _s, ev| {
                c.set_aside(ev.state() == ShortcutState::Pressed);
            }),
            Which::Toggle => gs.on_shortcut(accel.as_str(), move |app, _s, ev| {
                if ev.state() == ShortcutState::Pressed {
                    toggle_listening(app, &c);
                }
            }),
            Which::QuickNote => gs.on_shortcut(accel.as_str(), move |app, _s, ev| {
                if ev.state() == ShortcutState::Pressed {
                    crate::tray::show_panel(app);
                }
            }),
            Which::Mark => gs.on_shortcut(accel.as_str(), move |app, _s, ev| {
                if ev.state() == ShortcutState::Pressed {
                    mark_moment(app, &c);
                }
            }),
        };
        r.map_err(|e| e.to_string())
    });
    let wayland = steno_core::permissions::session_type().as_deref() == Some("wayland");
    if wayland {
        tracing::info!(
            "session Wayland : raccourcis globaux indisponibles ; lier « {} --toggle | --aside | --note | --mark » à des raccourcis du bureau",
            app_command()
        );
    }
    let state = AppShortcuts { global: now_refused.is_empty() && !wayland, command: app_command() };
    if let Err(e) = steno_core::permissions::record_app_shortcuts(core.db(), &state) {
        tracing::warn!("état des raccourcis : {e:#}");
    }
    let (new, toggle_changed) = {
        let mut previous = refused();
        let was_registered = !previous.iter().any(|r| r.which == Which::Toggle);
        let new = newly_refused(&previous, &now_refused);
        *previous = now_refused;
        (new, was_registered != !previous.iter().any(|r| r.which == Which::Toggle))
    };
    if toggle_changed {
        crate::tray::refresh_shortcut(app);
    }
    if !wayland && let Some((title, body)) = refusal_notice(core.settings().lang(), &new) {
        crate::notify::show(app, &title, &body, Some("/settings?section=audio"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings saved by any process (this app, `steno settings import`, `steno init`) re-register
    /// the global shortcuts only when they differ from the ones registered, and always the first
    /// time.
    #[test]
    fn registers_only_new_shortcuts() {
        let current = Shortcuts::default();
        assert!(needs_registration(None, &current), "nothing registered yet");
        assert!(!needs_registration(Some(&current), &current.clone()));
        let moved = Shortcuts { toggle: "Ctrl+Alt+L".into(), ..current.clone() };
        assert!(needs_registration(Some(&current), &moved));
        let aside = Shortcuts { aside: "Ctrl+Alt+B".into(), ..current.clone() };
        assert!(needs_registration(Some(&current), &aside));
        let note = Shortcuts { quick_note: "Ctrl+Alt+J".into(), ..current.clone() };
        assert!(needs_registration(Some(&current), &note));
    }

    #[test]
    fn format() {
        assert_eq!(normalize("Ctrl+Alt+Space"), "Control+Alt+Space");
        assert_eq!(normalize("ctrl+alt+s"), "Control+Alt+S");
        assert_eq!(normalize("Cmd+Shift+N"), "Super+Shift+N");
    }

    #[test]
    fn misspelled_shortcut_is_refused_by_the_parser() {
        use tauri_plugin_global_shortcut::Shortcut;
        assert!(normalize("Ctrl+Alt+Espace").parse::<Shortcut>().is_ok());
        assert!(normalize("Ctrl+Alt+Espacee").parse::<Shortcut>().is_err());
    }

    fn settings(toggle: &str, aside: &str, quick_note: &str) -> Shortcuts {
        Shortcuts { toggle: toggle.into(), aside: aside.into(), quick_note: quick_note.into(), mark: String::new() }
    }

    #[test]
    fn every_refused_shortcut_is_reported_and_empty_ones_are_skipped() {
        let mut tried = Vec::new();
        let refused = try_all(&settings("Cmd+Shift+L", "Ctrl+Alt+Space", " "), |which, text| {
            tried.push(which);
            if text == "Cmd+Shift+L" { Err("already registered".into()) } else { Ok(()) }
        });
        assert_eq!(tried, vec![Which::Aside, Which::Toggle], "an empty field is not registered");
        assert_eq!(refused, vec![Refused { which: Which::Toggle, text: "Cmd+Shift+L".into() }]);
    }

    #[test]
    fn only_new_refusals_are_notified() {
        let toggle = Refused { which: Which::Toggle, text: "Cmd+Shift+L".into() };
        let aside = Refused { which: Which::Aside, text: "Ctrl+Alt+Espacee".into() };
        assert_eq!(newly_refused(&[], std::slice::from_ref(&toggle)), vec![toggle.clone()]);
        assert!(newly_refused(std::slice::from_ref(&toggle), std::slice::from_ref(&toggle)).is_empty(), "told once");
        assert_eq!(newly_refused(std::slice::from_ref(&toggle), &[toggle.clone(), aside.clone()]), vec![aside.clone()]);
        let other_text = Refused { which: Which::Toggle, text: "Cmd+Shift+K".into() };
        assert_eq!(newly_refused(std::slice::from_ref(&toggle), std::slice::from_ref(&other_text)), vec![other_text]);
    }

    #[test]
    fn refusal_notice_names_the_shortcut_and_points_to_settings() {
        assert_eq!(refusal_notice("fr", &[]), None);
        let toggle = Refused { which: Which::Toggle, text: "Cmd+Shift+L".into() };
        let (title, body) = refusal_notice("en", std::slice::from_ref(&toggle)).unwrap();
        assert_eq!(title, "Shortcut unavailable");
        assert_eq!(
            body,
            "“Start / stop listening” (Cmd+Shift+L) could not be turned on: another app already uses it, or it is misspelled. Pick another one in Settings › Audio & transcription."
        );
        let (title, body) = refusal_notice("fr", std::slice::from_ref(&toggle)).unwrap();
        assert_eq!(title, "Raccourci indisponible");
        assert_eq!(
            body,
            "« Démarrer / arrêter l’écoute » (Cmd+Shift+L) n’a pas pu être activé : il est déjà pris par une autre app, ou mal écrit. Choisissez-en un autre dans Réglages › Audio & transcription."
        );
        let both = [toggle, Refused { which: Which::Aside, text: "Ctrl+Alt+Espacee".into() }];
        let (title, body) = refusal_notice("en", &both).unwrap();
        assert_eq!(title, "Shortcuts unavailable");
        assert!(body.starts_with("“Start / stop listening” (Cmd+Shift+L) and “Aside (hold)” (Ctrl+Alt+Espacee) could not"), "{body}");
        let (title, body) = refusal_notice("fr", &both).unwrap();
        assert_eq!(title, "Raccourcis indisponibles");
        assert!(
            body.starts_with("« Démarrer / arrêter l’écoute » (Cmd+Shift+L) et « Aparté (maintenir) » (Ctrl+Alt+Espacee) n’ont pas"),
            "{body}"
        );
    }

    #[test]
    fn actions_en_ligne_de_commande() {
        let a = |v: &[&str]| cli_action(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["steno-app", "--toggle"]), Some(CliAction::Toggle));
        assert_eq!(a(&["steno-app", "--autostart", "--aside"]), Some(CliAction::Aside));
        assert_eq!(a(&["steno-app", "--note"]), Some(CliAction::Note));
        assert_eq!(a(&["steno-app", "--mark"]), Some(CliAction::Mark));
        assert_eq!(a(&["steno-app", "--show"]), Some(CliAction::Show));
        assert_eq!(a(&["--toggle"]), None, "le nom du programme n'est pas une action");
        assert_eq!(a(&["steno-app", "--autostart"]), None);
        assert_eq!(a(&[]), None);
    }

    #[test]
    fn commande_entre_guillemets() {
        assert_eq!(quote("/usr/bin/steno-app"), "/usr/bin/steno-app");
        assert_eq!(quote("/home/a/Mes Apps/Steno.AppImage"), "'/home/a/Mes Apps/Steno.AppImage'");
        assert_eq!(quote("/opt/l'app/steno"), r"'/opt/l'\''app/steno'");
    }
}
