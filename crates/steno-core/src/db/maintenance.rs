//! Data retention and full deletion.

use super::Db;
use anyhow::Result;

impl Db {
    // ---------------------------------------------------------------- maintenance

    /// Supprime les transcriptions des réunions plus anciennes que la date donnée.
    pub(crate) fn purge_transcripts_before(&self, before: &str) -> Result<usize> {
        self.with(|c| c.execute("DELETE FROM segments WHERE meeting_id IN (SELECT id FROM meetings WHERE started_at < ?1)", [before]))
    }

    pub(crate) fn delete_all(&self) -> Result<()> {
        self.tx(|t| {
            for table in [
                "segments",
                "speakers",
                "notes",
                "requests",
                "report_refs",
                "report_versions",
                "reports",
                "decisions",
                "actions",
                "drafts",
                "jobs",
                "meetings",
                "project_files",
                "projects",
            ] {
                t.execute(&format!("DELETE FROM {table}"), [])?;
            }
            t.execute("INSERT INTO segments_fts(segments_fts) VALUES ('rebuild')", [])?;
            t.execute("INSERT INTO reports_fts(reports_fts) VALUES ('rebuild')", [])?;
            Ok(())
        })
    }
}
