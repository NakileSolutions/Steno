//! "Quit Sténo" while a meeting is live: ask first, then end the meeting properly (#409).
//!
//! Covered: the menu bar menu's "Quit Sténo" and, on macOS, ⌘Q while a Sténo window is in
//! front (the app menu's Quit item is replaced by one of ours: AppKit's `terminate:` would
//! quit without asking, tao does not implement `applicationShouldTerminate:`). Dock → Quit,
//! logout and Mac restart still go through `RunEvent::Exit`: the meeting left live is closed
//! at its last sentence at the next start.

use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager};

/// Id of the app menu's Quit item (macOS): distinct from the tray menu's `quit`.
pub(crate) const APP_MENU_QUIT: &str = "app-quit";

/// The confirmation is on screen: a second "Quit" does not open another one.
static ASKING: AtomicBool = AtomicBool::new(false);

/// The app menu's Quit item, relabelled with the tray menu (settings language).
#[cfg(target_os = "macos")]
struct AppMenuQuit(tauri::menu::MenuItem<tauri::Wry>);

fn lang(app: &AppHandle) -> &'static str {
    app.try_state::<crate::AppState>().map(|st| st.core.settings().lang()).unwrap_or("fr")
}

/// Only the macOS app menu has this item (the tray menu has its own label, `tray.rs`).
#[cfg(any(target_os = "macos", test))]
fn quit_label(lang: &str) -> String {
    steno_core::i18n::tr(lang, "Quitter Sténo", "Quit Sténo")
}

/// Texts of the confirmation: message, confirm button, cancel button.
fn confirm_texts(lang: &str) -> (String, String, String) {
    let tr = |fr: &str, en: &str| steno_core::i18n::tr(lang, fr, en);
    (
        tr(
            "Une écoute est en cours. Quitter Sténo arrête l'écoute et termine la réunion.",
            "Sténo is listening. Quitting stops listening and ends the meeting.",
        ),
        tr("Arrêter et quitter", "Stop and quit"),
        tr("Annuler", "Cancel"),
    )
}

/// A meeting is live. A failed read counts as one: asking for nothing, or waiting a few
/// seconds more, is better than cutting a meeting short.
pub(crate) fn meeting_live(app: &AppHandle) -> bool {
    app.try_state::<crate::AppState>().is_some_and(|st| live_in(st.core.db()))
}

/// Same, read from `db`.
fn live_in(db: &steno_core::db::Db) -> bool {
    match db.live_meeting() {
        Ok(m) => m.is_some(),
        Err(e) => {
            tracing::warn!("quit: live meeting unknown, taken as live: {e:#}");
            true
        }
    }
}

/// "Quit Sténo" (menu bar menu, ⌘Q): asks first while a meeting is live, then quits. Called on
/// the main thread: the database is read in the background (not queued behind a menu action).
pub(crate) fn request_quit(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || ask_then_quit(&app));
}

fn ask_then_quit(app: &AppHandle) {
    if !meeting_live(app) {
        crate::quit(app);
        return;
    }
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    let (text, confirm, cancel) = confirm_texts(lang(app));
    let handle = app.clone();
    app.dialog()
        .message(text)
        .title("Sténo")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(confirm, cancel))
        .show(move |ok| {
            ASKING.store(false, Ordering::SeqCst);
            if ok {
                // `quit` reads the database: not on the thread of the dialog's answer.
                tauri::async_runtime::spawn_blocking(move || crate::quit(&handle));
            }
        });
}

/// macOS: replaces the app menu's predefined Quit (⌘Q) by an item that goes through
/// `request_quit`. Without a default menu (or with another layout), nothing changes.
#[cfg(target_os = "macos")]
pub(crate) fn take_over_app_menu_quit(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{MenuItem, MenuItemKind};
    let Some(menu) = app.menu() else { return Ok(()) };
    let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.into_iter().next() else { return Ok(()) };
    let Some(MenuItemKind::Predefined(predefined)) = app_menu.items()?.pop() else { return Ok(()) };
    if !predefined.text()?.starts_with("Quit") {
        return Ok(());
    }
    let item = MenuItem::with_id(app, APP_MENU_QUIT, quit_label(lang(app)), true, Some("CmdOrCtrl+Q"))?;
    app_menu.remove(&predefined)?;
    app_menu.append(&item)?;
    app.manage(AppMenuQuit(item));
    Ok(())
}

/// Settings saved: the app menu's Quit item follows the language.
pub(crate) fn relabel(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    if let Some(item) = app.try_state::<AppMenuQuit>() {
        let _ = item.0.set_text(quit_label(lang(app)));
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation_in_both_languages() {
        let (fr, fr_ok, fr_cancel) = confirm_texts("fr");
        let (en, en_ok, en_cancel) = confirm_texts("en");
        assert!(fr.starts_with("Une écoute est en cours") && en.starts_with("Sténo is listening"));
        assert_eq!((fr_ok.as_str(), fr_cancel.as_str()), ("Arrêter et quitter", "Annuler"));
        assert_eq!((en_ok.as_str(), en_cancel.as_str()), ("Stop and quit", "Cancel"));
        assert_eq!((quit_label("fr").as_str(), quit_label("en").as_str()), ("Quitter Sténo", "Quit Sténo"));
    }

    /// Only a live meeting asks first; a database that cannot be read counts as one.
    #[test]
    fn a_failed_read_counts_as_a_live_meeting() {
        use steno_core::db::Db;
        use steno_core::model::Meeting;
        let meeting = |id: &str, status: &str| Meeting {
            id: id.into(),
            title: Some("Synthetic weekly sync".into()),
            title_source: Some("user".into()),
            started_at: "2026-11-26T10:00:00+01:00".into(),
            ended_at: None,
            status: status.into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        };
        let db = Db::open_in_memory().unwrap();
        assert!(!live_in(&db), "no meeting");
        db.insert_meeting(&meeting("m1", "done")).unwrap();
        assert!(!live_in(&db), "only an ended meeting");
        db.insert_meeting(&meeting("m2", "live")).unwrap();
        assert!(live_in(&db));
        // An empty database without Sténo's tables: the read fails.
        let unreadable = Db::open_read_only(std::path::Path::new(":memory:")).unwrap();
        assert!(unreadable.live_meeting().is_err());
        assert!(live_in(&unreadable));
    }
}
