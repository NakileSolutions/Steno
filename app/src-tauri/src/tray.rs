//! Icône de la barre d'état (macOS : en haut à droite, à côté de l'heure ; Linux : zone
//! d'indicateurs, via libayatana-appindicator) et son menu natif : démarrer / arrêter l'écoute,
//! réunion en présentiel, pause, aparté, micro coupé, réunion confidentielle, demande rapide,
//! ouvrir l'app, réglages. Le menu suit l'état en direct (libellés mis à jour à chaque événement
//! `Live`).
//!
//! Sous Linux, le clic sur l'icône n'est pas remonté à l'app (seul le menu s'ouvre) : tout ce
//! que propose le panneau rapide (`#/tray`) doit donc aussi être dans le menu.

use crate::actions::Action;
use std::sync::atomic::{AtomicBool, Ordering};
use steno_core::events::LiveState;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, Wry};

/// Éléments du menu dont le libellé ou l'état change.
pub(crate) struct TrayItems {
    status: MenuItem<Wry>,
    toggle: MenuItem<Wry>,
    /// « Démarrer une réunion en présentiel » (masqué pendant l'écoute).
    room: MenuItem<Wry>,
    /// « Mettre l'écoute en pause » / « Reprendre l'écoute ».
    pause: MenuItem<Wry>,
    /// Aparté (rien de ce que vous dites n'entre dans le compte rendu).
    aside: CheckMenuItem<Wry>,
    confidential: CheckMenuItem<Wry>,
    mute: CheckMenuItem<Wry>,
    /// « Dernières réponses » : les 5 dernières demandes terminées.
    answers: Submenu<Wry>,
    /// Dernier état affiché : le menu n'est réécrit que s'il change (l'état en direct arrive
    /// jusqu'à 4 fois par seconde avec les niveaux ; sous Linux, chaque modification du menu
    /// repasse par D-Bus).
    shown: std::sync::Mutex<String>,
    quick: MenuItem<Wry>,
    live: MenuItem<Wry>,
    open: MenuItem<Wry>,
    settings: MenuItem<Wry>,
    quit: MenuItem<Wry>,
    /// A meeting was live at the last refresh: when it ends, the "Confidential meeting"
    /// checkbox is cleared (the choice only applies to one meeting).
    was_live: AtomicBool,
    /// Last content of "Latest answers" (language, ids and labels): rebuilt only if it changes.
    answers_shown: std::sync::Mutex<String>,
    /// Linux: the tray shows the listening icon (switched only when listening starts or stops).
    #[cfg(not(target_os = "macos"))]
    icon_listening: AtomicBool,
}

/// Fixed menu labels, in the settings language.
struct StaticLabels {
    aside: String,
    confidential: String,
    room: String,
    mute: String,
    answers: String,
    quick: String,
    live: String,
    open: String,
    settings: String,
    quit: String,
}

/// `local_only`: the local model is the main engine, so the panel can start and stop listening
/// but not take questions (`AgentCapabilities`): the item says so.
fn static_labels(lang: &str, local_only: bool) -> StaticLabels {
    StaticLabels {
        aside: l(lang, "Aparté (hors compte rendu)", "Aside (left out of the summary)"),
        confidential: l(lang, "Réunion confidentielle (aucune IA)", "Confidential meeting (no AI)"),
        room: l(lang, "Démarrer une réunion en présentiel", "Start an in-person meeting"),
        mute: l(lang, "Couper mon micro dans Sténo", "Mute my mic in Sténo"),
        answers: l(lang, "Dernières réponses", "Latest answers"),
        quick: if local_only {
            l(lang, "Panneau rapide (questions indisponibles avec l'IA locale)…", "Quick panel (no questions with the local AI)…")
        } else {
            l(lang, "Demande rapide…", "Quick request…")
        },
        live: l(lang, "Voir la transcription en direct", "Show live transcript"),
        open: l(lang, "Ouvrir Sténo", "Open Sténo"),
        settings: l(lang, "Réglages…", "Settings…"),
        quit: l(lang, "Quitter Sténo", "Quit Sténo"),
    }
}

/// Settings saved (language, shortcut): rewrites every menu label.
pub(crate) fn relabel(app: &AppHandle) {
    let Some(items) = app.try_state::<TrayItems>() else { return };
    let local_only = app.state::<crate::AppState>().core.agent_capabilities().local_only;
    let t = static_labels(core_lang(app), local_only);
    let _ = items.aside.set_text(t.aside);
    let _ = items.confidential.set_text(t.confidential);
    let _ = items.room.set_text(t.room);
    let _ = items.mute.set_text(t.mute);
    let _ = items.answers.set_text(t.answers);
    let _ = items.quick.set_text(t.quick);
    let _ = items.live.set_text(t.live);
    let _ = items.open.set_text(t.open);
    let _ = items.settings.set_text(t.settings);
    let _ = items.quit.set_text(t.quit);
    crate::quit::relabel(app);
    // State-dependent labels (status, pause): force the menu to be rewritten.
    items.shown.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let core = app.state::<crate::AppState>().core.clone();
    refresh(app, &core.live_state());
    refresh_answers(app);
}

/// Nombre de réponses listées dans le menu.
const RECENT_ANSWERS: i64 = 5;

