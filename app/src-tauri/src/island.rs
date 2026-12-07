//! The island (macOS, #535): while listening, a small black island at the top centre of the
//! screen with the menu bar. It shows that Sténo is listening (a small waveform and the elapsed
//! time); on hover it expands with the last sentences, Stop and Ask (`#/island`,
//! `app/ui/src/routes/Island.svelte`).
//!
//! - **Screen with a camera notch**: the island merges with the notch. The window sits at the
//!   very top of the screen, above the menu bar (status window level), and the collapsed island
//!   is the notch widened by two "ears" on either side of it: the dot and the waveform on the
//!   left, the time on the right. It expands downwards from the notch.
//! - **Other screens**: the same island as a pill just below the menu bar.
//!
//! The window is transparent and larger than the island: mouse events pass through it while the
//! island is collapsed, and the cursor position is polled to expand it on hover (a window that
//! ignores mouse events gets no hover events). It is hidden when listening is off, when
//! `audio.island` is off, and while the main window is in the foreground. The window is created
//! when the island first shows, and destroyed once it has stayed hidden a while (`windows.rs`).
//! It is excluded from screen capture where macOS honours it; the transcript preview only shows
//! on hover anyway.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use steno_core::events::LiveState;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

pub(crate) const LABEL: &str = "island";
/// Window width, in logical points: room for the expanded island; transparent around it.
const WIDTH: f64 = 400.0;
/// Height of the expanded island below the notch (or of the whole window without a notch).
const HEIGHT: f64 = 236.0;
/// Collapsed island without a notch, in logical points, at the top centre of the window.
const PILL_WIDTH: f64 = 210.0;
const PILL_HEIGHT: f64 = 32.0;
/// With a notch: width of each side of the collapsed island (`--ear` in `Island.svelte`).
const EAR: f64 = 72.0;
/// Space between the menu bar and the island when there is no notch, in logical points.
const GAP: f64 = 4.0;
/// How often the cursor position is read while the island is shown.
const POLL: Duration = Duration::from_millis(100);
/// Event sent to the island window: expanded or not, and the notch it merges with.
const EVENT: &str = "steno://island";

/// The main window is the key window: the island is hidden meanwhile.
static MAIN_FOCUSED: AtomicBool = AtomicBool::new(false);
static SHOWN: AtomicBool = AtomicBool::new(false);
static EXPANDED: AtomicBool = AtomicBool::new(false);
/// Notch of the screen the island is on, when it was last placed.
static NOTCH: Mutex<Option<Notch>> = Mutex::new(None);

/// Size of a camera notch, in logical points.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Notch {
    width: f64,
    height: f64,
}

/// Whether the island shows: a meeting is being listened to (or paused), the setting is on and
/// the main window is not in the foreground.
pub(crate) fn should_show(st: &LiveState, enabled: bool, main_focused: bool) -> bool {
    enabled && !main_focused && st.meeting.is_some() && matches!(st.state.as_str(), "listening" | "paused")
}

/// Notch from a screen's top safe-area inset and the width left between its two top auxiliary
/// areas (points): none when the screen reports no inset.
#[cfg(any(target_os = "macos", test))]
fn notch_from(top_inset: f64, width_between: f64) -> Option<Notch> {
    (top_inset > 0.0 && width_between > 0.0).then_some(Notch { width: width_between, height: top_inset })
}

/// Window height, in logical points: the expanded island, below the notch when there is one.
fn window_height(notch: Option<Notch>) -> f64 {
    HEIGHT + notch.map_or(0.0, |n| n.height)
}

/// Top-left corner of the island window (physical pixels), centred on the monitor: at its very
/// top with a notch, else just below the top of its work area (the bottom of the menu bar).
fn window_position(monitor: (f64, f64), monitor_width: f64, work_top: f64, scale: f64, notch: Option<Notch>) -> (f64, f64) {
    let x = monitor.0 + (monitor_width - WIDTH * scale) / 2.0;
    match notch {
        Some(_) => (x, monitor.1),
        None => (x, work_top + GAP * scale),
    }
}

