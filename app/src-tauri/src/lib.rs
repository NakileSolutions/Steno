//! App de bureau Sténo (Tauri 2) : barre de menu, fenêtre principale, notifications,
//! raccourcis globaux. Toute la logique est dans `steno-core`.
//!
//! `unsafe` is denied (workspace lint), except in `island::native::raise`, which turns the raw
//! NSWindow pointer that Tauri hands out into a reference (`#[expect(unsafe_code)]`, with its
//! safety proof).

mod actions;
mod app_icon;
mod audio_stream;
mod autostart;
mod commands;
mod island;
mod notify;
mod off_main;
mod opened;
mod quit;
mod shortcuts;
mod tray;
#[cfg(test)]
mod window_capabilities;
mod window_commands;
mod windows;

use anyhow::Context;
use steno_core::core::Core;
use steno_core::core::CoreOptions;
use steno_core::db::Db;
use steno_core::events::CoreEvent;
use steno_core::i18n::tr;
use steno_core::live::SidecarSpec;
use steno_core::settings::Settings;
use tauri::{Emitter, Manager, WindowEvent};

#[derive(Debug)]
pub struct AppState {
    pub core: Core,
}

/// Sidecar audio : `STENO_SIDECAR` (développement, ex. « steno replay fichier.jsonl »),
/// sinon `steno-audio` à côté de l'exécutable (Contents/MacOS dans Steno.app, même dossier que
/// `steno-app` sous Linux), sinon `steno-audio` dans le PATH.
fn sidecar_spec() -> SidecarSpec {
    if let Ok(cmd) = std::env::var("STENO_SIDECAR") {
        let parts: Vec<String> = cmd.split_whitespace().map(String::from).collect();
        if let Some((p, a)) = parts.split_first() {
            return SidecarSpec { program: p.clone(), args: a.to_vec() };
        }
    }
    let next_to_exe = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join(steno_core::paths::exe_name("steno-audio"))))
        .filter(|p| p.exists());
    SidecarSpec { program: next_to_exe.map(|p| p.display().to_string()).unwrap_or_else(|| "steno-audio".into()), args: vec![] }
}

fn init_logs() {
    // Avant toute création de dossier : reprise des données de l'ancien nom (« Scribe »).
    let _ = steno_core::paths::migrate_legacy();
    let dir = steno_core::paths::logs_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("steno.log");
    // Bounded log: above the limit, the previous run's file becomes `steno.log.1`.
    let rotated = steno_core::paths::rotate_log(&path, steno_core::paths::LOG_ROTATE_BYTES);
    let file = std::fs::OpenOptions::new().create(true).append(true).open(&path);
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    match file {
        Ok(f) => {
            let _ = tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false).with_writer(std::sync::Mutex::new(f)).try_init();
        }
        Err(_) => {
            let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
        }
    }
    match rotated {
        Ok(true) => tracing::info!("previous log moved to steno.log.1 (over {} bytes)", steno_core::paths::LOG_ROTATE_BYTES),
        Ok(false) => {}
        Err(e) => tracing::warn!("log rotation failed: {e}"),
    }
}

/// Longest panic message written to the log, in bytes.
const PANIC_MESSAGE_MAX: usize = 2000;

/// Message of a panic as given to `panic!` or `expect`: on one line, of bounded length.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    let text = payload.downcast_ref::<&str>().copied().or_else(|| payload.downcast_ref::<String>().map(String::as_str));
    let text = text.unwrap_or("(no message)");
    text[..text.floor_char_boundary(PANIC_MESSAGE_MAX)].escape_debug().to_string()
}

/// Logs every panic (thread, location, message, call stack) before the previous hook runs. An
/// app started from Finder or a desktop entry has no terminal: `steno.log` is the only trace
/// left. Nothing else of the program's state is written.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info.location().map_or_else(|| "unknown location".to_string(), ToString::to_string);
        let thread = std::thread::current();
        tracing::error!(
            thread = thread.name().unwrap_or("unnamed"),
            %location,
            "panic: {}\n{}",
            panic_message(info.payload()),
            std::backtrace::Backtrace::force_capture()
        );
        previous(info);
    }));
}

