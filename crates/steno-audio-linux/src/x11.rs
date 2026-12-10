//! Titres des fenêtres par X11 (EWMH : `_NET_CLIENT_LIST`, `_NET_WM_PID`, `_NET_WM_NAME`,
//! `_NET_ACTIVE_WINDOW`). Sous Wayland, seules les apps qui passent par XWayland (souvent les
//! apps Electron : Teams for Linux, Slack, Discord…) sont visibles ; sinon le titre reste
//! inconnu (`"title": null`, prévu par le contrat).

use std::collections::HashSet;

use x11rb::connection::Connection;
use x11rb::errors::{ConnectionError, ReplyError};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, Window};
use x11rb::rust_connection::RustConnection;

use steno_audio_common::titles::WindowCandidate;

/// The X11 connection is broken (X server or XWayland restarted): it will never answer again
/// and must be replaced. An X11 error reply (a window destroyed meanwhile) is not one.
#[derive(Debug)]
pub(crate) struct ConnectionLost(pub(crate) String);

impl From<ConnectionError> for ConnectionLost {
    fn from(e: ConnectionError) -> Self {
        ConnectionLost(e.to_string())
    }
}

/// Window lists by process, as the call monitor needs them (a trait so tests can fake a
/// connection that breaks).
pub(crate) trait WindowSource {
    /// Top-level windows of the processes `pids`; `Err` when the connection is broken.
    fn windows(&self, pids: &HashSet<u32>) -> Result<Vec<WindowCandidate>, ConnectionLost>;
}

/// A reply, `None` for an X11 error (the request failed, the connection is fine).
fn reply<T>(r: Result<T, ReplyError>) -> Result<Option<T>, ConnectionLost> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(ReplyError::X11Error(_)) => Ok(None),
        Err(ReplyError::ConnectionError(e)) => Err(e.into()),
    }
}

pub(crate) struct X11 {
    conn: RustConnection,
    root: Window,
    atoms: Atoms,
}

struct Atoms {
    client_list: u32,
    wm_pid: u32,
    net_wm_name: u32,
    utf8: u32,
    active: u32,
}

impl X11 {
    pub(crate) fn connect() -> Option<X11> {
        std::env::var_os("DISPLAY")?;
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let atom = |n: &str| -> Option<u32> { Some(conn.intern_atom(false, n.as_bytes()).ok()?.reply().ok()?.atom) };
        let atoms = Atoms {
            client_list: atom("_NET_CLIENT_LIST")?,
            wm_pid: atom("_NET_WM_PID")?,
            net_wm_name: atom("_NET_WM_NAME")?,
            utf8: atom("UTF8_STRING")?,
            active: atom("_NET_ACTIVE_WINDOW")?,
        };
        Some(X11 { conn, root, atoms })
    }

    fn u32s(&self, w: Window, prop: u32, ty: impl Into<u32>) -> Result<Vec<u32>, ConnectionLost> {
        let r = reply(self.conn.get_property(false, w, prop, ty.into(), 0, 4096)?.reply())?;
        Ok(r.and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default())
    }

    fn title(&self, w: Window) -> Result<Option<String>, ConnectionLost> {
        let get = |prop: u32, ty: u32| -> Result<Option<String>, ConnectionLost> {
            let Some(r) = reply(self.conn.get_property(false, w, prop, ty, 0, 1024)?.reply())? else { return Ok(None) };
            let s = String::from_utf8_lossy(&r.value).trim().to_string();
            Ok((!s.is_empty()).then_some(s))
        };
        match get(self.atoms.net_wm_name, self.atoms.utf8)? {
            Some(t) => Ok(Some(t)),
            None => get(AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()),
        }
    }
}

impl WindowSource for X11 {
    /// Fenêtres de premier niveau appartenant aux processus `pids`.
    fn windows(&self, pids: &HashSet<u32>) -> Result<Vec<WindowCandidate>, ConnectionLost> {
        if pids.is_empty() {
            return Ok(vec![]);
        }
        let active = self.u32s(self.root, self.atoms.active, AtomEnum::WINDOW)?.first().copied();
        let mut seen_pid: HashSet<u32> = HashSet::new();
        let mut out = vec![];
        for w in self.u32s(self.root, self.atoms.client_list, AtomEnum::WINDOW)? {
            let Some(pid) = self.u32s(w, self.atoms.wm_pid, AtomEnum::CARDINAL)?.first().copied() else { continue };
            if !pids.contains(&pid) {
                continue;
            }
            let Some(title) = self.title(w)? else { continue };
            // La première fenêtre (ordre de création) d'un processus fait office de fenêtre principale.
            let is_main = seen_pid.insert(pid);
            out.push(WindowCandidate { title, is_main, is_focused: Some(w) == active });
        }
        self.conn.flush()?;
        Ok(out)
    }
}

/// Whether an X server answers now (a full [`X11::connect`], then the connection is closed).
pub(crate) fn reachable() -> bool {
    X11::connect().is_some()
}