/// Route de l'interface qui affiche une demande (même règle que la notification).
pub(crate) fn request_route(r: &steno_core::model::Request) -> String {
    match &r.meeting_id {
        Some(m) => format!("/meetings/{m}?tab=requests&request={}", r.id),
        None => format!("/search?request={}", r.id),
    }
}

/// Libellé court d'une réponse dans le menu.
fn answer_label(r: &steno_core::model::Request) -> String {
    let base = r.summary.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| r.query.clone());
    let icon = match r.status.as_str() {
        "done" => "",
        "error" => "⚠️ ",
        "cancelled" => "⊘ ",
        _ => "… ",
    };
    format!("{icon}{}", one_line(&base, 60))
}

/// Longest meeting or call title shown in the status line and the tooltip, in characters.
const TITLE_MAX_CHARS: usize = 48;

/// `text` on one line (line breaks, tabs and repeated spaces collapsed into one space), cut
/// after `max` characters (never inside a UTF-8 sequence) with "…" when it was longer.
fn one_line(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max {
        return collapsed;
    }
    let cut: String = collapsed.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

/// Reconstruit le sous-menu des dernières réponses.
pub(crate) fn refresh_answers(app: &AppHandle) {
    let Some(items) = app.try_state::<TrayItems>() else { return };
    let core = app.state::<crate::AppState>().core.clone();
    let recent = core.recent_requests(RECENT_ANSWERS).unwrap_or_default();
    // Meetings change often (titles, reports): the submenu is only rewritten when what it shows
    // does (on Linux, each change goes through D-Bus).
    let key = format!("{}|{:?}", core_lang(app), recent.iter().map(|r| (&r.id, answer_label(r))).collect::<Vec<_>>());
    {
        let mut shown = items.answers_shown.lock().unwrap_or_else(|e| e.into_inner());
        if *shown == key {
            return;
        }
        *shown = key;
    }
    if let Ok(old) = items.answers.items() {
        for it in old {
            let _ = items.answers.remove(&it);
        }
    }
    if recent.is_empty() {
        if let Ok(empty) = MenuItem::with_id(
            app,
            "answers-empty",
            l(core_lang(app), "Aucune réponse pour l'instant", "No answers yet"),
            false,
            None::<&str>,
        ) {
            let _ = items.answers.append(&empty);
        }
        return;
    }
    for r in &recent {
        if let Ok(it) = MenuItem::with_id(app, format!("req:{}", r.id), answer_label(r), true, None::<&str>) {
            let _ = items.answers.append(&it);
        }
    }
}

/// Texte du menu dans la langue des réglages.
fn l(lang: &str, fr: &str, en: &str) -> String {
    steno_core::i18n::tr(lang, fr, en)
}

/// Libellés selon l'état, en français (fonction pure, testée).
#[cfg(test)]
pub(crate) fn labels(st: &LiveState, shortcut: &str) -> (String, String) {
    labels_in(st, shortcut, "fr")
}

/// Libellés selon l'état, dans la langue donnée.
pub(crate) fn labels_in(st: &LiveState, shortcut: &str, lang: &str) -> (String, String) {
    let toggle_hint = if shortcut.is_empty() { String::new() } else { format!("  ({shortcut})") };
    let start = format!("{}{toggle_hint}", l(lang, "Démarrer l'écoute", "Start listening"));
    match (&st.meeting, st.call.active) {
        // The toggle item stops the meeting in every state, paused included.
        (Some(m), _) => (
            format!(
                "{} — {}",
                if capture_interrupted(st) {
                    l(lang, "⚠️ Capture audio interrompue", "⚠️ Audio capture interrupted")
                } else {
                    meeting_status(st, lang)
                },
                m.title.as_deref().map(|t| one_line(t, TITLE_MAX_CHARS)).unwrap_or_else(|| l(lang, "réunion", "meeting"))
            ),
            format!("{}{toggle_hint}", l(lang, "Arrêter l'écoute", "Stop listening")),
        ),
        // Nothing could be recorded: say so, and the toggle item opens the audio settings.
        (None, _) if capture_broken(st) => (
            l(lang, "⚠️ Capture audio indisponible", "⚠️ Audio capture unavailable"),
            l(lang, "Ouvrir les réglages audio…", "Open audio settings…"),
        ),
        (None, true) => {
            let title = st.call.title.as_deref().map(|t| one_line(t, TITLE_MAX_CHARS)).unwrap_or_else(|| l(lang, "sans titre", "untitled"));
            // French typography puts a space before the colon; English does not.
            (format!("{}{}{title}", call_label(st, lang), l(lang, " : ", ": ")), start)
        }
        (None, false) => (l(lang, "En attente — aucune écoute", "Idle — not listening"), start),
    }
}

/// Audio capture cannot work outside a meeting: the audio helper (sidecar) is missing or in
/// error. "Start listening" would only create a meeting with nothing recorded.
pub(crate) fn capture_broken(st: &LiveState) -> bool {
    st.meeting.is_none() && matches!(st.sidecar.as_str(), "error" | "missing")
}

/// The audio helper stopped during a meeting: nothing is transcribed until it restarts. Not
/// while the meeting is being stopped.
fn capture_interrupted(st: &LiveState) -> bool {
    st.meeting.is_some() && st.state != "processing" && matches!(st.sidecar.as_str(), "error" | "missing")
}

/// Settings screen the toggle item opens while audio capture is broken.
const AUDIO_SETTINGS_ROUTE: &str = "/settings?section=audio";

/// Tooltip of the icon: the status line, and the capture error's first line (cut) when audio
/// capture is broken or interrupted.
fn tooltip(st: &LiveState, status: &str) -> String {
    let error = st
        .last_error
        .as_deref()
        .filter(|_| capture_broken(st) || capture_interrupted(st))
        .and_then(|e| e.lines().map(str::trim).find(|l| !l.is_empty()));
    match error {
        Some(e) => {
            let short: String = e.chars().take(80).collect();
            let more = if e.chars().count() > 80 { "…" } else { "" };
            format!("Sténo — {status}\n{}{more}", short.trim_end())
        }
        None => format!("Sténo — {status}"),
    }
}

/// Libellé de l'élément pause / reprise selon l'état.
pub(crate) fn pause_label(st: &LiveState, lang: &str) -> String {
    if st.state == "paused" {
        l(lang, "Reprendre l'écoute", "Resume listening")
    } else {
        l(lang, "Mettre l'écoute en pause", "Pause listening")
    }
}

/// Start of the status line during a meeting. A state this menu does not know is shown as
/// listening, as before.
fn meeting_status(st: &LiveState, lang: &str) -> String {
    match st.state.as_str() {
        "paused" => l(lang, "⏸ En pause", "⏸ Paused"),
        "processing" => l(lang, "Traitement", "Processing"),
        _ => l(lang, "● Écoute en cours", "● Listening"),
    }
}

/// Text next to the menu bar icon: the recording dot while listening, a pause marker while
/// paused, nothing when nothing is being recorded (no meeting, or the meeting is finishing).
pub(crate) fn menu_bar_title(st: &LiveState) -> Option<&'static str> {
    st.meeting.as_ref()?;
    match st.state.as_str() {
        "paused" => Some("‖"),
        "processing" => None,
        _ => Some("●"),
    }
}