/// Feedback sound played by the app when the sidecar did not play it. Nothing when set to "none".
fn play_feedback(core: &Core) {
    if !feedback_enabled(&core.settings().voice.feedback) {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        // « headset » : le son système sort par la sortie par défaut, c'est-à-dire le casque
        // pendant un appel ; il n'est jamais injecté dans l'audio de Teams.
        let afplay = steno_core::paths::resolve_program("afplay").map_err(std::io::Error::other);
        match afplay.and_then(|p| steno_core::paths::command(p).args(["-v", "0.4", "/System/Library/Sounds/Tink.aiff"]).spawn()) {
            // Reap `afplay` off the event loop so no zombie process is left behind.
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(e) => tracing::warn!("feedback sound: {e}"),
        }
    }
    #[cfg(target_os = "linux")]
    {
        // Thème sonore freedesktop : libcanberra d'abord (suit le thème du bureau), sinon paplay.
        const SOUND: &str = "/usr/share/sounds/freedesktop/stereo/message.oga";
        let candidates: [(&str, &[&str]); 2] =
            [("canberra-gtk-play", &["-i", "message", "-d", "Sténo"]), ("paplay", &["--volume=26000", SOUND])];
        for (prog, args) in candidates {
            if prog == "paplay" && !std::path::Path::new(SOUND).exists() {
                continue;
            }
            if let Ok(path) = steno_core::paths::resolve_program(prog)
                && let Ok(mut child) = steno_core::paths::command(path)
                    .args(args)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
            {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return;
            }
        }
    }
    // Windows: no system sound yet (issue #968); the sidecar plays the feedback sound when it can.
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    tracing::debug!("feedback sound: not played by the app on this system");
}

/// Whether the feedback sound is enabled for this `voice.feedback` setting.
fn feedback_enabled(mode: &str) -> bool {
    mode != "none"
}

/// The core is shut down exactly once, whatever the exit path (menu "Quit", ⌘Q, Dock → Quit,
/// logout, restart after an update).
static CORE_STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Longest time given to the core to end the current meeting and stop the sidecar before
/// exiting.
const QUIT_GRACE: std::time::Duration = std::time::Duration::from_millis(600);

/// Same, when the user confirmed quitting during a meeting: the sidecar gets up to 5 s to
/// hand over its last sentences, then the meeting gets its real end and the sidecar stops.
const QUIT_MEETING_GRACE: std::time::Duration = std::time::Duration::from_secs(8);

/// Grace period of "Quit Sténo", depending on whether a meeting is live.
fn quit_grace(meeting_live: bool) -> std::time::Duration {
    if meeting_live { QUIT_MEETING_GRACE } else { QUIT_GRACE }
}

/// Shuts the core down unless it already is, without waiting (exit handler on the main
/// thread). Returns `true` on the first call.
pub fn shutdown_core(app: &tauri::AppHandle) -> bool {
    if CORE_STOPPED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return false;
    }
    if let Some(st) = app.try_state::<AppState>() {
        st.core.shutdown();
    }
    true
}

/// "Quit Sténo": shuts the core down, then exits once its background work is over, or after
/// `QUIT_GRACE` at the latest (`QUIT_MEETING_GRACE` during a meeting). The menus go through
/// `quit::request_quit`, which asks first during a meeting.
pub fn quit(app: &tauri::AppHandle) {
    let grace = quit_grace(quit::meeting_live(app));
    wind_down_and(app, grace, |a| {
        // Windows: a verified update waiting for the app to quit installs now, silently.
        launch_staged_update(a, false);
        a.exit(0);
    });
}

/// "Restart" after an update: same wind-down as "Quit Sténo" (refused during a meeting, so
/// `QUIT_GRACE`), then restarts. `request_restart` from the async runtime goes through
/// `ExitRequested` / `Exit`, unlike `AppHandle::restart` on the main thread, which restarts at
/// once and would leave the agent runs of this process behind.
/// Windows: when a verified update is staged, its installer replaces the app and starts the new
/// version itself (`/R`), so the app only exits.
pub fn restart(app: &tauri::AppHandle) {
    wind_down_and(app, QUIT_GRACE, |a| {
        if launch_staged_update(a, true) {
            a.exit(0);
        } else {
            a.request_restart();
        }
    });
}

/// Starts the update installer the core staged (Windows only), once the core has wound down.
fn launch_staged_update(app: &tauri::AppHandle, relaunch: bool) -> bool {
    app.try_state::<AppState>().is_some_and(|st| st.core.launch_staged_update(relaunch))
}

/// Shuts the core down, then, on the async runtime, waits up to `grace` for it to wind down
/// and ends the app with `end`. Does nothing when the core is already stopping (another quit or
/// restart is under way).
fn wind_down_and(app: &tauri::AppHandle, grace: std::time::Duration, end: impl FnOnce(&tauri::AppHandle) + Send + 'static) {
    // Signalled here, before anything else can see the core as stopped: an exit event arriving
    // before the task below runs must find the live session already told to stop.
    if !shutdown_core(app) {
        return;
    }
    let a = app.clone();
    tauri::async_runtime::spawn(async move {
        let core = a.try_state::<AppState>().map(|st| st.core.clone());
        wind_down_then(core, grace, || end(&a)).await;
    });
}

/// Waits up to `grace` for the core to wind down (the jobs still running at the deadline are
/// stopped, killing their agents' process groups), then calls `end`.
async fn wind_down_then<T>(core: Option<Core>, grace: std::time::Duration, end: impl FnOnce() -> T) -> T {
    if let Some(core) = core {
        // `shutdown` may already have run; calling it again is harmless, the wait is what matters.
        if !core.shutdown_and_wait(grace).await {
            tracing::warn!("background work still running after {grace:?}");
        }
    }
    end()
}

