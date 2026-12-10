//! Call detection and call titles on Windows, the pure part (tested on every system).
//!
//! - **In a call**: a watched app records a microphone. The sidecar lists the active audio
//!   sessions of every capture endpoint (`IAudioSessionManager2`), each with its process id, and
//!   ties each process to a watched app by its executable name or its parent chain (Toolhelp),
//!   as the Linux sidecar does with PulseAudio and `/proc` (`steno_audio_common::calls`). A call
//!   starts at the first scan that sees the app record, and ends after two scans in a row
//!   without it (`CallActivity`, the same debounce as on Linux).
//! - **Title**: the visible top-level windows of the app's processes (`EnumWindows`), read
//!   when the call starts and until a plausible title is found, then kept for the whole call.
//!   The shared heuristics pick the call's window (`steno_audio_common::titles`).
//!
//! WebView2 (`msedgewebview2.exe`) runs inside many apps (the new Teams, Outlook, widgets). Its
//! processes never match a watched app by name (`msedge.exe` is not a prefix of
//! `msedgewebview2.exe`): they only belong to the app that started them, through the parent
//! chain, so a WebView2 window or microphone of another app is never taken for a call app's.

use std::collections::{HashMap, HashSet};

use steno_audio_common::calls::{CallActivity, Transition, owner_by_ancestry};
use steno_audio_common::protocol::{Outgoing, WatchedApp};
use steno_audio_common::titles::{self, WindowCandidate};

use crate::targets::{ProcEntry, proc_table};

/// Process ids that never belong to an app: the idle process and `System`.
const SYSTEM_PIDS: u32 = 4;

/// What one scan says about a watched app.
#[derive(Debug, Clone, PartialEq)]
pub struct AppActivity {
    pub app: WatchedApp,
    /// The app's processes (its own and their descendants, WebView2 helpers included), sorted:
    /// the windows of these processes are the app's.
    pub pids: Vec<u32>,
    /// One of these processes records a microphone.
    pub input_active: bool,
}

/// Each watched app's activity, from the processes that record a microphone (`recording`,
/// one id per active capture session) and the process list. Sténo's own process (`self_pid`)
/// is never part of an app.
pub fn activity(recording: &[u32], procs: &[ProcEntry], apps: &[WatchedApp], self_pid: u32) -> Vec<AppActivity> {
    let table = proc_table(procs);
    let owner = |pid: u32| -> Option<&WatchedApp> {
        if pid <= SYSTEM_PIDS || pid == self_pid {
            return None;
        }
        owner_by_ancestry(pid, &table, apps)
    };
    let recording_apps: HashSet<&str> = recording.iter().filter_map(|pid| owner(*pid)).map(|a| a.id.as_str()).collect();
    let mut pids: HashMap<&str, Vec<u32>> = HashMap::new();
    for p in procs {
        if let Some(a) = owner(p.pid) {
            pids.entry(a.id.as_str()).or_default().push(p.pid);
        }
    }
    apps.iter()
        .map(|app| {
            let mut p = pids.remove(app.id.as_str()).unwrap_or_default();
            p.sort_unstable();
            p.dedup();
            AppActivity { app: app.clone(), pids: p, input_active: recording_apps.contains(app.id.as_str()) }
        })
        .collect()
}

/// Whether a scan needs the process list at all: some process other than Sténo records a
/// microphone. Otherwise no call can start, and the scan only ends the calls still active.
pub fn needs_processes(recording: &[u32], self_pid: u32) -> bool {
    recording.iter().any(|pid| *pid > SYSTEM_PIDS && *pid != self_pid)
}

// MARK: - Windows and titles

/// A visible top-level window, as `EnumWindows` lists them: front to back (Z order).
#[derive(Debug, Clone, PartialEq)]
pub struct WindowEntry {
    pub pid: u32,
    pub title: String,
    /// The window has an owner (a dialog, a pop-up of another window).
    pub owned: bool,
    /// The foreground window (`GetForegroundWindow`).
    pub focused: bool,
}

/// Characters Windows titles carry that the heuristics must not see: Edge writes
/// "Microsoft\u{200B} Edge" with a zero-width space.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}')
}

/// Removes Edge's tab count from a title part: "Meet - abc-defg-hij and 2 more pages" (English)
/// or "… et 2 autres pages" (French) keeps only the active tab's title.
fn strip_tab_count(part: &str) -> &str {
    for (joiner, tails) in [(" and ", &["more page", "more pages"][..]), (" et ", &["autre page", "autres pages"][..])] {
        let Some(i) = part.rfind(joiner) else { continue };
        let rest = &part[i + joiner.len()..];
        let Some((count, tail)) = rest.split_once(' ') else { continue };
        if !count.is_empty() && count.chars().all(|c| c.is_ascii_digit()) && tails.contains(&tail.trim()) {
            return part[..i].trim_end();
        }
    }
    part
}