/// Shortcut shown next to "Start listening": none under Wayland, where the app's global
/// shortcuts do nothing, nor when the shortcut could not be registered.
fn toggle_hint(core: &steno_core::core::Core) -> String {
    let wayland = steno_core::permissions::session_type().as_deref() == Some("wayland");
    menu_hint(&core.settings().audio.shortcuts.toggle, wayland, crate::shortcuts::toggle_registered())
}

/// Shortcut to show in the menu (pure function, tested).
fn menu_hint(shortcut: &str, wayland: bool, registered: bool) -> String {
    if wayland || !registered { String::new() } else { shortcut.to_string() }
}

/// The toggle shortcut was registered or refused: rewrites the "Start listening" label. Called
/// on the main thread.
pub(crate) fn refresh_shortcut(app: &AppHandle) {
    let handle = app.clone();
    crate::off_main::queue(move || resync(&handle));
}

/// « Appel Teams détecté », « Appel Slack détecté », « Appel détecté dans le navigateur ».
fn call_label(st: &LiveState, lang: &str) -> String {
    match (st.call.app.as_deref(), st.call.app_name.as_deref()) {
        (Some("browser"), _) => l(lang, "Appel détecté dans le navigateur", "Call detected in the browser"),
        (Some("teams"), _) => l(lang, "Appel Teams détecté", "Teams call detected"),
        (_, Some(name)) => {
            let name = name.split(" (").next().unwrap_or(name);
            l(lang, &format!("Appel {name} détecté"), &format!("{name} call detected"))
        }
        _ => l(lang, "Appel détecté", "Call detected"),
    }
}

pub(crate) fn setup(app: &AppHandle) -> tauri::Result<()> {
    let core = app.state::<crate::AppState>().core.clone();
    let shortcut = toggle_hint(&core);
    let lang = core.settings().lang();
    let st = core.live_state();
    let (status_txt, toggle_txt) = labels_in(&st, &shortcut, lang);
    let t = static_labels(lang, core.agent_capabilities().local_only);
    let status = MenuItem::with_id(app, "status", status_txt, false, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", toggle_txt, true, None::<&str>)?;
    let listening = st.meeting.is_some();
    let pause = MenuItem::with_id(app, "pause", pause_label(&st, lang), listening, None::<&str>)?;
    let aside = CheckMenuItem::with_id(app, "aside", t.aside, listening, st.aside, None::<&str>)?;
    let confidential = CheckMenuItem::with_id(app, "confidential", t.confidential, true, false, None::<&str>)?;
    let room = MenuItem::with_id(app, "room", t.room, true, None::<&str>)?;
    let mute = CheckMenuItem::with_id(app, "mute", t.mute, false, false, None::<&str>)?;
    let answers = Submenu::with_id(app, "answers", t.answers, true)?;
    let quick = MenuItem::with_id(app, "quick", t.quick, true, None::<&str>)?;
    let live = MenuItem::with_id(app, "live", t.live, true, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", t.open, true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", t.settings, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", t.quit, true, None::<&str>)?;
    let sep = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &sep()?,
            &toggle,
            &room,
            &pause,
            &aside,
            &mute,
            &confidential,
            &sep()?,
            &answers,
            &quick,
            &live,
            &open,
            &settings,
            &sep()?,
            &quit,
        ],
    )?;
    app.manage(TrayItems {
        status,
        toggle,
        room,
        pause,
        aside,
        confidential,
        mute,
        answers,
        quick,
        live,
        open,
        settings,
        quit,
        shown: std::sync::Mutex::new(String::new()),
        was_live: AtomicBool::new(false),
        answers_shown: std::sync::Mutex::new(String::new()),
        #[cfg(not(target_os = "macos"))]
        icon_listening: AtomicBool::new(false),
    });
    refresh_answers(app);

    TrayIconBuilder::with_id("steno")
        .icon_templated(tauri::image::Image::from_bytes(tray_icon(false))?)
        .tooltip("Sténo")
        .menu(&menu)
        // Convention macOS : un clic sur l'icône ouvre le menu (sous Linux, c'est toujours le cas).
        .show_menu_on_left_click(true)
        .on_menu_event(|app, ev| menu_event(app, ev.id().as_ref()))
        .build(app)?;
    Ok(())
}

