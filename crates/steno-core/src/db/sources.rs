//! Readable repositories and MCP connectors.

use super::Db;
use super::rows::{connector_row, repo_row};
use crate::model::*;
use crate::now_iso;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

impl Db {
    // ---------------------------------------------------------------- dépôts

    pub fn list_repos(&self) -> Result<Vec<Repo>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id, label, path, use_live, use_correlation, exclude_globs FROM repos ORDER BY label, id")?;
            let rows = st.query_map([], repo_row)?;
            rows.collect()
        })
    }

    pub fn add_repo(&self, path: &str, label: &str) -> Result<Repo> {
        self.with(|c| {
            c.execute(
                "INSERT INTO repos (label, path, use_live, use_correlation, exclude_globs) VALUES (?1,?2,1,1,'') \
                 ON CONFLICT(path) DO UPDATE SET label=excluded.label",
                params![label, path],
            )?;
            c.query_row("SELECT id, label, path, use_live, use_correlation, exclude_globs FROM repos WHERE path=?1", [path], repo_row)
        })
    }

    /// Adds the folder at `path` labelled `label`, or returns the entry already listed for it as it
    /// is: adding a folder twice never resets the label the user gave it (issue #479). `add_repo`
    /// is for a label chosen explicitly, which renames an existing entry.
    pub fn add_repo_keeping_label(&self, path: &str, label: &str) -> Result<Repo> {
        self.with(|c| {
            c.execute(
                "INSERT INTO repos (label, path, use_live, use_correlation, exclude_globs) VALUES (?1,?2,1,1,'') \
                 ON CONFLICT(path) DO NOTHING",
                params![label, path],
            )?;
            c.query_row("SELECT id, label, path, use_live, use_correlation, exclude_globs FROM repos WHERE path=?1", [path], repo_row)
        })
    }

    /// # Errors
    ///
    /// Fails with « dépôt introuvable » for an unknown id, and when `r.path` is another listed
    /// repository's folder.
    pub fn update_repo(&self, r: &Repo) -> Result<Repo> {
        self.try_tx(|t| {
            let other: Option<i64> = t.query_row("SELECT id FROM repos WHERE path=?1", [&r.path], |row| row.get(0)).optional()?;
            if other.is_some_and(|id| id != r.id) {
                anyhow::bail!("ce dossier est déjà dans la liste des dépôts");
            }
            let changed = t.execute(
                "UPDATE repos SET label=?2, path=?3, use_live=?4, use_correlation=?5, exclude_globs=?6 WHERE id=?1",
                params![r.id, r.label, r.path, r.use_live as i64, r.use_correlation as i64, r.exclude_globs],
            )?;
            if changed == 0 {
                anyhow::bail!("dépôt introuvable");
            }
            Ok(t.query_row("SELECT id, label, path, use_live, use_correlation, exclude_globs FROM repos WHERE id=?1", [r.id], repo_row)?)
        })
    }

    /// Removes a repository, and its id from every project's allowlist (`projects.repo_ids`) in the
    /// same transaction: a project restricted to it reads no repository afterwards (`[]`, never
    /// `NULL`, which means all of them). An allowlist that cannot be decoded is left as it is: it
    /// fails closed when read.
    pub fn remove_repo(&self, id: i64) -> Result<()> {
        self.tx(|t| {
            t.execute("DELETE FROM repos WHERE id=?1", [id])?;
            let lists = {
                let mut st = t.prepare("SELECT id, repo_ids FROM projects WHERE repo_ids IS NOT NULL")?;
                let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for (project, json) in lists {
                let Ok(mut ids) = serde_json::from_str::<Vec<i64>>(&json) else { continue };
                if !ids.contains(&id) {
                    continue;
                }
                ids.retain(|i| *i != id);
                let json = serde_json::to_string(&ids).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
                t.execute("UPDATE projects SET repo_ids=?2 WHERE id=?1", params![project, json])?;
            }
            Ok(())
        })
    }

    // ---------------------------------------------------------------- connecteurs

    pub(crate) fn list_connectors(&self, provider: Option<&str>) -> Result<Vec<Connector>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id, provider, name, status, detected_at, use_live, use_correlation, write_blockable \
                 FROM connectors WHERE (?1 IS NULL OR provider=?1) ORDER BY name",
            )?;
            let rows = st.query_map([provider], connector_row)?;
            rows.collect()
        })
    }

    /// Met à jour la liste détectée pour un agent. Les connecteurs disparus sont marqués
    /// `absent`. Un connecteur non bloquable est forcé à « non utilisé ».
    pub(crate) fn sync_connectors(&self, provider: &str, servers: &[(String, String)], write_blockable: bool) -> Result<()> {
        let now = now_iso();
        self.tx(|t| {
            t.execute("UPDATE connectors SET status='absent' WHERE provider=?1", [provider])?;
            for (name, status) in servers {
                t.execute(
                    "INSERT INTO connectors (provider, name, status, detected_at, use_live, use_correlation, write_blockable) \
                     VALUES (?1,?2,?3,?4,0,0,?5) \
                     ON CONFLICT(provider, name) DO UPDATE SET status=excluded.status, detected_at=excluded.detected_at, \
                     write_blockable=excluded.write_blockable",
                    params![provider, name, status, now, write_blockable as i64],
                )?;
            }
            t.execute("UPDATE connectors SET use_live=0, use_correlation=0 WHERE provider=?1 AND write_blockable=0", [provider])?;
            Ok(())
        })
    }

    /// # Errors
    ///
    /// Fails with « connecteur introuvable » for an unknown id.
    pub fn update_connector(&self, id: i64, use_live: bool, use_correlation: bool) -> Result<Connector> {
        self.try_tx(|t| {
            let Some(wb) = t.query_row("SELECT write_blockable FROM connectors WHERE id=?1", [id], |r| r.get::<_, i64>(0)).optional()?
            else {
                anyhow::bail!("connecteur introuvable");
            };
            let (l, co) = if wb == 0 { (false, false) } else { (use_live, use_correlation) };
            t.execute("UPDATE connectors SET use_live=?2, use_correlation=?3 WHERE id=?1", params![id, l as i64, co as i64])?;
            Ok(t.query_row(
                "SELECT id, provider, name, status, detected_at, use_live, use_correlation, write_blockable FROM connectors WHERE id=?1",
                [id],
                connector_row,
            )?)
        })
    }
}
