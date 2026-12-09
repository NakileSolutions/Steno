//! The app icon chosen in Settings → Profile (`profile.app_icon`): in the Dock on macOS, on the
//! windows on Linux (window lists and docks that read the window's own icon, under X11; GNOME
//! under Wayland shows the icon of the desktop entry instead). The images are made by
//! `app/ui/scripts/app-icons.mjs`. The bundle's own icon is still the one macOS shows while
//! Sténo is not running, in the Finder and in notifications: an app cannot change it.

use std::sync::Mutex;
use tauri::AppHandle;

/// The icon last applied, so that a settings change that keeps it does nothing.
static APPLIED: Mutex<Option<String>> = Mutex::new(None);

/// PNG of icon `id` (512 × 512); `None` for `classic`, the bundle's own icon.
fn variant(id: &str) -> Option<&'static [u8]> {
    Some(match id {
        "paper" => include_bytes!("../icons/variants/paper.png"),
        "ocean" => include_bytes!("../icons/variants/ocean.png"),
        "lagoon" => include_bytes!("../icons/variants/lagoon.png"),
        "forest" => include_bytes!("../icons/variants/forest.png"),
        "olive" => include_bytes!("../icons/variants/olive.png"),
        "sand" => include_bytes!("../icons/variants/sand.png"),
        "terracotta" => include_bytes!("../icons/variants/terracotta.png"),
        "peony" => include_bytes!("../icons/variants/peony.png"),
        "dusk" => include_bytes!("../icons/variants/dusk.png"),
        "amethyst" => include_bytes!("../icons/variants/amethyst.png"),
        "graphite" => include_bytes!("../icons/variants/graphite.png"),
        "midnight" => include_bytes!("../icons/variants/midnight.png"),
        _ => return None,
    })
}

/// Shows icon `id` (as resolved by `ProfileSettings::app_icon_shown`) in the Dock (macOS) or on
/// every open window (Linux). Main thread. At start with the bundle's icon, nothing changes.
pub(crate) fn apply(app: &AppHandle, id: &str) {
    {
        let mut applied = APPLIED.lock().unwrap_or_else(|e| e.into_inner());
        let unchanged = applied.as_deref().map_or(variant(id).is_none(), |last| last == id);
        if unchanged {
            return;
        }
        *applied = Some(id.to_string());
    }
    #[cfg(target_os = "macos")]
    mac::set_dock_icon(variant(id).unwrap_or(include_bytes!("../icons/icon.png")));
    #[cfg(not(target_os = "macos"))]
    for window in tauri::Manager::webview_windows(app).values() {
        set_window_icon(app, window, id);
    }
    #[cfg(target_os = "macos")]
    let _ = app;
}

/// Gives a window created after the choice the icon chosen (Linux; macOS windows have none).
pub(crate) fn apply_to_new_window(app: &AppHandle, window: &tauri::WebviewWindow) {
    #[cfg(not(target_os = "macos"))]
    {
        let applied = APPLIED.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(id) = applied.filter(|id| variant(id).is_some()) {
            set_window_icon(app, window, &id);
        }
    }
    #[cfg(target_os = "macos")]
    let _ = (app, window);
}

#[cfg(not(target_os = "macos"))]
fn set_window_icon(app: &AppHandle, window: &tauri::WebviewWindow, id: &str) {
    let result = match variant(id) {
        Some(png) => tauri::image::Image::from_bytes(png).and_then(|i| window.set_icon(i)),
        None => match app.default_window_icon() {
            Some(i) => window.set_icon(i.clone()),
            None => Ok(()),
        },
    };
    if let Err(e) = result {
        tracing::warn!("window icon `{id}`: {e}");
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::AllocAnyThread;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::{MainThreadMarker, NSData};

    /// Replaces the Dock icon while the app runs (`NSApplication.applicationIconImage`).
    #[expect(unsafe_code, reason = "`setApplicationIconImage` is unsafe because it may not accept `None`")]
    pub(super) fn set_dock_icon(png: &[u8]) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let data = NSData::with_bytes(png);
        let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
            tracing::warn!("Dock icon: unreadable image");
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: the binding is unsafe only because AppKit may not accept `None`; a valid
        // NSImage is passed, and AppKit is called on the main thread (checked above).
        unsafe { app.setApplicationIconImage(Some(&image)) };
    }
}

#[cfg(test)]
mod tests {
    /// Every icon of the core's list has its image but `theme` (resolved before) and `classic`
    /// (the bundle's own), and no other id has one.
    #[test]
    fn every_icon_has_an_image() {
        for id in ["theme", "classic"] {
            assert!(super::variant(id).is_none());
        }
        for id in steno_core::settings::APP_ICONS.iter().filter(|i| !["theme", "classic"].contains(*i)) {
            let png = super::variant(id).unwrap_or_else(|| panic!("no image for `{id}`"));
            assert_eq!(&png[1..4], b"PNG", "{id}");
        }
        assert!(super::variant("../icon").is_none());
    }
}
