//! Pure call heuristics, the same on every system: which watched app a process belongs to (name
//! prefix, otherwise its parent chain), call start and end with a debounce at the end, and the
//! apps a `start` captures. The sidecar of each system lists the processes and audio streams
//! (`/proc` and PulseAudio on Linux) and feeds them here.

use std::collections::HashMap;

use crate::protocol::WatchedApp;

/// A process, as the call heuristics see it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: Option<u32>,
    /// Noms à comparer aux préfixes : `comm`, nom de l'exécutable, identifiant Flatpak, nom du snap.
    pub names: Vec<String>,
}

// MARK: - Anti-rebond (pur, testé)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transition {
    None,
    Started,
    Ended,
}

/// Début dès qu'un processus enregistre le micro, fin après `inactive_polls_to_end` relevés
/// négatifs consécutifs.
#[derive(Debug, Clone)]
pub struct CallActivity {
    pub active: bool,
    inactive_polls: u32,
    inactive_polls_to_end: u32,
}

impl Default for CallActivity {
    fn default() -> Self {
        CallActivity { active: false, inactive_polls: 0, inactive_polls_to_end: 2 }
    }
}

impl CallActivity {
    pub fn update(&mut self, input_active: bool) -> Transition {
        if input_active {
            self.inactive_polls = 0;
            if self.active {
                return Transition::None;
            }
            self.active = true;
            return Transition::Started;
        }
        if !self.active {
            return Transition::None;
        }
        self.inactive_polls += 1;
        if self.inactive_polls < self.inactive_polls_to_end {
            return Transition::None;
        }
        self.active = false;
        self.inactive_polls = 0;
        Transition::Ended
    }
}

/// `start.apps` résolu contre la liste surveillée : les apps demandées connues, ou toutes les
/// apps surveillées si la demande est vide ou ne désigne aucune app connue.
pub fn resolve_capture(requested: &[String], watched: &[WatchedApp]) -> (Vec<WatchedApp>, Vec<String>) {
    let known: Vec<WatchedApp> = requested.iter().filter_map(|id| watched.iter().find(|a| &a.id == id).cloned()).collect();
    let unknown: Vec<String> = requested.iter().filter(|id| !watched.iter().any(|a| &a.id == *id)).cloned().collect();
    (if known.is_empty() { watched.to_vec() } else { known }, unknown)
}

// MARK: - Attribution (pure, testée)

/// App de plus long préfixe parmi des noms candidats.
pub fn match_names<'a>(names: &[String], apps: &'a [WatchedApp]) -> Option<&'a WatchedApp> {
    let mut best: Option<(&WatchedApp, usize)> = None;
    for n in names {
        if let Some((a, len)) = WatchedApp::best_match(n, apps)
            && len > best.map(|b| b.1).unwrap_or(0)
        {
            best = Some((a, len));
        }
    }
    best.map(|b| b.0)
}

/// App du processus `pid` ou de son premier ancêtre reconnu (16 niveaux au plus).
pub fn owner_by_ancestry<'a>(pid: u32, procs: &HashMap<u32, ProcInfo>, apps: &'a [WatchedApp]) -> Option<&'a WatchedApp> {
    let mut current = pid;
    for _ in 0..16 {
        let p = procs.get(&current)?;
        if let Some(a) = match_names(&p.names, apps) {
            return Some(a);
        }
        match p.ppid {
            Some(pp) if pp > 1 && pp != current => current = pp,
            _ => return None,
        }
    }
    None
}

/// The app an audio stream belongs to: its own `names` (executable, sandbox ids), otherwise the
/// process `pid` and its parents, otherwise the name the stream announces (`app_name`).
pub fn attribute<'a>(
    names: &[String],
    pid: Option<u32>,
    app_name: Option<&str>,
    procs: &HashMap<u32, ProcInfo>,
    apps: &'a [WatchedApp],
) -> Option<&'a WatchedApp> {
    if let Some(a) = match_names(names, apps) {
        return Some(a);
    }
    if let Some(a) = pid.and_then(|pid| owner_by_ancestry(pid, procs, apps)) {
        return Some(a);
    }
    // Dernier recours : le nom annoncé (« Slack », « Zoom »…). Les apps Electron annoncent souvent
    // « Chromium » : on ne le tente qu'après l'exécutable et la descendance, et jamais pour un
    // navigateur (un nom « Chromium » ne prouve pas que le son vient du navigateur).
    app_name.and_then(|n| WatchedApp::best_match(n, apps)).map(|b| b.0).filter(|a| crate::titles::kind(a) != crate::titles::Kind::Browser)
}

/// INFO line for a call that starts: whether a window title was found, never the title itself
/// (it is often the meeting's name; steno.log ends up in bug reports).
pub fn call_started_line(app: &str, title: Option<&str>) -> String {
    format!("call {app} detected (title: {})", if title.is_some() { "found" } else { "unknown" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_started_line_has_no_title() {
        let line = call_started_line("Slack", Some("Budget review - Robin"));
        assert_eq!(line, "call Slack detected (title: found)");
        assert_eq!(call_started_line("Slack", None), "call Slack detected (title: unknown)");
    }

    #[test]
    fn anti_rebond() {
        let mut a = CallActivity::default();
        assert_eq!(a.update(true), Transition::Started);
        assert_eq!(a.update(true), Transition::None);
        assert_eq!(a.update(false), Transition::None);
        assert_eq!(a.update(true), Transition::None);
        assert_eq!(a.update(false), Transition::None);
        assert_eq!(a.update(false), Transition::Ended);
        assert_eq!(a.update(false), Transition::None);
    }

    #[test]
    fn selection_des_apps_captees() {
        let w = WatchedApp::linux_catalog();
        let (apps, unknown) = resolve_capture(&["slack".into(), "inconnue".into()], &w);
        assert_eq!(apps.len(), 1);
        assert_eq!(unknown, vec!["inconnue"]);
        assert_eq!(resolve_capture(&[], &w).0.len(), w.len());
        assert_eq!(resolve_capture(&["x".into()], &w).0.len(), w.len());
    }

    #[test]
    fn a_stream_is_attributed_by_name_then_parents_then_announced_name() {
        let apps = WatchedApp::linux_catalog();
        let procs: HashMap<u32, ProcInfo> = [
            (301, ProcInfo { pid: 301, ppid: Some(1), names: vec!["teams-for-linux".into()] }),
            (302, ProcInfo { pid: 302, ppid: Some(301), names: vec!["electron-helper".into()] }),
        ]
        .into_iter()
        .collect();
        let id = |a: Option<&WatchedApp>| a.map(|a| a.id.clone());
        assert_eq!(id(attribute(&["slack".into()], Some(302), None, &procs, &apps)).as_deref(), Some("slack"));
        assert_eq!(id(attribute(&[], Some(302), Some("Slack"), &procs, &apps)).as_deref(), Some("teams"));
        assert_eq!(id(attribute(&[], None, Some("Slack"), &procs, &apps)).as_deref(), Some("slack"));
        assert_eq!(id(attribute(&[], None, Some("Chromium"), &procs, &apps)), None);
    }
}