/// A window title as the shared heuristics expect it: invisible characters removed, and
/// Edge's "and N more pages" dropped from each " - " part.
pub fn normalize_title(raw: &str) -> String {
    let visible: String = raw.chars().filter(|c| !is_invisible(*c)).collect();
    visible.split(" - ").map(strip_tab_count).collect::<Vec<_>>().join(" - ").trim().to_string()
}

/// The windows of the processes `pids`, as candidates for the shared title heuristics. The
/// app's main window is its back-most window without an owner: a call window opens in front of
/// the main window (Teams' meeting window, Slack's huddle), and is then not the main one.
pub fn candidates(windows: &[WindowEntry], pids: &[u32]) -> Vec<WindowCandidate> {
    let mine: Vec<(&WindowEntry, String)> = windows
        .iter()
        .filter(|w| pids.contains(&w.pid))
        .map(|w| (w, normalize_title(&w.title)))
        .filter(|(_, title)| !title.is_empty())
        .collect();
    let main = mine.iter().rposition(|(w, _)| !w.owned);
    mine.into_iter().enumerate().map(|(i, (w, title))| WindowCandidate { title, is_main: Some(i) == main, is_focused: w.focused }).collect()
}

/// The call's title for `app`, `None` when no window says it.
pub fn call_title(app: &AppActivity, windows: &[WindowEntry]) -> Option<String> {
    let c = candidates(windows, &app.pids);
    if c.is_empty() {
        return None;
    }
    titles::pick_title(&app.app, &c)
}

// MARK: - Call state

/// A change to announce with a `call` event.
#[derive(Debug, Clone, PartialEq)]
pub enum CallEvent {
    Started {
        app: WatchedApp,
        title: Option<String>,
    },
    /// The call was announced without a title, and one was found since.
    TitleFound {
        app: WatchedApp,
        title: String,
    },
    Ended {
        app: WatchedApp,
    },
}

impl CallEvent {
    /// The app whose call changed.
    pub fn app(&self) -> &WatchedApp {
        match self {
            CallEvent::Started { app, .. } | CallEvent::TitleFound { app, .. } | CallEvent::Ended { app } => app,
        }
    }

    /// The `call` message the core receives.
    pub fn message(&self) -> Outgoing {
        match self {
            CallEvent::Started { app, title } => Outgoing::Call { active: true, app: app.id.clone(), title: title.clone() },
            CallEvent::TitleFound { app, title } => Outgoing::Call { active: true, app: app.id.clone(), title: Some(title.clone()) },
            CallEvent::Ended { app } => Outgoing::Call { active: false, app: app.id.clone(), title: None },
        }
    }
}

#[derive(Debug, Default)]
struct Tracking {
    activity: CallActivity,
    title: Option<String>,
}

/// The call state of each watched app, one separate state per app.
#[derive(Debug, Default)]
pub struct CallTracker {
    tracking: HashMap<String, Tracking>,
}

impl CallTracker {
    /// Whether a call is active in the app `id`.
    pub fn in_call(&self, id: &str) -> bool {
        self.tracking.get(id).is_some_and(|t| t.activity.active)
    }

    /// Whether some call is active: the scans must go on to see it end.
    pub fn any_call(&self) -> bool {
        self.tracking.values().any(|t| t.activity.active)
    }

    /// The watched list changes from `old` to `new`: a call active in an app no longer watched
    /// is announced as ended, and its state forgotten.
    pub fn set_apps(&mut self, old: &[WatchedApp], new: &[WatchedApp]) -> Vec<CallEvent> {
        let mut events = vec![];
        for app in old {
            if new.iter().any(|a| a.id == app.id) {
                continue;
            }
            if self.tracking.remove(&app.id).is_some_and(|t| t.activity.active) {
                events.push(CallEvent::Ended { app: app.clone() });
            }
        }
        events
    }