/// Size of the collapsed island, in logical points.
fn collapsed_size(notch: Option<Notch>) -> (f64, f64) {
    match notch {
        Some(n) => (n.width + 2.0 * EAR, n.height),
        None => (PILL_WIDTH, PILL_HEIGHT),
    }
}

/// Whether the cursor (desktop coordinates, physical pixels) is over the island: over the
/// collapsed island while collapsed, over the whole window while expanded. `window` is the
/// window's top-left corner.
fn hovered(cursor: (f64, f64), window: (f64, f64), scale: f64, expanded: bool, notch: Option<Notch>) -> bool {
    let (w, h) = if expanded { (WIDTH, window_height(notch)) } else { collapsed_size(notch) };
    let left = window.0 + (WIDTH - w) / 2.0 * scale;
    let top = window.1;
    cursor.0 >= left && cursor.0 <= left + w * scale && cursor.1 >= top && cursor.1 <= top + h * scale
}

/// Starts following the cursor (macOS only); the window is created when the island first shows
/// ([`refresh`]). Runs on the main thread (Tauri `setup`).
pub(crate) fn setup(app: &AppHandle) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(POLL).await;
            follow_cursor(&handle);
        }
    });
}

/// Creates the hidden island window. Main thread only. The notch goes in the page's address: an
/// event sent while the page is still loading would be lost. Not fatal: Sténo works without the
/// island.
fn create(app: &AppHandle, notch: Option<Notch>) -> Option<tauri::WebviewWindow> {
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(page(notch).into()))
        .title("Sténo")
        .inner_size(WIDTH, HEIGHT)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(false)
        // A click on Stop works at once, without first focusing the window.
        .accept_first_mouse(true)
        // Left out of screenshots and screen sharing where macOS honours it.
        .content_protected(true)
        .build();
    let window = match built {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!("island window: {e}");
            return None;
        }
    };
    let _ = window.set_ignore_cursor_events(true);
    #[cfg(target_os = "macos")]
    native::raise(&window);
    Some(window)
}

/// The island's page, with the notch it merges with (`?notch=<width>x<height>`, points).
fn page(notch: Option<Notch>) -> String {
    match notch {
        Some(n) => format!("index.html#/island?notch={}x{}", n.width, n.height),
        None => "index.html#/island".into(),
    }
}

/// Notch of the screen with the menu bar. Main thread only.
fn menu_bar_notch() -> Option<Notch> {
    #[cfg(target_os = "macos")]
    return native::menu_bar_screen_notch();
    #[cfg(not(target_os = "macos"))]
    None
}

fn current_notch() -> Option<Notch> {
    *NOTCH.lock().unwrap_or_else(|e| e.into_inner())
}

/// Expands or collapses the island from the cursor position.
fn follow_cursor(app: &AppHandle) {
    if !SHOWN.load(Ordering::SeqCst) {
        return;
    }
    let Some(window) = app.get_webview_window(LABEL) else { return };
    let (Ok(cursor), Ok(position), Ok(scale)) = (app.cursor_position(), window.outer_position(), window.scale_factor()) else {
        return;
    };
    let expanded = EXPANDED.load(Ordering::SeqCst);
    let over = hovered((cursor.x, cursor.y), (position.x as f64, position.y as f64), scale, expanded, current_notch());
    if over != expanded {
        set_expanded(app, &window, over);
    }
}

fn set_expanded(app: &AppHandle, window: &tauri::WebviewWindow, expanded: bool) {
    EXPANDED.store(expanded, Ordering::SeqCst);
    let _ = window.set_ignore_cursor_events(!expanded);
    emit_state(app, expanded);
}

/// Tells the island window whether it is expanded and which notch it merges with.
fn emit_state(app: &AppHandle, expanded: bool) {
    let notch = current_notch().map(|n| serde_json::json!({ "width": n.width, "height": n.height }));
    let _ = app.emit_to(LABEL, EVENT, serde_json::json!({ "expanded": expanded, "notch": notch }));
}