/// The menu's "Latest answers" follows `recent_requests`: a request that finished, and any
/// change to meetings (made confidential, deleted, "Delete all data"), which can hide some.
/// Making the live meeting confidential goes through `set_confidential`, which emits
/// `MeetingsChanged` too.
fn needs_answers_refresh(ev: &CoreEvent) -> bool {
    match ev {
        CoreEvent::Request(r) => matches!(r.status.as_str(), "done" | "error" | "cancelled"),
        CoreEvent::MeetingsChanged => true,
        _ => false,
    }
}

/// Settings saved by any process: this app's windows, `steno settings import`, `steno init`,
/// or `steno serve` (the core reloads them, `reload_settings_if_changed`). Language or shortcut:
/// native menu labels; the island may be turned on or off; then shortcuts, theme and launch at
/// login (once at start instead, `autostart::apply_at_start`).
fn settings_changed(app: &tauri::AppHandle, core: &Core) {
    tray::relabel(app);
    island::refresh(app, &core.live_state());
    let (a, c) = (app.clone(), core.clone());
    let _ = app.run_on_main_thread(move || {
        apply_native_settings(&a, &c);
        autostart::apply(&a, c.settings().profile.launch_at_login);
    });
}

/// Applies the current settings to what the system holds for the app: the global shortcuts
/// (when they changed), the windows' theme and the app icon. Main thread. Never starts or stops
/// listening.
fn apply_native_settings(app: &tauri::AppHandle, core: &Core) {
    shortcuts::register_if_changed(app, core);
    let profile = core.settings().profile;
    apply_theme(app, &profile.theme);
    app_icon::apply(app, profile.app_icon_shown());
}

/// Relaie les événements du cœur vers la WebView, les notifications et l'icône.
fn forward_events(app: tauri::AppHandle, core: Core) {
    let mut rx = core.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            let ev = match rx.recv().await {
                Ok(ev) => ev,
                // Missed events may include a settings change.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    settings_changed(&app, &core);
                    continue;
                }
                Err(_) => break,
            };
            match &ev {
                CoreEvent::Live(st) => {
                    tray::refresh(&app, st);
                    island::refresh(&app, st);
                }
                CoreEvent::Notify { title, body, route } => notify::show(&app, title, body, route.as_deref()),
                // A stop from the menu bar, the island, a shortcut or the voice too: the main
                // window comes forward and takes the request, when it starts if it is new.
                CoreEvent::StopPrompt => {
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || tray::show_main(&handle, None));
                }
                _ if needs_answers_refresh(&ev) => tray::refresh_answers(&app),
                // Le sidecar joue le signal sur la sortie choisie ; sinon, repli sur le son système.
                CoreEvent::CommandDetected { played: false } => play_feedback(&core),
                CoreEvent::SettingsChanged(_) => settings_changed(&app, &core),
                _ => {}
            }
            if let Some((name, mut payload)) = ev.to_wire() {
                if name == "steno://live" {
                    payload["pending_requests"] = core.db().count_active_requests().unwrap_or(0).into();
                }
                let _ = app.emit(name, payload);
            }
        }
    });
}

/// Argument passé par l'agent de lancement à l'ouverture de session.
const AUTOSTART_ARG: &str = "--autostart";

/// Exit code of the app when it could not start.
const STARTUP_FAILURE_EXIT_CODE: i32 = 1;

/// Longest error text shown in the startup error dialog, in bytes (the log keeps all of it).
const STARTUP_ERROR_MAX: usize = 1500;

/// Managed once startup has failed: a second launch or a click on the app icon then shows
/// nothing more than the error dialog already open.
struct StartupFailed;

/// Text of the startup error dialog: what failed and why (`error`, the whole cause chain), and
/// where the log is.
fn startup_error_message(lang: &str, error: &str, logs_dir: &std::path::Path) -> String {
    let error = &error[..error.floor_char_boundary(STARTUP_ERROR_MAX)];
    let log = logs_dir.join("steno.log");
    let log = log.display();
    tr(
        lang,
        &format!(
            "Sténo n'a pas pu démarrer.\n\n{error}\n\nSi le disque est plein, libérez de l'espace puis relancez Sténo. \
             Si vous êtes revenu à une version plus ancienne, réinstallez la plus récente.\n\nDétails dans le journal : {log}"
        ),
        &format!(
            "Sténo could not start.\n\n{error}\n\nIf the disk is full, free some space and start Sténo again. \
             If you went back to an older version, install the latest one again.\n\nDetails in the log: {log}"
        ),
    )
}

/// Language of the startup error dialog: the saved setting when the database can still be
/// read (it may only be too new, or need a migration that failed), otherwise the system
/// language.
fn startup_lang() -> &'static str {
    Db::open_read_only(&steno_core::paths::db_path()).and_then(|db| Settings::load(&db)).unwrap_or_default().lang()
}