    /// One scan. `title` reads the title of an app's call: only called when a call starts, and
    /// while an active call has no title yet (the title is kept once found).
    pub fn update(&mut self, apps: &[AppActivity], mut title: impl FnMut(&AppActivity) -> Option<String>) -> Vec<CallEvent> {
        let mut events = vec![];
        for entry in apps {
            let t = self.tracking.entry(entry.app.id.clone()).or_default();
            match t.activity.update(entry.input_active) {
                Transition::Started => {
                    t.title = title(entry);
                    events.push(CallEvent::Started { app: entry.app.clone(), title: t.title.clone() });
                }
                Transition::Ended => {
                    t.title = None;
                    events.push(CallEvent::Ended { app: entry.app.clone() });
                }
                Transition::None => {
                    if t.activity.active
                        && t.title.is_none()
                        && let Some(found) = title(entry)
                    {
                        t.title = Some(found.clone());
                        events.push(CallEvent::TitleFound { app: entry.app.clone(), title: found });
                    }
                }
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, exe: &str) -> ProcEntry {
        ProcEntry { pid, ppid, exe: exe.into() }
    }

    fn win(pid: u32, title: &str, owned: bool, focused: bool) -> WindowEntry {
        WindowEntry { pid, title: title.into(), owned, focused }
    }

    fn apps() -> Vec<WatchedApp> {
        WatchedApp::windows_catalog()
    }

    /// A made-up machine: the new Teams with its call process and WebView2, Slack, Zoom, Chrome,
    /// Outlook with its own WebView2, and Sténo.
    fn machine() -> Vec<ProcEntry> {
        vec![
            p(4, 0, "System"),
            p(900, 1, "explorer.exe"),
            p(1200, 900, "ms-teams.exe"),
            p(1210, 1200, "ms-teams_modulehost.exe"),
            p(1220, 1200, "msedgewebview2.exe"),
            p(1221, 1220, "msedgewebview2.exe"),
            p(1300, 900, "slack.exe"),
            p(1301, 1300, "slack.exe"),
            p(1400, 900, "Zoom.exe"),
            p(1500, 900, "chrome.exe"),
            p(1501, 1500, "chrome.exe"),
            p(1600, 900, "olk.exe"),
            p(1610, 1600, "msedgewebview2.exe"),
            p(1611, 1610, "msedgewebview2.exe"),
            // A WebView2 process whose parent ended: nobody's.
            p(1700, 5555, "msedgewebview2.exe"),
            p(2000, 900, "steno.exe"),
            p(2001, 2000, "steno-audio.exe"),
        ]
    }

    fn get<'a>(a: &'a [AppActivity], id: &str) -> &'a AppActivity {
        a.iter().find(|x| x.app.id == id).unwrap()
    }

    #[test]
    fn a_microphone_session_is_tied_to_the_app_of_its_process_or_ancestor() {
        // Teams records from its call process, Chrome from a utility process, Outlook's
        // WebView2 records too (dictation), and so does Sténo.
        let a = activity(&[1210, 1501, 1611, 1700, 2001], &machine(), &apps(), 2001);
        assert!(get(&a, "teams").input_active);
        assert!(get(&a, "meet").input_active);
        assert!(!get(&a, "slack").input_active);
        assert!(!get(&a, "zoom").input_active);
        assert_eq!(get(&a, "teams").pids, [1200, 1210, 1220, 1221]);
        assert_eq!(get(&a, "meet").pids, [1500, 1501]);
        assert_eq!(get(&a, "zoom").pids, [1400]);
        // Outlook's WebView2 and the orphan one belong to no app; Sténo neither.
        for app in &a {
            for pid in [1600, 1610, 1611, 1700, 2000, 2001] {
                assert!(!app.pids.contains(&pid), "{pid} in {}", app.app.id);
            }
        }
        assert!(activity(&[1210], &machine(), &[], 2001).is_empty(), "no watched app");
    }

    #[test]
    fn the_process_list_is_only_needed_when_another_process_records() {
        assert!(!needs_processes(&[], 2001));
        assert!(!needs_processes(&[2001, 0, 4], 2001));
        assert!(needs_processes(&[2001, 1210], 2001));
    }

    #[test]
    fn edge_and_invisible_characters_are_cleaned_from_titles() {
        assert_eq!(
            normalize_title("Meet - Weekly sync and 2 more pages - Work - Microsoft\u{200B} Edge"),
            "Meet - Weekly sync - Work - Microsoft Edge"
        );
        assert_eq!(normalize_title("Meet - Point hebdo et 1 autre page - Microsoft\u{200B} Edge"), "Meet - Point hebdo - Microsoft Edge");
        // Words that only look like a tab count are kept.
        assert_eq!(normalize_title("Q and A - Notes"), "Q and A - Notes");
        assert_eq!(normalize_title("Ideas and 3 more pages to read"), "Ideas and 3 more pages to read");
        assert_eq!(normalize_title("\u{FEFF}  "), "");
    }

    #[test]
    fn the_main_window_is_the_back_most_one_without_owner() {
        let windows = [
            win(1200, "Daily Orbit | Microsoft Teams", false, true),
            win(1200, "Settings", true, false),
            win(1200, "Chat | Microsoft Teams", false, false),
            win(1300, "general - Slack", false, false),
            win(1200, "", false, false),
        ];
        let c = candidates(&windows, &[1200, 1210]);
        let summary: Vec<(&str, bool, bool)> = c.iter().map(|w| (w.title.as_str(), w.is_main, w.is_focused)).collect();
        assert_eq!(
            summary,
            [("Daily Orbit | Microsoft Teams", false, true), ("Settings", false, false), ("Chat | Microsoft Teams", true, false)]
        );
        assert!(candidates(&windows, &[42]).is_empty());
    }

