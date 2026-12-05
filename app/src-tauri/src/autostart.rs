//! Launch at login (#406): the system entry (`~/Library/LaunchAgents/Steno.plist` on macOS,
//! `~/.config/autostart/Steno.desktop` on Linux) follows `profile.launch_at_login`, at start
//! and whenever the settings are saved.

use steno_core::core::Core;
use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;

/// What to do with the system entry.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Write it, with the app's current path and arguments.
    Write,
    /// Remove it.
    Remove,
    /// Leave it as it is.
    Leave,
}

/// The choice to follow: the saved one, else, for an install that predates the setting, what
/// the system holds today (Sténo used to register itself at first run, and the user may have
/// removed the entry by hand since). Nothing on a first run: the first-launch assistant asks,
/// and saving its answer applies it. `registered` is `None` when the system could not say.
fn wanted(setting: Option<bool>, first_run: bool, registered: Option<bool>) -> Option<bool> {
    match setting {
        Some(on) => Some(on),
        None if first_run => None,
        None => registered,
    }
}

/// What makes the system entry match `wanted`. `refresh` rewrites an entry that is already
/// there: the app may have moved since it was written (to `/Applications`, for example).
fn step(wanted: bool, registered: Option<bool>, refresh: bool) -> Step {
    match (wanted, registered) {
        (true, Some(true)) if !refresh => Step::Leave,
        (true, _) => Step::Write,
        (false, Some(false)) => Step::Leave,
        (false, _) => Step::Remove,
    }
}

/// Whether the system entry exists, `None` (logged) when the system could not say.
fn registered(app: &AppHandle) -> Option<bool> {
    app.autolaunch().is_enabled().inspect_err(|e| tracing::warn!("launch at login state: {e}")).ok()
}

fn run(app: &AppHandle, step: Step) {
    let done = match step {
        Step::Write => app.autolaunch().enable(),
        Step::Remove => app.autolaunch().disable(),
        Step::Leave => return,
    };
    if let Err(e) = done {
        tracing::warn!("launch at login ({step:?}): {e}");
    }
}

/// At start: applies the saved choice (rewriting the entry with the current path). For an
/// install that predates the setting, keeps the entry as it is and saves what it found, so
/// Settings shows the truth.
pub(crate) fn apply_at_start(app: &AppHandle, core: &Core, first_run: bool) {
    let mut settings = core.settings();
    let registered = registered(app);
    let Some(on) = wanted(settings.profile.launch_at_login, first_run, registered) else { return };
    if settings.profile.launch_at_login.is_none() {
        settings.profile.launch_at_login = Some(on);
        if let Err(e) = core.save_settings(settings) {
            tracing::warn!("saving the launch at login setting: {e:#}");
        }
    }
    run(app, step(on, registered, true));
}

/// After the settings changed (`settings_changed`): applies the choice, if there is one.
pub(crate) fn apply(app: &AppHandle, setting: Option<bool>) {
    let Some(on) = setting else { return };
    let registered = registered(app);
    run(app, step(on, registered, false));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_choice_wins() {
        for first_run in [true, false] {
            for registered in [Some(true), Some(false), None] {
                assert_eq!(wanted(Some(true), first_run, registered), Some(true));
                assert_eq!(wanted(Some(false), first_run, registered), Some(false));
            }
        }
    }

    #[test]
    fn first_run_waits_for_the_assistant() {
        assert_eq!(wanted(None, true, Some(false)), None);
        assert_eq!(wanted(None, true, Some(true)), None);
    }

    /// An install from before the setting keeps what the system holds, entry removed by hand
    /// included; nothing is decided when the system cannot say.
    #[test]
    fn an_existing_install_keeps_its_entry() {
        assert_eq!(wanted(None, false, Some(true)), Some(true));
        assert_eq!(wanted(None, false, Some(false)), Some(false));
        assert_eq!(wanted(None, false, None), None);
    }

    #[test]
    fn steps_make_the_entry_match() {
        assert_eq!(step(true, Some(false), false), Step::Write);
        assert_eq!(step(true, Some(true), false), Step::Leave);
        assert_eq!(step(true, Some(true), true), Step::Write, "rewritten at start with the current path");
        assert_eq!(step(true, None, false), Step::Write);
        assert_eq!(step(false, Some(true), false), Step::Remove);
        assert_eq!(step(false, Some(false), true), Step::Leave);
        assert_eq!(step(false, None, false), Step::Remove);
    }
}