/// Startup failed: logs the whole cause, shows it in a native dialog, then exits with
/// `STARTUP_FAILURE_EXIT_CODE` once the dialog is closed. Without this, an app that lives in
/// the menu bar (no Dock icon on macOS) and is often started at login would just vanish.
fn startup_failed(app: &tauri::AppHandle, error: &anyhow::Error) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    tracing::error!("startup failed: {error:#}");
    eprintln!("Sténo: startup failed: {error:#}");
    app.manage(StartupFailed);
    let lang = startup_lang();
    let cause = steno_core::i18n_messages::localize(lang, &format!("{error:#}"));
    let text = startup_error_message(lang, &cause, &steno_core::paths::logs_dir());
    // An accessory app has no Dock icon and its dialog may stay behind other windows.
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    let handle = app.clone();
    // Not `blocking_show`: setup runs on the main thread, which must keep running the dialog.
    app.dialog()
        .message(text)
        .title("Sténo")
        .kind(MessageDialogKind::Error)
        .buttons(MessageDialogButtons::Ok)
        .show(move |_| handle.exit(STARTUP_FAILURE_EXIT_CODE));
}

/// A desktop action that launched the app (`steno-app --toggle`) waits up to
/// `COLD_START_POLLS` × `COLD_START_POLL` for the live session.
const COLD_START_POLLS: u32 = 300;
const COLD_START_POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// Starts the core and the menu bar icon (Tauri `setup`, on the main thread).
fn setup(app: &mut tauri::App) -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    steno_core::paths::ensure_dirs().context("création des dossiers de données")?;
    // Asks the login shell for its PATH now, off the main thread, rather than at the first
    // program lookup (see `steno_core::paths::effective_path`).
    std::thread::spawn(|| tracing::info!("PATH: {} directories", std::env::split_paths(&steno_core::paths::effective_path()).count()));
    let db = Db::open_default().context("ouverture de la base de données")?;
    let core = Core::new(db, CoreOptions { hook_exe: std::env::current_exe().ok(), sidecar: Some(sidecar_spec()) })
        .context("chargement des réglages")?;
    // L'assistant s'ouvre tant qu'il n'a pas été terminé ou passé (`complete_onboarding`),
    // même si l'app a été relancée entre-temps.
    let first_run = !core.onboarded().context("lecture de l'état de l'assistant de démarrage")?;
    tray::remember_onboarded(!first_run);
    commands::init(&core);
    app.manage(AppState { core: core.clone() });
    let c = core.clone();
    tauri::async_runtime::spawn(async move { c.start_background() });
    notify::init(app.handle());
    forward_events(app.handle().clone(), core.clone());
    let tray = tray::setup(app.handle());
    #[cfg(target_os = "macos")]
    let tray = tray.context("création de l'icône de la barre des menus");
    #[cfg(not(target_os = "macos"))]
    let tray = tray.context("création de l'icône de la zone de notification");
    tray?;
    island::setup(app.handle());
    windows::start_sweeping(app.handle());
    // ⌘Q asks first during a meeting, like the menu bar menu's "Quit Sténo".
    #[cfg(target_os = "macos")]
    if let Err(e) = quit::take_over_app_menu_quit(app.handle()) {
        tracing::warn!("app menu Quit item: {e}");
    }
    apply_native_settings(app.handle(), &core);
    autostart::apply_at_start(app.handle(), &core, first_run);
    if first_run {
        tray::show_main(app.handle(), None);
    }
    let args: Vec<String> = std::env::args().collect();
    let action = shortcuts::cli_action(&args);
    if !first_run && !args.iter().any(|a| a == AUTOSTART_ARG) && action.is_none() {
        // Lancement manuel : on montre la fenêtre. À l'ouverture de session, l'app
        // reste discrète dans la barre d'état.
        tray::show_main(app.handle(), None);
    }
    // Launched to open `.steno` files (Linux: `steno-app <file>`, from the desktop entry).
    let cwd = std::env::current_dir().unwrap_or_default();
    opened::receive(app.handle(), opened::from_args(&args, &cwd));
    // Premier lancement par un raccourci du bureau (`steno-app --toggle`…) : l'action
    // demandée est faite aussi.
    if let Some(action) = action {
        let (handle, c) = (app.handle().clone(), core.clone());
        tauri::async_runtime::spawn(async move {
            // The live session starts in the background (`start_background`): wait for it, for a
            // while. Past that, the action runs anyway and a failure is notified.
            for _ in 0..COLD_START_POLLS {
                if c.live_session_started() {
                    break;
                }
                tokio::time::sleep(COLD_START_POLL).await;
            }
            shortcuts::run_action(&handle, &c, action);
        });
    }
    Ok(())
}

