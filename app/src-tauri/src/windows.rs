//! Webview windows exist only while they are used. Each webview is a WebKit process holding a
//! whole copy of the interface, and a hidden window keeps it: after a day of meetings, the hidden
//! main window and menu bar panel held over 500 MB (`docs/spikes.md`, S5).
//!
//! - The main window and the menu bar panel are declared in `tauri.conf.json` with
//!   `"create": false` and created from that declaration the first time they are shown
//!   ([`get_or_create`]). The island creates its own window when it first shows (`island.rs`).
//! - A window that stays hidden for [`IDLE`] is destroyed ([`start_sweeping`]), and created again
//!   the next time it is needed. A minimised main window is not hidden: it stays.
//! - The app keeps running with no window at all: `RunEvent::ExitRequested` without an exit code
//!   is prevented in `lib.rs`.

use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// How long a window may stay hidden before it is destroyed. Long enough that closing the main
/// window and opening it again soon after is instant, and that a question typed in the panel
/// survives a short trip to another app.
pub(crate) const IDLE: Duration = Duration::from_secs(5 * 60);
/// How often hidden windows are checked.
const SWEEP: Duration = Duration::from_secs(30);
/// The windows created on demand and destroyed when left hidden.
const ON_DEMAND: [&str; 3] = ["main", "tray", crate::island::LABEL];

/// Since when each window of [`ON_DEMAND`] has been hidden, as last seen by the sweep.
static HIDDEN_SINCE: Mutex<[Option<Instant>; ON_DEMAND.len()]> = Mutex::new([None; ON_DEMAND.len()]);

/// The window `label` declared in `tauri.conf.json`, created hidden when it does not exist.
/// `route` (`/settings`, `/meetings/<id>?tab=report`…) replaces the declared URL's route when the
/// window is created: an event sent to a page that is still loading would be lost. Returns the
/// window and whether it was just created.
pub(crate) fn get_or_create(app: &AppHandle, label: &str, route: Option<&str>) -> Option<(WebviewWindow, bool)> {
    if let Some(w) = app.get_webview_window(label) {
        return Some((w, false));
    }
    let Some(declared) = app.config().app.windows.iter().find(|w| w.label == label) else {
        tracing::warn!("window `{label}` is not declared in tauri.conf.json");
        return None;
    };
    let mut config = declared.clone();
    if let Some(r) = route {
        config.url = WebviewUrl::App(page_with_route(r).into());
    }
    match WebviewWindowBuilder::from_config(app, &config).and_then(|b| b.build()) {
        Ok(w) => {
            tracing::info!("window `{label}` created");
            Some((w, true))
        }
        Err(e) => {
            tracing::warn!("window `{label}`: {e}");
            None
        }
    }
}

/// The interface's page opened at `route` (hash routing, `app/ui/src/lib/router.svelte.ts`).
fn page_with_route(route: &str) -> String {
    format!("index.html#{route}")
}

/// Checks the windows every [`SWEEP`] and destroys those hidden for [`IDLE`]. The check runs on
/// the main thread, where windows are shown, so a window cannot be shown between the check and
/// its destruction.
pub(crate) fn start_sweeping(app: &AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(SWEEP).await;
            let h = handle.clone();
            let _ = handle.run_on_main_thread(move || sweep(&h, Instant::now()));
        }
    });
}

fn sweep(app: &AppHandle, now: Instant) {
    let mut since = HIDDEN_SINCE.lock().unwrap_or_else(|e| e.into_inner());
    for (label, since) in ON_DEMAND.iter().zip(since.iter_mut()) {
        let Some(w) = app.get_webview_window(label) else {
            *since = None;
            continue;
        };
        // A minimised window is not visible for AppKit, but the user expects it in the Dock.
        let hidden = !w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false);
        if expired(since, hidden, now) {
            tracing::info!("window `{label}` hidden for {} s: destroyed", IDLE.as_secs());
            if let Err(e) = w.destroy() {
                tracing::warn!("window `{label}`: {e}");
            }
        }
    }
}

/// Updates `since` (when the window was first seen hidden) and tells whether it has now been
/// hidden for [`IDLE`]; `since` is cleared when it is.
fn expired(since: &mut Option<Instant>, hidden: bool, now: Instant) -> bool {
    if !hidden {
        *since = None;
        return false;
    }
    let first_seen = *since.get_or_insert(now);
    if now.duration_since(first_seen) >= IDLE {
        *since = None;
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destroyed_only_after_staying_hidden_for_the_whole_delay() {
        let t0 = Instant::now();
        let mut since = None;
        assert!(!expired(&mut since, true, t0), "first seen hidden");
        assert!(!expired(&mut since, true, t0 + IDLE - SWEEP));
        // Shown again in between: the delay starts over.
        assert!(!expired(&mut since, false, t0 + IDLE));
        assert_eq!(since, None);
        assert!(!expired(&mut since, true, t0 + IDLE + SWEEP));
        assert!(expired(&mut since, true, t0 + 2 * IDLE + SWEEP));
        assert_eq!(since, None, "a window created again starts with a fresh delay");
    }

    #[test]
    fn a_visible_window_is_never_destroyed() {
        let t0 = Instant::now();
        let mut since = None;
        for n in 0..100 {
            assert!(!expired(&mut since, false, t0 + n * IDLE));
        }
    }

    #[test]
    fn the_route_goes_in_the_page_hash() {
        assert_eq!(page_with_route("/settings"), "index.html#/settings");
        assert_eq!(page_with_route("/meetings/m1?tab=requests&request=r1"), "index.html#/meetings/m1?tab=requests&request=r1");
    }
}