/// A click in the menu, on the main thread. What reads or writes the database goes through
/// `off_main::queue`.
fn menu_event(app: &AppHandle, id: &str) {
    let core = app.state::<crate::AppState>().core.clone();
    let handle = app.clone();
    match id {
        "toggle" => crate::off_main::queue(move || {
            if capture_broken(&core.live_state()) {
                show_main_from_background(&handle, AUDIO_SETTINGS_ROUTE.into());
            } else {
                crate::shortcuts::toggle_listening(&handle, &core);
            }
        }),
        "room" => {
            tauri::async_runtime::spawn(async move {
                let r = core.start_meeting_with(None, true).await.map(|_| ());
                crate::actions::finish(&handle, Action::StartInPerson, r);
            });
        }
        "pause" => crate::off_main::queue(move || {
            let paused = core.live_state().state == "paused";
            let action = if paused { Action::Resume } else { Action::Pause };
            crate::actions::finish(&handle, action, core.pause_meeting(!paused));
        }),
        // The toolkit has already toggled a check item when it is clicked: the menu is
        // rewritten from the core's state afterwards (`resync`, also in `finish`). Aside and
        // mute only send to the live session: done at once, even while the database is busy.
        "aside" => {
            let checked = app.state::<TrayItems>().aside.is_checked().unwrap_or(false);
            core.set_aside(checked);
            crate::off_main::queue(move || resync(&handle));
        }
        "confidential" => {
            let checked = app.state::<TrayItems>().confidential.is_checked().unwrap_or(false);
            crate::off_main::queue(move || {
                let r = core.set_live_confidential(checked);
                if r.is_err() {
                    // Outside a meeting the checkbox holds the next meeting's choice, which
                    // `resync` does not rewrite.
                    let _ = handle.state::<TrayItems>().confidential.set_checked(!checked);
                }
                crate::actions::finish(&handle, Action::Confidential(checked), r);
            });
        }
        "mute" => {
            let checked = app.state::<TrayItems>().mute.is_checked().unwrap_or(false);
            core.set_mic_muted(checked);
            crate::off_main::queue(move || resync(&handle));
        }
        "quick" => show_panel(app),
        id if id.starts_with("req:") => {
            let rid = id[4..].to_owned();
            crate::off_main::queue(move || {
                if let Ok(Some(r)) = core.db().get_request(&rid) {
                    show_main_from_background(&handle, request_route(&r));
                }
            });
        }
        "live" => show_main(app, Some("/live")),
        "open" => show_main(app, None),
        "settings" => show_main(app, Some("/settings")),
        "quit" => crate::quit::request_quit(app),
        _ => {}
    }
}

/// [`show_main`] from another thread: window work happens on the main thread.
fn show_main_from_background(app: &AppHandle, route: String) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || show_main(&handle, Some(&route)));
}

/// The tray icon (PNG) for the listening state.
///
/// macOS: the template icon (black, recoloured by the system); listening shows as the title.
#[cfg(target_os = "macos")]
fn tray_icon(_listening: bool) -> &'static [u8] {
    include_bytes!("../icons/tray@2x.png")
}

/// Linux: StatusNotifier / AppIndicator hosts show the pixmap as it is, on a dark panel (GNOME) or
/// a light one (KDE Plasma light theme, Xfce, MATE…), and some do not show the title. The icon is
/// the glyph in white over a dark plate, which reads on both, and carries a red dot while
/// listening. Generated from the template by `scripts/tray-icons.py`.
#[cfg(not(target_os = "macos"))]
fn tray_icon(listening: bool) -> &'static [u8] {
    if listening { include_bytes!("../icons/tray-linux-listening@2x.png") } else { include_bytes!("../icons/tray-linux@2x.png") }
}

/// Rewrites the menu from the core's state, even when it looks unchanged: after a click, the
/// toolkit has already toggled the check item, and a refused change sends no `Live` event.
pub(crate) fn resync(app: &AppHandle) {
    let Some(items) = app.try_state::<TrayItems>() else { return };
    items.shown.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let core = app.state::<crate::AppState>().core.clone();
    refresh(app, &core.live_state());
}