    #[test]
    fn each_app_gets_its_call_title_and_never_another_apps_window() {
        let procs = machine();
        let a = activity(&[1210, 1301, 1400, 1501], &procs, &apps(), 2001);
        let windows = [
            // Outlook's WebView2 shows a meeting invitation: not Teams' window.
            win(1610, "Kickoff meeting Lighthouse | Microsoft Teams", false, false),
            win(1200, "Meeting with Robin Lake | Microsoft Teams", false, false),
            win(1200, "Calendar | Microsoft Teams", false, false),
            win(1301, "Huddle: #fleet-team - Acme - Slack", true, false),
            win(1300, "#general - Acme - Slack", false, false),
            win(1400, "Zoom Meeting", false, false),
            win(1400, "Zoom Workplace", false, false),
            win(1500, "Meet - Planning review and 3 more pages - Google Chrome", false, true),
            win(1500, "Inbox - Google Chrome", false, false),
        ];
        let t = |id: &str| call_title(get(&a, id), &windows);
        assert_eq!(t("teams").as_deref(), Some("Meeting with Robin Lake"));
        assert_eq!(t("slack").as_deref(), Some("Huddle: #fleet-team"));
        assert_eq!(t("zoom").as_deref(), Some("Zoom Meeting"));
        assert_eq!(t("meet").as_deref(), Some("Planning review"));
        // Teams in a call with only its main window on a generic page: no title, not a wrong one.
        assert_eq!(call_title(get(&a, "teams"), &[win(1200, "Chat | Microsoft Teams", false, true)]), None);
        // Only the active tab of a browser window is read: a Meet tab behind another is not seen.
        assert_eq!(call_title(get(&a, "meet"), &[win(1500, "Inbox - Google Chrome", false, true)]), None);
    }

    fn teams_activity(active: bool) -> Vec<AppActivity> {
        vec![AppActivity { app: WatchedApp::windows_defaults().remove(0), pids: vec![1200], input_active: active }]
    }

    #[test]
    fn calls_start_at_once_end_after_two_quiet_scans_and_keep_their_first_title() {
        let mut tracker = CallTracker::default();
        let teams = WatchedApp::windows_defaults().remove(0);
        let reads = std::cell::Cell::new(0);
        let none = |_: &AppActivity| {
            reads.set(reads.get() + 1);
            None
        };
        assert_eq!(tracker.update(&teams_activity(false), none), []);
        assert_eq!(reads.get(), 0, "no title is read outside a call");
        assert_eq!(tracker.update(&teams_activity(true), none), [CallEvent::Started { app: teams.clone(), title: None }]);
        assert!(tracker.in_call("teams") && tracker.any_call());
        // The title comes later: announced once, then kept without reading the windows again.
        let found = |_: &AppActivity| Some("Daily Orbit".to_string());
        assert_eq!(
            tracker.update(&teams_activity(true), found),
            [CallEvent::TitleFound { app: teams.clone(), title: "Daily Orbit".into() }]
        );
        assert_eq!(tracker.update(&teams_activity(true), |_| panic!("title read again")), []);
        // One quiet scan (the microphone reopened) is not the end; two are.
        assert_eq!(tracker.update(&teams_activity(false), |_| panic!("title read")), []);
        assert_eq!(tracker.update(&teams_activity(true), |_| panic!("title read")), []);
        assert_eq!(tracker.update(&teams_activity(false), none), []);
        assert_eq!(tracker.update(&teams_activity(false), none), [CallEvent::Ended { app: teams.clone() }]);
        assert!(!tracker.any_call());
        assert_eq!(
            CallEvent::Started { app: teams.clone(), title: Some("Daily Orbit".into()) }.message(),
            Outgoing::Call { active: true, app: "teams".into(), title: Some("Daily Orbit".into()) }
        );
        assert_eq!(CallEvent::Ended { app: teams }.message(), Outgoing::Call { active: false, app: "teams".into(), title: None });
    }

    #[test]
    fn an_app_no_longer_watched_ends_its_call() {
        let mut tracker = CallTracker::default();
        let catalog = apps();
        tracker.update(&teams_activity(true), |_| None);
        let slack_only: Vec<WatchedApp> = catalog.iter().filter(|a| a.id == "slack").cloned().collect();
        let events = tracker.set_apps(&catalog, &slack_only);
        assert_eq!(events, [CallEvent::Ended { app: catalog[0].clone() }]);
        assert!(!tracker.in_call("teams"));
        assert_eq!(tracker.set_apps(&slack_only, &[]), [], "no call in Slack: nothing to announce");
    }
}
