//! The island (macOS, #535): while listening, a small pill at the top centre of the screen
//! with the menu bar, just below it (on a Mac with a camera notch, it hangs from the notch). It
//! shows that Sténo is listening (a small waveform and the elapsed time); on hover it expands
//! with the last sentences, Stop and Ask (`#/island`, `app/ui/src/routes/Island.svelte`).
//!
//! The window is transparent and larger than the pill: mouse events pass through it while the
//! island is collapsed, and the cursor position is polled to expand it on hover (a window that
//! ignores mouse events gets no hover events). It is hidden when listening is off, when
//! `audio.island` is off, and while the main window is in the foreground. It is excluded from
//! screen capture where macOS honours it; the transcript preview only shows on hover anyway.
//!
//! Without native code (`unsafe` is forbidden in this crate), the window stays at the floating
//! level, below the menu bar: it cannot cover the menu bar around the notch.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use steno_core::events::LiveState;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

pub(crate) const LABEL: &str = "island";
/// Window size, in logical points: room for the expanded island; transparent around it.
const WIDTH: f64 = 400.0;
const HEIGHT: f64 = 236.0;
/// Collapsed island, in logical points, at the top centre of the window.
const PILL_WIDTH: f64 = 210.0;
const PILL_HEIGHT: f64 = 32.0;
/// Space between the menu bar and the island, in logical points.
const GAP: f64 = 4.0;
/// How often the cursor position is read while the island is shown.
const POLL: Duration = Duration::from_millis(100);
/// Event sent to the island window when it expands or collapses.
const EXPAND_EVENT: &str = "steno://island";

/// The main window is the key window: the island is hidden meanwhile.
static MAIN_FOCUSED: AtomicBool = AtomicBool::new(false);
static SHOWN: AtomicBool = AtomicBool::new(false);
static EXPANDED: AtomicBool = AtomicBool::new(false);

/// Whether the island shows: a meeting is being listened to (or paused), the setting is on and
/// the main window is not in the foreground.
pub(crate) fn should_show(st: &LiveState, enabled: bool, main_focused: bool) -> bool {
    enabled && !main_focused && st.meeting.is_some() && matches!(st.state.as_str(), "listening" | "paused")
}

/// Top-left corner of the island window (physical pixels): centred on the monitor, just below
/// the top of its work area (the bottom of the menu bar).
fn window_position(monitor_x: f64, monitor_width: f64, work_top: f64, scale: f64) -> (f64, f64) {
    (monitor_x + (monitor_width - WIDTH * scale) / 2.0, work_top + GAP * scale)
}

/// Whether the cursor (desktop coordinates, physical pixels) is over the island: over the pill
/// while collapsed, over the whole window while expanded. `window` is the window's top-left
/// corner.
fn hovered(cursor: (f64, f64), window: (f64, f64), scale: f64, expanded: bool) -> bool {
    let (w, h) = if expanded { (WIDTH, HEIGHT) } else { (PILL_WIDTH, PILL_HEIGHT) };
    let left = window.0 + (WIDTH - w) / 2.0 * scale;
    let top = window.1;
    cursor.0 >= left && cursor.0 <= left + w * scale && cursor.1 >= top && cursor.1 <= top + h * scale
}

/// Creates the hidden island window and starts following the cursor (macOS only).
pub(crate) fn setup(app: &AppHandle) -> tauri::Result<()> {
    if !cfg!(target_os = "macos") {
        return Ok(());
    }
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html#/island".into()))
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
        .build()?;
    let _ = window.set_ignore_cursor_events(true);
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(POLL).await;
            follow_cursor(&handle);
        }
    });
    Ok(())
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
    let over = hovered((cursor.x, cursor.y), (position.x as f64, position.y as f64), scale, expanded);
    if over != expanded {
        set_expanded(app, &window, over);
    }
}

fn set_expanded(app: &AppHandle, window: &tauri::WebviewWindow, expanded: bool) {
    EXPANDED.store(expanded, Ordering::SeqCst);
    let _ = window.set_ignore_cursor_events(!expanded);
    let _ = app.emit_to(LABEL, EXPAND_EVENT, serde_json::json!({ "expanded": expanded }));
}

/// Shows or hides the island for this live state (called on every `Live` event, on settings
/// changes and when the main window gains or loses focus).
pub(crate) fn refresh(app: &AppHandle, st: &LiveState) {
    let Some(window) = app.get_webview_window(LABEL) else { return };
    let enabled = app.try_state::<crate::AppState>().map(|s| s.core.settings().audio.island).unwrap_or(false);
    let show = should_show(st, enabled, MAIN_FOCUSED.load(Ordering::SeqCst));
    if SHOWN.swap(show, Ordering::SeqCst) == show {
        return;
    }
    if show {
        place(app, &window);
        let _ = window.show();
    } else {
        set_expanded(app, &window, false);
        let _ = window.hide();
    }
}

/// The main window gained or lost the focus.
pub(crate) fn main_focused(app: &AppHandle, focused: bool) {
    MAIN_FOCUSED.store(focused, Ordering::SeqCst);
    if let Some(st) = app.try_state::<crate::AppState>() {
        refresh(app, &st.core.live_state());
    }
}

/// Puts the window at the top centre of the monitor with the menu bar.
fn place(app: &AppHandle, window: &tauri::WebviewWindow) {
    let Ok(Some(monitor)) = app.primary_monitor() else { return };
    let scale = monitor.scale_factor();
    let work_top = monitor.work_area().position.y as f64;
    let (x, y) = window_position(monitor.position().x as f64, monitor.size().width as f64, work_top, scale);
    let _ = window.set_position(PhysicalPosition::new(x, y));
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
    fn centred_below_the_menu_bar() {
        // Retina built-in screen, 3024 px wide, menu bar 74 px high (37 pt with a notch).
        assert_eq!(window_position(0.0, 3024.0, 74.0, 2.0), (1112.0, 82.0));
        // Screen to the right of the main one, at scale 1, menu bar 24 px.
        assert_eq!(window_position(3024.0, 1920.0, 24.0, 1.0), (3784.0, 28.0));
    }

    #[test]
    fn hover_covers_the_pill_then_the_expanded_island() {
        let window = (1000.0, 100.0);
        let centre = window.0 + WIDTH / 2.0;
        // Collapsed: over the pill only, not over the transparent sides.
        assert!(hovered((centre, 110.0), window, 1.0, false));
        assert!(!hovered((window.0 + 10.0, 110.0), window, 1.0, false));
        assert!(!hovered((centre, 100.0 + PILL_HEIGHT + 5.0), window, 1.0, false));
        // Expanded: the whole window, so moving down to the buttons keeps it open.
        assert!(hovered((window.0 + 10.0, 100.0 + HEIGHT - 5.0), window, 1.0, true));
        assert!(!hovered((centre, 100.0 + HEIGHT + 5.0), window, 1.0, true));
        // Retina: the pill is twice as large in physical pixels.
        assert!(hovered((window.0 + WIDTH, 100.0 + 2.0 * PILL_HEIGHT - 1.0), window, 2.0, false));
    }
}
