//! Settings, runtime keys and the running core's heartbeat.

use super::Db;
use crate::now_iso;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

/// `runtime` key of the running core's heartbeat (its pid, rewritten every 5 s).
const HEARTBEAT: &str = "app_heartbeat";
/// Value of the heartbeat after a clean shutdown.
const STOPPED: &str = "stopped";

/// A heartbeat less than 15 s old. One dated more than a few seconds ahead of the clock (written
/// while the clock was ahead, by a process now gone) is stale: otherwise it would count as fresh
/// until the clock catches up.
fn heartbeat_fresh(at: &str) -> bool {
    /// Clock skew tolerated between processes writing and reading the heartbeat.
    const FUTURE_TOLERANCE_S: i64 = 5;
    steno_protocol::parse_rfc3339(at)
        .is_some_and(|t| (-FUTURE_TOLERANCE_S..15).contains(&jiff::Timestamp::now().duration_since(t.timestamp()).as_secs()))
}

/// Whether the process that wrote this heartbeat no longer exists. `false` whenever that is not
/// certain (not a pid, a process of another user, no way to ask), so a heartbeat then only goes
/// stale with age.
#[cfg(unix)]
#[expect(unsafe_code, reason = "std has no way to ask whether a pid exists; kill with signal 0 does")]
pub(crate) fn process_gone(owner: &str) -> bool {
    // 0, 1 and negative values name process groups, every process, or init.
    let Some(pid) = owner.parse::<libc::pid_t>().ok().filter(|p| *p > 1) else { return false };
    // SAFETY: kill takes no pointers and has no memory-safety preconditions; signal 0 sends
    // nothing, it only checks that `pid` (> 1, a single process) exists.
    let found = unsafe { libc::kill(pid, 0) };
    found == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// Windows: the process cannot be opened because no process has this id, or it has exited (a
/// handle another program still holds keeps an exited process's id taken).
#[cfg(windows)]
#[expect(unsafe_code, reason = "std has no way to ask whether a pid exists; OpenProcess does")]
pub(crate) fn process_gone(owner: &str) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // 0 is the idle process and 4 the system: never a heartbeat's.
    let Some(pid) = owner.parse::<u32>().ok().filter(|p| *p > 4) else { return false };
    // SAFETY: OpenProcess takes no pointers; it returns a new handle, or null on failure.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        // Access denied (another user's process) means it exists.
        return std::io::Error::last_os_error().raw_os_error() == i32::try_from(ERROR_INVALID_PARAMETER).ok();
    }
    let mut code: u32 = 0;
    // SAFETY: `handle` was just opened with the right to query the process, and `code` is valid
    // for writes. The handle is closed once, right after.
    let read = unsafe { GetExitCodeProcess(handle, &mut code) };
    // SAFETY: `handle` is open and owned here; it is not used after this call.
    unsafe { CloseHandle(handle) };
    read != 0 && u32::try_from(STILL_ACTIVE).is_ok_and(|active| code != active)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn process_gone(_owner: &str) -> bool {
    false
}

/// A heartbeat that still counts: recent, and written by a process that has not gone since (a
/// crash leaves a recent one behind).
fn heartbeat_live(owner: &str, at: &str) -> bool {
    heartbeat_fresh(at) && !process_gone(owner)
}

impl Db {
    // ---------------------------------------------------------------- réglages / runtime

    pub(crate) fn get_setting(&self, key: &str) -> Result<Option<String>> {
        self.with(|c| c.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional())
    }

    pub(crate) fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO settings (key, value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, value],
            )
        })?;
        Ok(())
    }

    pub(crate) fn set_runtime(&self, key: &str, value: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO runtime (key, value, updated_at) VALUES (?1,?2,?3) \
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
                params![key, value, now_iso()],
            )
        })?;
        Ok(())
    }

    pub(crate) fn get_runtime(&self, key: &str) -> Result<Option<(String, String)>> {
        self.with(|c| c.query_row("SELECT value, updated_at FROM runtime WHERE key=?1", [key], |r| Ok((r.get(0)?, r.get(1)?))).optional())
    }

    pub(crate) fn delete_runtime(&self, key: &str) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM runtime WHERE key=?1", [key]))?;
        Ok(())
    }

    /// Deletes a runtime key, only if it still holds `value`.
    pub(crate) fn clear_runtime_if(&self, key: &str, value: &str) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM runtime WHERE key=?1 AND value=?2", params![key, value]))?;
        Ok(())
    }

    /// Vrai si l'app a signalé sa présence il y a moins de 15 s et n'a pas disparu depuis.
    pub fn app_is_running(&self) -> Result<bool> {
        Ok(self.get_runtime(HEARTBEAT)?.is_some_and(|(owner, at)| heartbeat_live(&owner, &at)))
    }

    /// Writes this process's heartbeat, unless another process owns a fresh one: a second
    /// core (`steno serve` next to the app) does not take the app's place. It takes over
    /// once the owner's heartbeat is stale or its process is gone. True if this process owns the heartbeat.
    pub(crate) fn beat_heartbeat(&self, pid: u32) -> Result<bool> {
        let pid = pid.to_string();
        self.tx(|c| {
            let current: Option<(String, String)> = c
                .query_row("SELECT value, updated_at FROM runtime WHERE key=?1", [HEARTBEAT], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            if current.is_some_and(|(owner, at)| owner != pid && heartbeat_live(&owner, &at)) {
                return Ok(false);
            }
            c.execute(
                "INSERT INTO runtime (key, value, updated_at) VALUES (?1,?2,?3) \
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
                params![HEARTBEAT, pid, now_iso()],
            )?;
            Ok(true)
        })
    }

    /// On shutdown: marks the heartbeat stopped, only if this process owns it.
    pub(crate) fn release_heartbeat(&self, pid: u32) -> Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE runtime SET value=?3, updated_at='1970-01-01T00:00:00+00:00' WHERE key=?1 AND value=?2",
                params![HEARTBEAT, pid.to_string(), STOPPED],
            )
        })?;
        Ok(())
    }

    /// The pid of the other process that last wrote the heartbeat, however old: `None` when this
    /// one wrote it, or after a clean shutdown.
    pub(crate) fn other_heartbeat_owner(&self) -> Result<Option<String>> {
        let own = std::process::id().to_string();
        Ok(self.get_runtime(HEARTBEAT)?.map(|(owner, _)| owner).filter(|owner| *owner != own && owner != STOPPED))
    }

    /// True if another process (not this one) signalled its presence less than 15 s ago.
    pub(crate) fn other_process_running(&self) -> Result<bool> {
        let own = std::process::id().to_string();
        Ok(self.get_runtime(HEARTBEAT)?.is_some_and(|(pid, at)| pid != own && heartbeat_live(&pid, &at)))
    }
}

#[cfg(test)]
mod tests {
    use super::process_gone;

    #[test]
    fn a_running_process_is_not_gone_an_exited_one_is() {
        assert!(!process_gone(&std::process::id().to_string()));
        // This test program, asked only to list its tests: it exits at once.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--list", "--format", "terse", "a_running_process_is_not_gone"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id().to_string();
        child.wait().unwrap();
        drop(child);
        assert!(process_gone(&pid), "process {pid} exited");
        for not_a_pid in ["", "abc", "0", "1", "-5"] {
            assert!(!process_gone(not_a_pid), "{not_a_pid:?}");
        }
    }
}