/// Met à jour le menu et l'icône selon l'état en direct.
pub(crate) fn refresh(app: &AppHandle, st: &LiveState) {
    let core = app.state::<crate::AppState>().core.clone();
    let lang = core.settings().lang();
    let (status, toggle) = labels_in(st, &toggle_hint(&core), lang);
    let listening = st.meeting.is_some();
    let confidential = st.meeting.as_ref().map(|m| m.confidential);
    let tip = tooltip(st, &status);
    let key = format!("{status}|{toggle}|{}|{listening}|{}|{}|{confidential:?}|{}|{tip}", st.state, st.aside, st.mic_muted, st.sidecar);
    if let Some(items) = app.try_state::<TrayItems>() {
        let mut shown = items.shown.lock().unwrap_or_else(|e| e.into_inner());
        if *shown == key {
            return;
        }
        *shown = key;
        let _ = items.status.set_text(status.clone());
        let _ = items.toggle.set_text(toggle);
        let _ = items.pause.set_text(pause_label(st, lang));
        let _ = items.pause.set_enabled(st.meeting.is_some());
        let _ = items.aside.set_enabled(st.meeting.is_some());
        let _ = items.aside.set_checked(st.aside);
        let was_live = items.was_live.swap(st.meeting.is_some(), Ordering::SeqCst);
        match &st.meeting {
            Some(m) => {
                let _ = items.confidential.set_checked(m.confidential);
            }
            // Meeting ended: the "confidential" choice was used up by that meeting. Outside
            // a meeting, the checkbox stays free to set up the next one.
            None if was_live => {
                let _ = items.confidential.set_checked(false);
            }
            None => {}
        }
        let _ = items.room.set_enabled(st.meeting.is_none() && !capture_broken(st));
        // Couper le micro n'a de sens que pendant l'écoute.
        let _ = items.mute.set_enabled(st.meeting.is_some());
        let _ = items.mute.set_checked(st.mic_muted);
    }
    if let Some(tray) = app.tray_by_id("steno") {
        let _ = tray.set_tooltip(Some(tip));
        let _ = tray.set_title(menu_bar_title(st));
        // Linux: the icon itself shows listening (macOS keeps its template icon).
        #[cfg(not(target_os = "macos"))]
        if let Some(items) = app.try_state::<TrayItems>()
            && items.icon_listening.swap(listening, Ordering::SeqCst) != listening
            && let Ok(icon) = tauri::image::Image::from_bytes(tray_icon(listening))
        {
            let _ = tray.set_icon(Some(icon));
        }
    }
}

/// Panneau rapide (demande, 5 dernières réponses), en haut à droite de l'écran.
pub(crate) fn show_panel(app: &AppHandle) {
    let Some((w, _)) = crate::windows::get_or_create(app, "tray", None) else { return };
    let scale = w.scale_factor().unwrap_or(1.0);
    let size = w.outer_size().unwrap_or_else(|_| tauri::LogicalSize::new(360.0, 540.0).to_physical(scale));
    // Monitor under the pointer (the menu bar that was clicked), else the window's monitor.
    let monitor =
        w.cursor_position().ok().and_then(|p| w.monitor_from_point(p.x, p.y).ok().flatten()).or_else(|| w.current_monitor().ok().flatten());
    let (origin_x, origin_y, monitor_w) =
        monitor.map(|m| (m.position().x as f64, m.position().y as f64, m.size().width as f64)).unwrap_or((0.0, 0.0, 1440.0 * scale));
    let (x, y) = panel_position(origin_x, origin_y, monitor_w, size.width as f64, scale);
    let _ = w.set_position(PhysicalPosition::new(x, y));
    let _ = w.show();
    let _ = w.set_focus();
}

/// Top-right corner of the monitor (origin `origin_x`, `origin_y`, physical pixels), below the
/// menu bar. On a secondary monitor the origin is not (0, 0).
fn panel_position(origin_x: f64, origin_y: f64, monitor_w: f64, panel_w: f64, scale: f64) -> (f64, f64) {
    (origin_x + monitor_w - panel_w - 12.0 * scale, origin_y + 30.0 * scale)
}

/// Affiche la fenêtre principale (et l'icône dans le Dock tant qu'elle est ouverte).
pub(crate) fn show_main(app: &AppHandle, route: Option<&str>) {
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    // A window created now opens at `route`, or on the first-run wizard while it is not finished
    // (the window may have been destroyed during it); one already loaded is told to go there.
    let initial = route.or(if onboarded(app) { None } else { Some("/onboarding") });
    if let Some((w, created)) = crate::windows::get_or_create(app, "main", initial) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        if let (false, Some(r)) = (created, route) {
            let _ = app.emit_to("main", "steno://navigate", steno_core::events::Navigate { route: r.into() });
        }
    }
}

/// The first-run wizard was finished or skipped. Never goes back to `false`.
static ONBOARDED: AtomicBool = AtomicBool::new(false);

/// What `setup` read at start.
pub(crate) fn remember_onboarded(done: bool) {
    ONBOARDED.fetch_or(done, Ordering::SeqCst);
}

/// Whether the wizard is over, for [`show_main`] on the main thread. The database is only read
/// while it was not: during the first run.
fn onboarded(app: &AppHandle) -> bool {
    if ONBOARDED.load(Ordering::SeqCst) {
        return true;
    }
    let done = app.try_state::<crate::AppState>().is_none_or(|s| s.core.onboarded().unwrap_or(true));
    remember_onboarded(done);
    done
}

pub(crate) fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    // A hidden window may not report losing the focus: the island can show again.
    crate::island::main_focused(app, false);
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
}

fn core_lang(app: &AppHandle) -> &'static str {
    app.try_state::<crate::AppState>().map(|s| s.core.settings().lang()).unwrap_or("fr")
}

#[cfg(test)]
mod tests {
    use super::*;
    use steno_core::events::CallState;