/// Shows or hides the island for this live state (called on every `Live` event, on settings
/// changes and when the main window gains or loses focus).
pub(crate) fn refresh(app: &AppHandle, st: &LiveState) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let enabled = app.try_state::<crate::AppState>().map(|s| s.core.settings().audio.island).unwrap_or(false);
    let show = should_show(st, enabled, MAIN_FOCUSED.load(Ordering::SeqCst));
    if SHOWN.swap(show, Ordering::SeqCst) == show {
        return;
    }
    if show {
        // Screens are read on the main thread (AppKit), then the window is placed and shown.
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let Some(window) = handle.get_webview_window(LABEL).or_else(|| create(&handle, menu_bar_notch())) else {
                // Shown again at the next change.
                SHOWN.store(false, Ordering::SeqCst);
                return;
            };
            place(&handle, &window);
            let _ = window.show();
        });
    } else if let Some(window) = app.get_webview_window(LABEL) {
        set_expanded(app, &window, false);
        let _ = window.hide();
    }
}

/// The main window gained or lost the focus. Called on the main thread: the live state, which
/// reads the database, is read in the background.
pub(crate) fn main_focused(app: &AppHandle, focused: bool) {
    MAIN_FOCUSED.store(focused, Ordering::SeqCst);
    let handle = app.clone();
    crate::off_main::queue(move || {
        if let Some(st) = handle.try_state::<crate::AppState>() {
            refresh(&handle, &st.core.live_state());
        }
    });
}

