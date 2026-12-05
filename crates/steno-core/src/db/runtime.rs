//! Settings, runtime keys and the running core's heartbeat.

use super::Db;
use crate::now_iso;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

/// `runtime` key of the running core's heartbeat (its pid, rewritten every 5 s).
const HEARTBEAT: &str = "app_heartbeat";

/// A heartbeat less than 15 s old. One dated more than a few seconds ahead of the clock (written
/// while the clock was ahead, by a process now gone) is stale: otherwise it would count as fresh
/// until the clock catches up.
fn heartbeat_fresh(at: &str) -> bool {
    /// Clock skew tolerated between processes writing and reading the heartbeat.
    const FUTURE_TOLERANCE_S: i64 = 5;
    steno_protocol::parse_rfc3339(at)
        .is_some_and(|t| (-FUTURE_TOLERANCE_S..15).contains(&jiff::Timestamp::now().duration_since(t.timestamp()).as_secs()))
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

    /// Vrai si l'app a signalé sa présence il y a moins de 15 s.
    pub fn app_is_running(&self) -> Result<bool> {
        Ok(self.get_runtime(HEARTBEAT)?.is_some_and(|(_, at)| heartbeat_fresh(&at)))
    }

    /// Writes this process's heartbeat, unless another process owns a fresh one: a second
    /// core (`steno serve` next to the app) does not take the app's place. It takes over
    /// once the owner's heartbeat is stale. True if this process owns the heartbeat.
    pub(crate) fn beat_heartbeat(&self, pid: u32) -> Result<bool> {
        let pid = pid.to_string();
        self.tx(|c| {
            let current: Option<(String, String)> = c
                .query_row("SELECT value, updated_at FROM runtime WHERE key=?1", [HEARTBEAT], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            if current.is_some_and(|(owner, at)| owner != pid && heartbeat_fresh(&at)) {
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
                "UPDATE runtime SET value='stopped', updated_at='1970-01-01T00:00:00+00:00' WHERE key=?1 AND value=?2",
                params![HEARTBEAT, pid.to_string()],
            )
        })?;
        Ok(())
    }

    /// True if another process (not this one) signalled its presence less than 15 s ago.
    pub(crate) fn other_process_running(&self) -> Result<bool> {
        let own = std::process::id().to_string();
        Ok(self.get_runtime(HEARTBEAT)?.is_some_and(|(pid, at)| pid != own && heartbeat_fresh(&at)))
    }
}
