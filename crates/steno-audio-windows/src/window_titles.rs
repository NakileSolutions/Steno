//! The visible top-level windows, front to back, with their process and title (`EnumWindows`,
//! `GetWindowThreadProcessId`, `GetWindowTextW`, `GetForegroundWindow`). No permission is
//! needed. The heuristics that pick a call's title are in `calls.rs`.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetForegroundWindow, GetWindow, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::BOOL;

use crate::calls::WindowEntry;

/// Longest title read, in UTF-16 units: a meeting title is far shorter.
const TITLE_UNITS: usize = 512;

thread_local! {
    /// The windows `EnumWindows` lists on this thread, filled by [`collect`].
    static LISTED: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}

/// `EnumWindows`' callback: keeps each window and asks for the next one. It reads no pointer,
/// so it needs no `unsafe`.
extern "system" fn collect(hwnd: HWND, _: LPARAM) -> BOOL {
    LISTED.with(|l| l.borrow_mut().push(hwnd));
    BOOL::from(true)
}

/// The visible top-level windows that have a title, front to back. Empty when the listing
/// fails (no desktop: a service session).
#[expect(unsafe_code, reason = "the window functions of user32 have no safe wrapper in std or the windows crate")]
pub(crate) fn top_level_windows() -> Vec<WindowEntry> {
    LISTED.with(|l| l.borrow_mut().clear());
    // SAFETY: `collect` matches WNDENUMPROC, never unwinds (it only pushes to a thread-local
    // vector) and ignores `lparam`. EnumWindows calls it synchronously on this thread, before
    // returning.
    if unsafe { EnumWindows(Some(collect), LPARAM(0)) }.is_err() {
        return vec![];
    }
    let listed = LISTED.with(|l| std::mem::take(&mut *l.borrow_mut()));
    // SAFETY: takes no argument; returns a window handle, possibly null.
    let foreground = unsafe { GetForegroundWindow() };
    let mut out = Vec::new();
    for hwnd in listed {
        // A window may be destroyed while it is read: the calls below then fail (false, 0, an
        // error), they never touch freed memory, since a window handle is not a pointer in
        // this process.
        // SAFETY: `hwnd` is a window handle, valid or stale; the call takes no pointer.
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            continue;
        }
        let mut pid = 0u32;
        // SAFETY: `&mut pid` points to a writable u32 of this frame for the whole call.
        if unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) } == 0 || pid == 0 {
            continue;
        }
        let mut buf = [0u16; TITLE_UNITS];
        // SAFETY: `buf` is a writable buffer of this frame; the function writes at most
        // `buf.len()` units, NUL included, and returns how many it wrote before the NUL. For a
        // window of another process it reads the stored title without sending it a message, so
        // a frozen app cannot block this call.
        let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
        let Ok(len) = usize::try_from(len) else { continue };
        let title = String::from_utf16_lossy(&buf[..len.min(buf.len())]);
        if title.trim().is_empty() {
            continue;
        }
        // SAFETY: as for IsWindowVisible; an error means the window has no owner.
        let owned = unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok();
        out.push(WindowEntry { pid, title, owned, focused: hwnd == foreground });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_the_windows_does_not_fail() {
        // CI runners may have no visible window: only check that every entry is complete.
        for w in top_level_windows() {
            assert!(w.pid != 0 && !w.title.trim().is_empty(), "{w:?}");
        }
    }
}