/// Puts the window at the top centre of the monitor with the menu bar, merged with its notch
/// when it has one. Main thread only.
fn place(app: &AppHandle, window: &tauri::WebviewWindow) {
    let notch = menu_bar_notch();
    *NOTCH.lock().unwrap_or_else(|e| e.into_inner()) = notch;
    let _ = window.set_size(LogicalSize::new(WIDTH, window_height(notch)));
    if let Ok(Some(monitor)) = app.primary_monitor() {
        let scale = monitor.scale_factor();
        let origin = (monitor.position().x as f64, monitor.position().y as f64);
        let work_top = monitor.work_area().position.y as f64;
        let (x, y) = window_position(origin, monitor.size().width as f64, work_top, scale, notch);
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
    emit_state(app, EXPANDED.load(Ordering::SeqCst));
}

/// The two AppKit calls Tauri does not offer: the notch of the screen with the menu bar, and a
/// window level above the menu bar.
#[cfg(target_os = "macos")]
mod native {
    use objc2_app_kit::{NSScreen, NSStatusWindowLevel, NSWindow, NSWindowCollectionBehavior};
    use objc2_foundation::MainThreadMarker;

    /// Notch of the screen with the menu bar (the first of `NSScreen.screens`), in points; `None`
    /// on a screen without one, or off the main thread.
    pub(super) fn menu_bar_screen_notch() -> Option<super::Notch> {
        let mtm = MainThreadMarker::new()?;
        let screen = NSScreen::screens(mtm).firstObject()?;
        let width = screen.frame().size.width - screen.auxiliaryTopLeftArea().size.width - screen.auxiliaryTopRightArea().size.width;
        super::notch_from(screen.safeAreaInsets().top, width)
    }

    /// Puts the island above the menu bar (status window level), on every Space and over
    /// full-screen apps.
    #[expect(unsafe_code, reason = "Tauri gives the NSWindow only as a raw pointer (`ns_window`)")]
    pub(super) fn raise(window: &tauri::WebviewWindow) {
        let Ok(ptr) = window.ns_window() else { return };
        if ptr.is_null() || MainThreadMarker::new().is_none() {
            return;
        }
        // SAFETY: `ns_window` returns the NSWindow that Tauri created for `window` and keeps
        // alive while `window` exists (checked non-null above); the reference does not outlive
        // this function, and AppKit is only called on the main thread (checked above).
        let ns_window: &NSWindow = unsafe { &*ptr.cast::<NSWindow>() };
        ns_window.setLevel(NSStatusWindowLevel);
        ns_window.setCollectionBehavior(
            ns_window.collectionBehavior()
                | NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listening(state: &str) -> LiveState {
        let mut st = LiveState { state: state.into(), ..LiveState::default() };
        st.meeting = Some(steno_core::model::Meeting {
            id: "m".into(),
            title: Some("Weekly sync".into()),
            title_source: None,
            started_at: String::new(),
            ended_at: None,
            status: "live".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        });
        st
    }

    const NOTCH_14: Notch = Notch { width: 185.0, height: 32.0 };

    #[test]
    fn shows_only_while_listening_with_the_main_window_in_the_background() {
        assert!(should_show(&listening("listening"), true, false));
        assert!(should_show(&listening("paused"), true, false));
        // Setting off, main window in the foreground, meeting being processed, nothing live.
        assert!(!should_show(&listening("listening"), false, false));
        assert!(!should_show(&listening("listening"), true, true));
        assert!(!should_show(&listening("processing"), true, false));
        assert!(!should_show(&LiveState::default(), true, false));
    }

    #[test]
    fn the_notch_goes_in_the_page_address() {
        assert_eq!(page(Some(NOTCH_14)), "index.html#/island?notch=185x32");
        assert_eq!(page(Some(Notch { width: 185.5, height: 37.0 })), "index.html#/island?notch=185.5x37");
        assert_eq!(page(None), "index.html#/island");
    }

    #[test]
    fn notch_only_when_the_screen_reports_one() {
        assert_eq!(notch_from(32.0, 185.0), Some(NOTCH_14));
        assert_eq!(notch_from(0.0, 1512.0), None, "no top inset: no notch");
        assert_eq!(notch_from(32.0, 0.0), None);
    }

    #[test]
    fn at_the_top_with_a_notch_below_the_menu_bar_without() {
        // Retina built-in screen, 3024 px wide: centred, at the top of the screen with a notch.
        assert_eq!(window_position((0.0, 0.0), 3024.0, 74.0, 2.0, Some(NOTCH_14)), (1112.0, 0.0));
        // Without a notch: just below the menu bar (24 px at scale 1), on a screen to the right.
        assert_eq!(window_position((3024.0, 0.0), 1920.0, 24.0, 1.0, None), (3784.0, 28.0));
        assert_eq!(window_height(Some(NOTCH_14)), HEIGHT + 32.0);
        assert_eq!(window_height(None), HEIGHT);
    }

    #[test]
    fn hover_covers_the_collapsed_island_then_the_expanded_one() {
        let window = (1000.0, 100.0);
        let centre = window.0 + WIDTH / 2.0;
        // Without a notch: over the pill only, not over the transparent sides.
        assert!(hovered((centre, 110.0), window, 1.0, false, None));
        assert!(!hovered((window.0 + 10.0, 110.0), window, 1.0, false, None));
        assert!(!hovered((centre, 100.0 + PILL_HEIGHT + 5.0), window, 1.0, false, None));
        // Expanded: the whole window, so moving down to the buttons keeps it open.
        assert!(hovered((window.0 + 10.0, 100.0 + HEIGHT - 5.0), window, 1.0, true, None));
        assert!(!hovered((centre, 100.0 + HEIGHT + 5.0), window, 1.0, true, None));
        // Retina: the pill is twice as large in physical pixels.
        assert!(hovered((window.0 + WIDTH, 100.0 + 2.0 * PILL_HEIGHT - 1.0), window, 2.0, false, None));
        // With a notch: the notch and its two ears, as high as the notch.
        let ears = (NOTCH_14.width + 2.0 * EAR) / 2.0;
        assert!(hovered((centre - ears + 1.0, 101.0), window, 1.0, false, Some(NOTCH_14)));
        assert!(!hovered((centre - ears - 1.0, 101.0), window, 1.0, false, Some(NOTCH_14)));
        assert!(!hovered((centre, 100.0 + NOTCH_14.height + 1.0), window, 1.0, false, Some(NOTCH_14)));
        assert!(hovered((centre, 100.0 + HEIGHT + NOTCH_14.height - 1.0), window, 1.0, true, Some(NOTCH_14)));
    }
}
