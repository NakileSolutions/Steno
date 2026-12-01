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
    let Some(st) = app.try_state::<crate::AppState>() else { return false };
    match st.core.db().live_meeting() {
        Ok(m) => m.is_some(),
        Err(e) => {
            tracing::warn!("quit: live meeting unknown, taken as live: {e:#}");
            true
        }
    }
}

/// "Quit Sténo" (menu bar menu, ⌘Q): asks first while a meeting is live, then quits.
pub(crate) fn request_quit(app: &AppHandle) {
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
                crate::quit(&handle);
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
}