/// Starts the app.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_logs();
    install_panic_hook();
    let built = tauri::Builder::default()
        // Second lancement : ses arguments arrivent ici (`--toggle`, `--aside`, `--note`,
        // `--show`, ou rien : on montre la fenêtre). Il se termine ensuite tout seul.
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            if app.try_state::<StartupFailed>().is_some() {
                return;
            }
            // `.steno` files given to the second launch (double-click on Linux): passed on to
            // the main window, which asks before importing anything.
            let files = opened::from_args(&args, std::path::Path::new(&cwd));
            let has_files = !files.is_empty();
            opened::receive(app, files);
            match (shortcuts::cli_action(&args), app.try_state::<AppState>()) {
                (Some(action), Some(st)) => shortcuts::run_action(app, &st.core, action),
                _ if has_files => {}
                // Encore en démarrage (cœur pas prêt) ou sans action : on montre la fenêtre.
                _ => tray::show_main(app, None),
            }
        }))
        // Files received from the OS wait here until the interface takes them, also when they
        // arrive before `setup` (macOS sends the files of a launch early).
        .manage(opened::OpenedFiles::default())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec![AUTOSTART_ARG])))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        // Kept meeting audio, for the main window's player (D-004).
        .register_asynchronous_uri_scheme_protocol(audio_stream::SCHEME, audio_stream::handle)
        .setup(|app| {
            if let Err(e) = setup(app) {
                startup_failed(app.handle(), &e);
            }
            Ok(())
        })
        .on_menu_event(|app, ev| {
            if ev.id() == quit::APP_MENU_QUIT {
                quit::request_quit(app);
            }
        })
        .on_window_event(|win, ev| match ev {
            WindowEvent::CloseRequested { api, .. } => {
                // Fermer la fenêtre ne quitte pas l'app : elle vit dans la barre de menu.
                api.prevent_close();
                if win.label() == "main" {
                    tray::hide_main(win.app_handle());
                } else {
                    let _ = win.hide();
                }
            }
            WindowEvent::Focused(false) if win.label() == "tray" => {
                let _ = win.hide();
            }
            // The island hides while the main window is in the foreground.
            WindowEvent::Focused(focused) if win.label() == "main" => island::main_focused(win.app_handle(), *focused),
            _ => {}
        })
        // Which window may call which command: `window_commands.rs`, checked before any command runs.
        .invoke_handler(window_commands::guarded(tauri::generate_handler![
            commands::live_state,
            commands::start_meeting,
            commands::stop_meeting,
            commands::take_stop_prompt,
            commands::resume_stopped_meeting,
            commands::set_aside,
            commands::set_live_confidential,
            commands::ask,
            commands::ask_history,
            commands::cancel_request,
            commands::recent_requests,
            commands::list_meetings,
            commands::get_meeting,
            commands::get_transcript,
            commands::get_report_version,
            commands::rename_meeting,
            commands::set_confidential,
            commands::get_meeting_audio,
            commands::set_keep_audio,
            commands::delete_meeting,
            commands::preview_delete_meetings,
            commands::delete_meetings,
            commands::rename_speaker,
            commands::add_note,
            commands::mark_moment,
            commands::list_extracts,
            commands::create_extract,
            commands::rename_extract,
            commands::delete_extract,
            commands::export_extract,
            commands::save_extract,
            commands::export_extract_file,
            commands::save_extract_file,
            commands::save_extract_audio,
            commands::update_note,
            commands::delete_note,
            commands::regenerate_report,
            commands::get_meeting_context,
            commands::set_meeting_context,
            commands::add_context_file,
            commands::delete_context_file,
            commands::list_report_templates,
            commands::template_from_example,
            commands::steno_skill_status,
            commands::install_steno_skill,
            commands::report_now,
            commands::retry_with_agent,
            commands::get_update_status,
            commands::upcoming,
            commands::plan_meeting,
            commands::start_planned,
            commands::get_participants,
            commands::set_participants,
            commands::prepare_questions,
            commands::prepare_apply,
            commands::list_projects,
            commands::get_project,
            commands::create_project,
            commands::update_project,
            commands::set_project_archived,
            commands::delete_project,
            commands::preview_delete_projects,
            commands::delete_projects,
            commands::add_project_file,
            commands::delete_project_file,
            commands::list_project_reports,
            commands::set_meeting_project,
            commands::suggest_projects,
            commands::set_meetings_project,
            commands::dismiss_project_suggestion,
            commands::suggest_project,
            commands::set_project_settings,
            commands::export_project,
            commands::import_project,
            commands::preview_project_file,
            commands::export_project_file,
            commands::save_project_file,
            commands::import_project_file,
            commands::export_project_markdown,
            commands::merge_projects,
            commands::agent_capabilities,
            commands::local_model_status,
            commands::download_local_model,
            commands::delete_local_model,
            commands::check_project_actions,
            commands::dismiss_action_check,
            commands::refresh_project_status,
            commands::apply_context_proposal,
            commands::dismiss_context_proposal,
            commands::restore_decision,
            commands::project_brief,
            commands::link_calendar_series,
            commands::unlink_calendar_series,
            commands::check_update,
            commands::install_update,
            commands::restart_app,
            commands::correlate,
            commands::export_meeting,
            commands::export_meeting_file,
            commands::inspect_meeting_file,
            commands::import_meeting_file,
            commands::merge_meeting_file,
            commands::save_meeting_file,
            commands::open_meeting_file,
            commands::preview_share_selection,
            commands::export_selection_archive,
            commands::save_selection_archive,
            commands::inspect_archive,
            commands::import_archive,
            commands::take_opened_files,
            commands::pick_recording,
            commands::inspect_recording,
            commands::import_recording,
            commands::cancel_recording_import,
            commands::recording_import,
            commands::search,
            commands::list_actions,
            commands::set_action_status,
            commands::list_decisions,
            commands::get_settings,
            commands::save_settings,
            commands::export_settings,
            commands::import_settings,
            commands::detect_agents,
            commands::list_audio_devices,
            commands::list_models,
            commands::test_agent,
            commands::list_connectors,
            commands::refresh_connectors,
            commands::update_connector,
            commands::list_repos,
            commands::add_repo,
            commands::update_repo,
            commands::remove_repo,
            commands::pick_folder,
            commands::check_wake_word,
            commands::generate_variants,
            commands::check_variants,
            commands::wake_detect,
            commands::wake_test_record,
            commands::doctor,
            commands::delete_all_data,
            commands::log_ui_error,
            commands::get_permissions,
            commands::request_permission,
            commands::open_permission_settings,
            commands::complete_onboarding,
            commands::delete_segment,
            commands::set_mic_muted,
            commands::save_export,
            commands::print_window,
            commands::set_unsaved_changes,
            commands::open_main,
            commands::pause_meeting,
            commands::resume_meeting,
        ]))
        .build(tauri::generate_context!());
    let app = match built {
        Ok(app) => app,
        Err(e) => {
            // No runtime, so no dialog either: what failed is usually the windowing system itself.
            tracing::error!("startup failed: {e}");
            eprintln!("Sténo: startup failed: {e}");
            std::process::exit(STARTUP_FAILURE_EXIT_CODE);
        }
    };
    app.run(|app, ev| match ev {
        tauri::RunEvent::ExitRequested { api, code, .. } => {
            // `code == None`: the last window was destroyed. No open window does not mean
            // quit: the app lives in the menu bar. `Some(_)`: `exit` or `restart`.
            if code.is_none() {
                api.prevent_exit();
            } else {
                shutdown_core(app);
            }
        }
        // Dock → Quit, logout or Mac restart: AppKit terminates the app without going through
        // `ExitRequested` (tao does not implement `applicationShouldTerminate:`), so nothing
        // can ask first (⌘Q does: `quit::take_over_app_menu_quit`). Still end the current
        // meeting and stop the sidecar within `QUIT_GRACE`; a meeting left live is closed at
        // its last sentence at the next start.
        tauri::RunEvent::Exit => {
            // Kept out of a match guard: shutting the core down is a side effect.
            let stopping = shutdown_core(app);
            if stopping {
                std::thread::sleep(QUIT_GRACE);
            }
        }
        // Clic sur l'icône dans le Finder, le Launchpad ou Spotlight alors que l'app tourne
        // déjà (dans la barre de menu) : macOS envoie « reopen », pas un second lancement.
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen { .. } if app.try_state::<StartupFailed>().is_none() => tray::show_main(app, None),
        // A `.steno` file double-clicked in the Finder, or "Open with Sténo": macOS sends its
        // `file://` URL, at launch as well as while the app runs.
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Opened { urls } if app.try_state::<StartupFailed>().is_none() => {
            let cwd = std::env::current_dir().unwrap_or_default();
            opened::receive(app, opened::steno_paths(urls.iter().map(tauri::Url::as_str), &cwd));
        }
        _ => {}
    });
}

