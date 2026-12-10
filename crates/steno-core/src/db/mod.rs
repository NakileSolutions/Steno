//! Accès SQLite : ouverture, pragmas, migrations, et requêtes (one file per domain).

mod domain;
mod drain;
mod extracts;
mod instant_tests;
mod jobs;
mod maintenance;
mod meeting_audio;
mod meetings;
mod merges;
mod privacy;
mod projects;
mod recordings;
mod reports;
mod requests;
mod rows;
mod runtime;
mod search;
mod segments;
mod shares;
mod sources;
#[cfg(test)]
mod tests;

pub(crate) use drain::Drainer;
pub use extracts::{ExtractFilter, MAX_EXTRACT_SENTENCES, MAX_EXTRACT_TITLE};
pub(crate) use jobs::{AbandonedJob, RecoveredJobs};
pub(crate) use meetings::AgentSession;
pub(crate) use merges::MergedMeeting;
pub(crate) use privacy::Withdrawn;
pub(crate) use projects::{CarriedAction, ExportedReport, NewProject, TitledMeeting};
pub(crate) use recordings::ImportedRecording;
pub(crate) use reports::{CarriedDecision, ContinuedAction, NewSummary};
pub use rows::utc_in;
pub(crate) use rows::utc_rfc3339;
pub(crate) use runtime::process_gone;
pub use search::has_search_terms;
pub(crate) use segments::NewNote;
pub use segments::NewSegment;
pub(crate) use shares::{ImportedMeeting, ImportedProject, ProjectInto};

use anyhow::{Context, Result};
use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const MIGRATIONS: &[&str] = &[
    include_str!("migrations/001_init.sql"),
    include_str!("migrations/002_call_app.sql"),
    include_str!("migrations/003_context.sql"),
    include_str!("migrations/004_job_not_before.sql"),
    include_str!("migrations/005_planning.sql"),
    include_str!("migrations/006_projects.sql"),
    include_str!("migrations/007_project_language.sql"),
    include_str!("migrations/008_project_settings.sql"),
    include_str!("migrations/009_project_agent.sql"),
    include_str!("migrations/010_action_checks.sql"),
    include_str!("migrations/011_project_status.sql"),
    include_str!("migrations/012_replaced_decisions.sql"),
    include_str!("migrations/013_request_project.sql"),
    include_str!("migrations/014_calendar_series.sql"),
    include_str!("migrations/015_project_source_rev.sql"),
    include_str!("migrations/016_repo_ids_never_reused.sql"),
    include_str!("migrations/017_shared_meetings.sql"),
    include_str!("migrations/018_shared_projects.sql"),
    include_str!("migrations/019_meeting_merges.sql"),
    include_str!("migrations/020_action_sources.sql"),
    include_str!("migrations/021_meeting_indexes.sql"),
    include_str!("migrations/022_meeting_notepad.sql"),
    include_str!("migrations/023_meeting_audio.sql"),
    include_str!("migrations/024_meeting_extracts.sql"),
];

fn migrations() -> Migrations<'static> {
    Migrations::new(MIGRATIONS.iter().map(|sql| M::up(sql)).collect())
}

/// Connexion partagée. Les requêtes sont courtes : un verrou suffit.
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    path: Option<PathBuf>,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db").field("path", &self.path).finish()
    }
}

fn configure(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "busy_timeout", 5000)?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(())
}

impl Db {
    /// Ouvre (ou crée) la base au chemin donné et applique les migrations.
    pub fn open(path: &Path) -> Result<Db> {
        if let Some(dir) = path.parent() {
            crate::paths::create_private_dir(dir).with_context(|| format!("impossible de créer {}", dir.display()))?;
        }
        let existed = path.exists();
        let mut conn = Connection::open(path).with_context(|| format!("impossible d'ouvrir la base {}", path.display()))?;
        configure(&conn)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        let migs = migrations();
        if existed {
            let current: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
            let known = i64::try_from(MIGRATIONS.len())?;
            if current > known {
                anyhow::bail!(
                    "la base de données {} a été écrite par une version plus récente de Sténo (schéma {current}, cette version connaît jusqu'au {}) : vos données sont intactes ; réinstallez la version plus récente pour les retrouver",
                    path.display(),
                    MIGRATIONS.len()
                );
            }
            if current > 0 && current < known {
                // Sauvegarde juste avant une migration.
                let backup = crate::paths::backups_dir().join(format!(
                    "avant-migration-v{}-{}.db",
                    current,
                    jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S")
                ));
                let _ = crate::paths::create_private_dir(&crate::paths::backups_dir());
                conn.execute("VACUUM INTO ?1", [backup.to_string_lossy().to_string()]).context("sauvegarde avant migration")?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&backup, std::fs::Permissions::from_mode(0o600));
                }
            }
        }
        migs.to_latest(&mut conn).context("migration de la base")?;
        Ok(Db { conn: Arc::new(Mutex::new(conn)), path: Some(path.to_path_buf()) })
    }

    /// Opens an existing database read-only, with no migration and no write (MCP server).
    pub fn open_read_only(path: &Path) -> Result<Db> {
        use rusqlite::OpenFlags;
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .with_context(|| format!("impossible d'ouvrir la base {} en lecture", path.display()))?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.pragma_update(None, "query_only", "ON")?;
        Ok(Db { conn: Arc::new(Mutex::new(conn)), path: Some(path.to_path_buf()) })
    }

    /// Ouvre la base par défaut (`paths::db_path()`).
    pub fn open_default() -> Result<Db> {
        Db::open(&crate::paths::db_path())
    }

    /// Base en mémoire (tests).
    pub fn open_in_memory() -> Result<Db> {
        let mut conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        migrations().to_latest(&mut conn)?;
        Ok(Db { conn: Arc::new(Mutex::new(conn)), path: None })
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Exécute une fonction avec la connexion.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<R>) -> Result<R> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(f(&conn)?)
    }

    /// Exécute une fonction dans une transaction.
    ///
    /// `BEGIN IMMEDIATE`: the app and the CLI share the database, and a deferred transaction
    /// that reads then writes fails with `SQLITE_BUSY_SNAPSHOT` without honouring
    /// `busy_timeout` when the other process wrote in between.
    pub(crate) fn tx<R>(&self, f: impl FnOnce(&rusqlite::Transaction<'_>) -> rusqlite::Result<R>) -> Result<R> {
        self.try_tx(|t| Ok(f(t)?))
    }

    /// [`Db::tx`] for a change that may be refused: any error rolls everything back.
    pub(crate) fn try_tx<R>(&self, f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<R>) -> Result<R> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let r = f(&tx)?;
        tx.commit()?;
        Ok(r)
    }

    /// A consistent copy of the database (`VACUUM INTO`), made on a connection of its own: it
    /// takes as long as the database is big, and the shared one must keep saving the transcript
    /// and the heartbeat meanwhile (WAL: this reader does not block them).
    pub(crate) fn backup_to(&self, dest: &Path) -> Result<()> {
        if dest.exists() {
            std::fs::remove_file(dest)?;
        }
        let copy = |c: &Connection| c.execute("VACUUM INTO ?1", [dest.to_string_lossy().to_string()]);
        match &self.path {
            Some(path) => {
                let own = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                own.pragma_update(None, "busy_timeout", 5000)?;
                copy(&own)?;
            }
            // In memory (tests): only the shared connection holds the data.
            None => {
                self.with(copy)?;
            }
        }
        Ok(())
    }
}
