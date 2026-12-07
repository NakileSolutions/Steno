//! A process that drains the job queue without owning the heartbeat (`steno ask`,
//! `steno jobs --run`). Its claims carry its id, and it holds a lock on a file next to the
//! database for as long as it lives: the system releases it however the process ends. A core
//! starting meanwhile leaves those jobs alone, and puts them back in the queue once it is gone.

use super::Db;
use anyhow::{Context, Result};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::PathBuf;

/// Start of the `jobs.claim` of a drain: `drain:<drainer id>:<claim id>`.
pub(super) const CLAIM_PREFIX: &str = "drain:";

#[derive(Debug)]
pub(crate) struct Drainer {
    id: uuid::Uuid,
    /// The locked file; none for an in-memory database, which no other process can open.
    lock: Option<(File, PathBuf)>,
}

fn lock_path(db: &Db, id: uuid::Uuid) -> Option<PathBuf> {
    db.path().map(|p| p.with_file_name(format!("drain-{id}.lock")))
}

impl Drainer {
    pub(crate) fn register(db: &Db) -> Result<Drainer> {
        let id = uuid::Uuid::new_v4();
        let lock = lock_path(db, id)
            .map(|path| -> std::io::Result<_> {
                let file = OpenOptions::new().write(true).create_new(true).open(&path)?;
                file.lock()?;
                Ok((file, path))
            })
            .transpose()
            .context("impossible de verrouiller le fichier de la file de tâches")?;
        Ok(Drainer { id, lock })
    }

    /// A new value of `jobs.claim` for this drain.
    pub(super) fn claim(&self) -> String {
        format!("{CLAIM_PREFIX}{}:{}", self.id, uuid::Uuid::new_v4())
    }
}

impl Drop for Drainer {
    fn drop(&mut self) {
        if let Some((_, path)) = &self.lock {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Whether the drain that wrote `claim` still runs. A claim that names none is not one.
pub(super) fn claimer_runs(db: &Db, claim: &str) -> bool {
    let id = claim.strip_prefix(CLAIM_PREFIX).and_then(|c| c.split(':').next()).and_then(|id| uuid::Uuid::parse_str(id).ok());
    let Some(path) = id.and_then(|id| lock_path(db, id)) else { return false };
    let file = match File::open(&path) {
        Ok(file) => file,
        // Removed once its drain ended. Any other failure: leave the job to it.
        Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
    };
    match file.try_lock_shared() {
        Ok(()) => {
            // Left by a drain that was killed.
            let _ = std::fs::remove_file(&path);
            false
        }
        Err(TryLockError::WouldBlock | TryLockError::Error(_)) => true,
    }
}