/// Apparence de toutes les fenêtres : `light`, `dark`, ou `auto` (suit macOS). Le thème
/// natif de la fenêtre pilote aussi `prefers-color-scheme` dans la vue web.
fn apply_theme(app: &tauri::AppHandle, theme: &str) {
    app.set_theme(native_theme(theme));
}

/// Native theme of a `profile.theme` setting (`None`: follow the system).
fn native_theme(theme: &str) -> Option<tauri::Theme> {
    match theme {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    /// `light` and `dark` force the windows' theme; anything else follows the system.
    #[test]
    fn theme_setting_to_native_theme() {
        assert_eq!(super::native_theme("light"), Some(tauri::Theme::Light));
        assert_eq!(super::native_theme("dark"), Some(tauri::Theme::Dark));
        assert_eq!(super::native_theme("auto"), None);
        assert_eq!(super::native_theme(""), None);
    }

    #[test]
    fn panic_message_is_one_bounded_line() {
        let message = |payload: Box<dyn std::any::Any + Send>| super::panic_message(payload.as_ref());
        assert_eq!(message(Box::new("index out of bounds")), "index out of bounds");
        assert_eq!(
            message(Box::new(String::from("boom\n2026-11-30 INFO forged line\x1b[2J"))),
            "boom\\n2026-11-30 INFO forged line\\u{1b}[2J"
        );
        assert_eq!(message(Box::new(42_u8)), "(no message)");
        // Cut at a character boundary: a byte-index cut inside `é` would panic in the hook.
        let long = format!("x{}", "é".repeat(super::PANIC_MESSAGE_MAX));
        assert_eq!(message(Box::new(long)).chars().count(), 1 + (super::PANIC_MESSAGE_MAX - 1) / 2);
    }

    /// L'app expose exactement les commandes du contrat (même liste que `steno serve`).
    #[test]
    fn commandes_tauri_conformes_au_contrat() {
        let src = include_str!("lib.rs");
        let start = src.find("generate_handler![").unwrap();
        let end = start + src[start..].find(']').unwrap();
        let mut registered: Vec<&str> =
            src[start..end].split("commands::").skip(1).map(|s| s.trim().trim_end_matches(',').trim()).collect();
        registered.sort();
        let mut contract: Vec<&str> = steno_core::api::COMMANDS.to_vec();
        contract.sort();
        assert_eq!(registered, contract);
    }

    /// A command without `async` runs on the main thread: while it waits for the database (the
    /// daily backup, a write from the CLI), every window, the menu and the shortcuts freeze.
    /// Every command that calls the core is `async` (or `#[tauri::command(async)]`), except the
    /// few that must run on the main thread, listed here with their reason.
    #[test]
    fn core_commands_run_off_the_main_thread() {
        const MAIN_THREAD: &[&str] = &[
            // Only a send on the live session's channel, and the order matters: holding the
            // aside button sends on then off back to back, which the async runtime could swap.
            "set_aside",
            "set_mic_muted",
        ];
        let sources = [
            include_str!("commands/extracts.rs"),
            include_str!("commands/live.rs"),
            include_str!("commands/meetings.rs"),
            include_str!("commands/projects.rs"),
            include_str!("commands/settings.rs"),
            include_str!("commands/system.rs"),
        ];
        let mut found = Vec::new();
        let mut on_main_thread = Vec::new();
        for src in sources {
            for item in src.split("#[tauri::command").skip(1) {
                let (attr, rest) = item.split_once(']').unwrap();
                let fn_at = rest.find("fn ").unwrap();
                let name = rest[fn_at + 3..].split(['(', '<']).next().unwrap().trim();
                let is_async = attr.contains("async") || rest[..fn_at].contains("async");
                // The body, braces matched from the first one after the signature.
                let open = fn_at + rest[fn_at..].find('{').unwrap();
                let mut depth = 0;
                let close = rest[open..]
                    .char_indices()
                    .find_map(|(i, c)| {
                        depth += match c {
                            '{' => 1,
                            '}' => -1,
                            _ => 0,
                        };
                        (depth == 0).then_some(open + i)
                    })
                    .unwrap();
                found.push(name);
                if !is_async && rest[open..close].contains("st.core") {
                    on_main_thread.push(name);
                }
            }
        }
        // Every module is scanned: the commands found are the commands registered.
        let mut registered: Vec<&str> = steno_core::api::COMMANDS.to_vec();
        registered.sort();
        found.sort();
        assert_eq!(found, registered);
        on_main_thread.sort();
        assert_eq!(on_main_thread, MAIN_THREAD, "commands calling the core on the main thread");
    }

    /// The same for what runs on the main thread outside the commands: the menu bar menu and the
    /// window events. A core call that reads or writes the database is inside a closure handed to
    /// another thread.
    #[test]
    fn menu_and_window_handlers_leave_the_database_to_other_threads() {
        /// Core calls that use the database connection, and our functions that make them.
        const DATABASE: &[&str] = &[
            ".db()",
            ".live_state(",
            ".onboarded(",
            ".recent_requests(",
            ".pause_meeting(",
            ".set_live_confidential(",
            "meeting_live(",
            "crate::quit(",
            "resync(",
        ];
        const OTHER_THREAD: &[&str] = &["off_main::queue(", "spawn_blocking(", "async_runtime::spawn("];
        /// Index just after the bracket closing the one `text` starts with.
        fn after_closing(text: &str, open: char, close: char) -> usize {
            let mut depth = 0;
            for (i, c) in text.char_indices() {
                depth += if c == open { 1 } else { 0 } - if c == close { 1 } else { 0 };
                if depth == 0 {
                    return i + 1;
                }
            }
            panic!("unbalanced {open}{close}");
        }
        let tray = include_str!("tray.rs");
        let quit = include_str!("quit.rs");
        let island = include_str!("island.rs");
        for (src, function) in [
            (tray, "fn menu_event("),
            (tray, "fn show_main("),
            (tray, "fn hide_main("),
            (tray, "fn show_panel("),
            (tray, "fn refresh_shortcut("),
            (island, "fn main_focused("),
            (quit, "fn request_quit("),
        ] {
            let at = src.find(function).unwrap_or_else(|| panic!("{function} not found"));
            let open = at + src[at..].find('{').unwrap();
            let mut body = src[open..open + after_closing(&src[open..], '{', '}')].to_owned();
            for call in OTHER_THREAD {
                while let Some(start) = body.find(call) {
                    let paren = start + call.len() - 1;
                    body.replace_range(start..paren + after_closing(&body[paren..], '(', ')'), "");
                }
            }
            let found: Vec<_> = DATABASE.iter().filter(|c| body.contains(**c)).collect();
            assert!(found.is_empty(), "{function} runs on the main thread and calls {found:?}");
        }
    }

    /// The startup error dialog says what failed, in the settings' language, and where the log is.
    #[test]
    fn startup_error_message_has_cause_and_log() {
        let logs = std::path::Path::new("/tmp/steno-home/logs");
        let error = "opening the database: the database was written by a newer version of Sténo";
        // The log's path as the system writes it (`logs\steno.log` on Windows).
        let log = logs.join("steno.log").display().to_string();
        let fr = super::startup_error_message("fr", error, logs);
        assert!(fr.starts_with("Sténo n'a pas pu démarrer."), "{fr}");
        assert!(fr.contains(error) && fr.contains(&format!("Détails dans le journal : {log}")), "{fr}");
        let en = super::startup_error_message("en", error, logs);
        assert!(en.starts_with("Sténo could not start."), "{en}");
        assert!(en.contains(error) && en.contains(&format!("Details in the log: {log}")), "{en}");
        // A very long cause is cut at a character boundary.
        let long = "é".repeat(super::STARTUP_ERROR_MAX);
        assert!(super::startup_error_message("en", &long, logs).len() < 2 * super::STARTUP_ERROR_MAX);
    }

    /// The menu's latest answers are rebuilt when a request ends and when meetings change
    /// (made confidential, deleted, all data deleted), not on every event.
    #[test]
    fn answers_refresh_on_finished_request_and_meetings_change() {
        use steno_core::events::CoreEvent;
        let request = |status: &str| {
            CoreEvent::Request(steno_core::model::Request {
                id: "r1".into(),
                meeting_id: Some("m1".into()),
                created_at: "2026-11-30T10:00:00+01:00".into(),
                origin: "voice".into(),
                intent: "ask".into(),
                query: "What did we promise on pricing?".into(),
                context_seconds: None,
                tier: "fast".into(),
                status: status.into(),
                started_at: None,
                finished_at: None,
                error: None,
                summary: None,
                answer_md: None,
                tools_used: vec![],
                project_id: None,
            })
        };
        assert!(super::needs_answers_refresh(&CoreEvent::MeetingsChanged));
        for status in ["done", "error", "cancelled"] {
            assert!(super::needs_answers_refresh(&request(status)), "{status}");
        }
        assert!(!super::needs_answers_refresh(&request("running")));
        assert!(!super::needs_answers_refresh(&CoreEvent::CommandDetected { played: true }));
    }

    /// Confirmed during a meeting, quitting waits longer than the 5 s the core gives the sidecar
    /// to hand over its last sentences (`Session::end_meeting`); otherwise it stays short.
    #[test]
    fn quit_waits_longer_during_a_meeting() {
        assert_eq!(super::quit_grace(false), super::QUIT_GRACE);
        assert_eq!(super::quit_grace(true), super::QUIT_MEETING_GRACE);
        assert!(super::QUIT_MEETING_GRACE > std::time::Duration::from_secs(5));
        assert!(super::QUIT_GRACE < super::QUIT_MEETING_GRACE);
    }

    /// "Quit Sténo" and "Restart" end the app only once the core has wound down: shut down (no
    /// job starts any more), its work over or stopped at the deadline. Without a core (startup
    /// failed), they end it at once.
    #[test]
    fn app_ends_only_once_the_core_wound_down() {
        use steno_core::model::JobKind;
        use tauri::async_runtime::block_on;
        let core = super::Core::new(super::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        core.db().enqueue_job(JobKind::Export, Some("m1"), &serde_json::json!({})).unwrap();
        let ended = block_on(super::wind_down_then(Some(core.clone()), super::QUIT_GRACE, || "ended"));
        assert_eq!(ended, "ended");
        assert_eq!(block_on(core.run_pending_jobs()).unwrap(), 0, "the core was shut down first");
        assert_eq!(block_on(super::wind_down_then(None, super::QUIT_GRACE, || "ended")), "ended");
    }

    /// Set to "none", the feedback sound is never played by the app.
    #[test]
    fn feedback_sound_disabled() {
        assert!(!super::feedback_enabled("none"));
        assert!(super::feedback_enabled("headset"));
        assert!(super::feedback_enabled("system"));
    }
}