    #[test]
    fn menu_shows_the_toggle_shortcut_only_when_it_works() {
        assert_eq!(menu_hint("Ctrl+Alt+S", false, true), "Ctrl+Alt+S");
        assert_eq!(menu_hint("Ctrl+Alt+S", true, true), "", "Wayland: app shortcuts do nothing");
        assert_eq!(menu_hint("Cmd+Shift+L", false, false), "", "refused: the menu must not advertise it");
    }

    #[test]
    fn libelles_du_menu() {
        let mut st = LiveState::default();
        assert_eq!(labels(&st, "Ctrl+Alt+S"), ("En attente — aucune écoute".into(), "Démarrer l'écoute  (Ctrl+Alt+S)".into()));
        st.call =
            CallState { active: true, app: Some("teams".into()), app_name: Some("Microsoft Teams".into()), title: Some("Daily".into()) };
        assert_eq!(labels(&st, "").0, "Appel Teams détecté : Daily");
        st.call =
            CallState { active: true, app: Some("slack".into()), app_name: Some("Slack".into()), title: Some("Huddle #flotte".into()) };
        assert_eq!(labels(&st, "").0, "Appel Slack détecté : Huddle #flotte");
        st.call.app = Some("browser".into());
        assert_eq!(labels(&st, "").0, "Appel détecté dans le navigateur : Huddle #flotte");
        st.call.title = None;
        assert_eq!(labels(&st, "").0, "Appel détecté dans le navigateur : sans titre");
        st.meeting = Some(steno_core::model::Meeting {
            id: "m".into(),
            title: Some("Daily".into()),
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
        let (s, t) = labels(&st, "");
        assert_eq!(s, "● Écoute en cours — Daily");
        assert_eq!(t, "Arrêter l'écoute");
        assert_eq!(pause_label(&st, "fr"), "Mettre l'écoute en pause");
        st.state = "paused".into();
        assert_eq!(pause_label(&st, "en"), "Resume listening");
    }

    fn meeting(title: &str) -> steno_core::model::Meeting {
        steno_core::model::Meeting {
            id: "m".into(),
            title: Some(title.into()),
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
        }
    }

    /// Audio capture broken (sidecar missing or in error) and no meeting: the menu says so
    /// instead of "Idle", and the toggle item opens the audio settings (#423).
    #[test]
    fn broken_capture_is_shown_instead_of_idle() {
        for sidecar in ["error", "missing"] {
            let mut st = LiveState { sidecar: sidecar.into(), ..LiveState::default() };
            assert!(capture_broken(&st), "{sidecar}");
            assert_eq!(labels_in(&st, "Ctrl+Alt+S", "fr"), ("⚠️ Capture audio indisponible".into(), "Ouvrir les réglages audio…".into()));
            assert_eq!(labels_in(&st, "Ctrl+Alt+S", "en"), ("⚠️ Audio capture unavailable".into(), "Open audio settings…".into()));
            // Also while a call is detected: listening would record nothing.
            st.call = CallState { active: true, app: Some("teams".into()), app_name: None, title: Some("Daily".into()) };
            assert_eq!(labels_in(&st, "", "en").0, "⚠️ Audio capture unavailable");
        }
        // A meeting in progress is not "listening", and its toggle item still stops it (#881).
        let mut st =
            LiveState { sidecar: "error".into(), meeting: Some(meeting("Weekly sync")), state: "listening".into(), ..LiveState::default() };
        assert!(!capture_broken(&st));
        assert_eq!(labels_in(&st, "", "en"), ("⚠️ Audio capture interrupted — Weekly sync".into(), "Stop listening".into()));
        assert_eq!(labels_in(&st, "", "fr").0, "⚠️ Capture audio interrompue — Weekly sync");
        // Stopping: the helper may be retired, which is no interruption.
        st.state = "processing".into();
        assert!(!capture_interrupted(&st));
        st.state = "listening".into();
        st.sidecar = "running".into();
        assert_eq!(labels_in(&st, "", "en").0, "● Listening — Weekly sync");
        // Starting, running or stopped audio is not broken.
        for sidecar in ["starting", "running", "stopped"] {
            let st = LiveState { sidecar: sidecar.into(), ..LiveState::default() };
            assert!(!capture_broken(&st), "{sidecar}");
            assert_eq!(labels_in(&st, "", "en").0, "Idle — not listening");
        }
    }

    #[test]
    fn tooltip_adds_the_capture_error_when_broken() {
        let mut st = LiveState {
            sidecar: "error".into(),
            last_error: Some("\nAudio helper exited (code 1)\ndetails".into()),
            ..LiveState::default()
        };
        assert_eq!(tooltip(&st, "⚠️ Audio capture unavailable"), "Sténo — ⚠️ Audio capture unavailable\nAudio helper exited (code 1)");
        st.last_error = Some("é".repeat(100));
        assert_eq!(tooltip(&st, "x"), format!("Sténo — x\n{}…", "é".repeat(80)));
        st.last_error = None;
        assert_eq!(tooltip(&st, "x"), "Sténo — x");
        // Running audio: an old error is not shown.
        st.sidecar = "running".into();
        st.last_error = Some("old".into());
        assert_eq!(tooltip(&st, "Idle — not listening"), "Sténo — Idle — not listening");
    }

    #[test]
    fn one_line_collapses_whitespace_and_cuts_on_characters() {
        assert_eq!(one_line("  Weekly\tsync\n\nteam  ", 48), "Weekly sync team");
        assert_eq!(one_line("abcdef", 6), "abcdef");
        assert_eq!(one_line("abcdefg", 6), "abcdef…");
        // Cut by characters, never inside a multi-byte one (accents, emoji).
        assert_eq!(one_line("éèêëàâ€😀ü", 8), "éèêëàâ€😀…");
        assert_eq!(one_line("Point équipe 😀😀", 13), "Point équipe…", "no space before the ellipsis");
        assert_eq!(one_line("", 10), "");
    }

    /// Long titles (a browser's whole tab title, a calendar subject with line breaks) do not
    /// widen the menu: the status line, and the tooltip built from it, stay on one short line.
    #[test]
    fn long_titles_are_cut_in_the_status_line() {
        let long = format!("Revue trimestrielle\ndu programme {}", "Fabrikam ".repeat(15));
        let st = LiveState { meeting: Some(meeting(&long)), state: "listening".into(), ..LiveState::default() };
        let status = labels_in(&st, "", "fr").0;
        assert!(!status.contains('\n'), "{status}");
        assert!(status.ends_with('…'), "{status}");
        assert_eq!(status, format!("● Écoute en cours — {}", one_line(&long, TITLE_MAX_CHARS)));
        assert_eq!(status.chars().count(), "● Écoute en cours — ".chars().count() + TITLE_MAX_CHARS + 1);

        let call = CallState {
            active: true,
            app: Some("browser".into()),
            app_name: None,
            title: Some(format!("Weekly sync – Fabrikam Ltd – Meet – Mozilla Firefox — {}", "Work profile ".repeat(8))),
        };
        let st = LiveState { call, ..LiveState::default() };
        let status = labels_in(&st, "", "en").0;
        assert_eq!(status, "Call detected in the browser: Weekly sync – Fabrikam Ltd – Meet – Mozilla Fire…");
        // A short title is shown whole.
        let st = LiveState { meeting: Some(meeting("Daily")), ..LiveState::default() };
        assert_eq!(labels_in(&st, "", "en").0, "● Listening — Daily");
    }

    /// A paused meeting is shown as paused, not as "● Listening" (#422). The toggle item still
    /// stops the meeting while paused, so its label stays "Stop listening".
    #[test]
    fn paused_meeting_is_shown_as_paused() {
        let st = LiveState { state: "paused".into(), meeting: Some(meeting("Weekly sync")), ..LiveState::default() };
        assert_eq!(labels_in(&st, "", "fr"), ("⏸ En pause — Weekly sync".into(), "Arrêter l'écoute".into()));
        assert_eq!(labels_in(&st, "", "en"), ("⏸ Paused — Weekly sync".into(), "Stop listening".into()));
        assert_eq!(menu_bar_title(&st), Some("‖"));
    }

    /// After "Stop listening", the meeting stays in the live state while the sidecar drains:
    /// nothing is recorded any more, so neither the status line nor the menu bar says so.
    #[test]
    fn processing_meeting_is_not_shown_as_listening() {
        let st = LiveState { state: "processing".into(), meeting: Some(meeting("Weekly sync")), ..LiveState::default() };
        assert_eq!(labels_in(&st, "", "fr").0, "Traitement — Weekly sync");
        assert_eq!(labels_in(&st, "", "en").0, "Processing — Weekly sync");
        assert_eq!(menu_bar_title(&st), None);
    }

    /// The recording dot shows while listening, and for any state this menu does not know
    /// (the previous behaviour); never without a meeting.
    #[test]
    fn menu_bar_dot_follows_the_live_state() {
        let mut st = LiveState::default();
        assert_eq!(menu_bar_title(&st), None);
        st.meeting = Some(meeting("Weekly sync"));
        st.state = "listening".into();
        assert_eq!(menu_bar_title(&st), Some("●"));
        assert_eq!(labels_in(&st, "", "en").0, "● Listening — Weekly sync");
        st.state = "something-new".into();
        assert_eq!(menu_bar_title(&st), Some("●"));
        assert_eq!(labels_in(&st, "", "fr").0, "● Écoute en cours — Weekly sync");
    }

    /// English has no space before the colon (French typography only).
    #[test]
    fn call_status_line_follows_settings_language() {
        let call =
            CallState { active: true, app: Some("teams".into()), app_name: Some("Microsoft Teams".into()), title: Some("Daily".into()) };
        let mut st = LiveState { call, ..LiveState::default() };
        assert_eq!(labels_in(&st, "", "en").0, "Teams call detected: Daily");
        assert_eq!(labels_in(&st, "", "fr").0, "Appel Teams détecté : Daily");
        st.call = CallState {
            active: true,
            app: Some("slack".into()),
            app_name: Some("Slack (Huddle)".into()),
            title: Some("Huddle #fleet".into()),
        };
        assert_eq!(labels_in(&st, "", "en").0, "Slack call detected: Huddle #fleet");
        assert_eq!(labels_in(&st, "", "fr").0, "Appel Slack détecté : Huddle #fleet");
        st.call.app = Some("browser".into());
        st.call.title = None;
        assert_eq!(labels_in(&st, "", "en").0, "Call detected in the browser: untitled");
        st.call = CallState { active: true, app: None, app_name: None, title: Some("Planning".into()) };
        assert_eq!(labels_in(&st, "", "en").0, "Call detected: Planning");
        assert_eq!(labels_in(&st, "", "fr").0, "Appel détecté : Planning");
    }

    #[test]
    fn fixed_labels_follow_settings_language() {
        assert_eq!(static_labels("fr", false).quit, "Quitter Sténo");
        assert_eq!(static_labels("en", false).quit, "Quit Sténo");
        assert_eq!(static_labels("en", false).settings, "Settings…");
    }

    /// With the local model as the main engine, the quick panel item says it takes no question.
    #[test]
    fn quick_item_says_when_questions_are_unavailable() {
        assert_eq!(static_labels("fr", false).quick, "Demande rapide…");
        assert!(static_labels("fr", true).quick.contains("questions indisponibles avec l'IA locale"));
        assert!(static_labels("en", true).quick.contains("no questions with the local AI"));
    }

    #[test]
    fn panel_on_secondary_monitor() {
        // Main monitor 2880 px wide (Retina, ×2), 720 px panel.
        assert_eq!(panel_position(0.0, 0.0, 2880.0, 720.0, 2.0), (2136.0, 60.0));
        // Secondary monitor on the right (origin x = 2880), shifted upwards.
        assert_eq!(panel_position(2880.0, -200.0, 1920.0, 360.0, 1.0), (4428.0, -170.0));
    }

    /// Linux tray icons: only built where they are used, so macOS has no unused helpers.
    #[cfg(not(target_os = "macos"))]
    mod linux_icon {
        use super::super::tray_icon;

        /// Decoded icon: width and straight (not premultiplied) RGBA bytes.
        fn rgba(png: &[u8]) -> (usize, Vec<u8>) {
            let img = tauri::image::Image::from_bytes(png).unwrap();
            (img.width() as usize, img.rgba().to_vec())
        }

        /// Relative luminance (0 to 1, sRGB approximated by gamma 2.2) of `fg` with opacity `a`
        /// over the opaque background `bg`.
        fn luminance_over(fg: [u8; 3], a: u8, bg: [u8; 3]) -> f64 {
            let a = f64::from(a) / 255.0;
            let channel = |i: usize| (f64::from(fg[i]) * a + f64::from(bg[i]) * (1.0 - a)) / 255.0;
            0.2126 * channel(0).powf(2.2) + 0.7152 * channel(1).powf(2.2) + 0.0722 * channel(2).powf(2.2)
        }

        /// Number of pixels of `png` that stand out from the panel colour `bg`: contrast ratio of at
        /// least 3:1, the WCAG minimum for graphical objects (1.4.11).
        fn visible_pixels(png: &[u8], bg: [u8; 3]) -> usize {
            let bg_lum = luminance_over(bg, 255, bg);
            let contrast = |l: f64| (l.max(bg_lum) + 0.05) / (l.min(bg_lum) + 0.05);
            rgba(png).1.as_chunks::<4>().0.iter().filter(|p| contrast(luminance_over([p[0], p[1], p[2]], p[3], bg)) >= 3.0).count()
        }

        /// Pixels drawn by the glyph itself (the macOS template icon, the source of the others).
        fn glyph_pixels() -> usize {
            rgba(include_bytes!("../icons/tray@2x.png")).1.as_chunks::<4>().0.iter().filter(|p| p[3] >= 128).count()
        }

        /// Linux: StatusNotifier / AppIndicator hosts show the pixmap as it is, on a panel that may be
        /// dark (GNOME) or light (KDE Plasma light theme, Xfce, MATE…). Every variant of the icon must
        /// keep the whole glyph visible on both.
        #[test]
        fn linux_tray_icon_reads_on_light_and_dark_panels() {
            let glyph = glyph_pixels();
            assert!(glyph > 100, "{glyph}");
            let panels = [[255, 255, 255], [0xd6, 0xd6, 0xd6], [0xef, 0xf0, 0xf1], [0x3c, 0x3c, 0x3c], [0x1e, 0x1e, 0x1e], [0, 0, 0]];
            for listening in [false, true] {
                for bg in panels {
                    let seen = visible_pixels(tray_icon(listening), bg);
                    assert!(seen >= glyph, "listening={listening}, panel {bg:?}: {seen} visible pixels, glyph {glyph}");
                }
            }
        }

        /// Count of clearly red pixels (the listening dot).
        fn red_pixels(png: &[u8]) -> usize {
            rgba(png).1.as_chunks::<4>().0.iter().filter(|p| p[3] >= 200 && p[0] >= 160 && p[1] <= 90 && p[2] <= 90).count()
        }

        /// Linux: some hosts (KDE Plasma) do not show the tray title, so the "●" next to the icon is not
        /// enough: the icon itself carries a red dot while listening.
        #[test]
        fn linux_tray_icon_shows_listening() {
            assert_eq!(red_pixels(tray_icon(false)), 0);
            assert!(red_pixels(tray_icon(true)) >= 30, "{}", red_pixels(tray_icon(true)));
            // Same size, so the panel does not shift when listening starts.
            assert_eq!(rgba(tray_icon(false)).0, rgba(tray_icon(true)).0);
        }
    }

    /// macOS: unchanged, the template icon recoloured by the system in both states (the title
    /// shows listening).
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_tray_icon_is_the_template() {
        let template = include_bytes!("../icons/tray@2x.png").as_slice();
        assert_eq!(tray_icon(false), template);
        assert_eq!(tray_icon(true), template);
    }
}
