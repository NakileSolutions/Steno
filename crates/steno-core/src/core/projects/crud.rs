//! Projects themselves: list, detail, creation, update, archive, deletion, documents and reports.

use super::{Core, clean_name};
use crate::core::meetings::decode_document;
use crate::events::CoreEvent;
use crate::model::{JobKind, ProjectDetail, ProjectFile, ProjectJob, ProjectReport, ProjectSummary};
use anyhow::{Context, Result, bail};

/// Characters of documents sent with each report, as `ProjectDetail::doc_limit` gives it.
#[expect(clippy::cast_possible_wrap, reason = "at most u32::MAX, asserted just below, which fits in i64")]
const DOC_LIMIT: i64 = {
    assert!(crate::context::MAX_PROJECT_CHARS <= u32::MAX as usize);
    crate::context::MAX_PROJECT_CHARS as i64
};

impl Core {
    /// Projects with their counters; archived ones only when `include_archived`.
    pub fn list_projects(&self, include_archived: bool) -> Result<Vec<ProjectSummary>> {
        self.inner.db.list_projects(include_archived)
    }

    pub fn project_detail(&self, id: i64) -> Result<ProjectDetail> {
        let project = self.project(id)?;
        let files = self.inner.db.project_files(id)?;
        let doc_chars = files.iter().map(|f| f.chars).sum();
        let status = self.inner.db.project_status(id)?;
        let series = self.inner.db.project_series(id)?;
        let job = |kind| -> Result<Option<ProjectJob>> {
            let lang = self.inner.lang();
            Ok(self
                .inner
                .db
                .last_project_job(kind, id)?
                .map(|j| ProjectJob { error: j.error.map(|e| crate::i18n_messages::localize(lang, &e)), ..j }))
        };
        let status_job = job(JobKind::ProjectStatus)?;
        let check_job = job(JobKind::CheckActions)?;
        Ok(ProjectDetail { project, files, doc_chars, doc_limit: DOC_LIMIT, status, series, status_job, check_job })
    }

    pub fn create_project(&self, name: &str) -> Result<ProjectDetail> {
        let id = self.inner.db.insert_project(&clean_name(name)?)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(id)
    }

    /// Name, base context (free text; `None` keeps the current one), report format (`None` = the
    /// settings' default) and spoken language of the meetings (`None` = the settings').
    pub fn update_project<'a>(
        &self,
        id: i64,
        name: &str,
        context: impl Into<Option<&'a str>>,
        template: Option<&str>,
        language: Option<&str>,
    ) -> Result<ProjectDetail> {
        let old_name = self.project(id)?.name;
        let name = clean_name(name)?;
        let template = template.map(str::trim).filter(|t| !t.is_empty());
        if let Some(t) = template {
            crate::report::template(&self.settings(), t).with_context(|| format!("modèle de compte rendu inconnu : {t}"))?;
        }
        let language = language.map(str::trim).filter(|l| !l.is_empty());
        if let Some(l) = language
            && !crate::settings::FINAL_LANGUAGES.contains(&l)
        {
            bail!("langue inconnue : {l}");
        }
        let context = context.into().map(|c| crate::context::cap(c.trim(), crate::context::MAX_CONTEXT_CHARS).0);
        self.inner.db.update_project(id, &name, context.as_deref(), template, language)?;
        self.project_touched(id)?;
        // The note-vault files of its meetings name the project.
        if old_name != name {
            self.inner.refresh_auto_exports(&self.inner.db.project_meeting_ids(id)?);
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(id)
    }

    /// An archived project leaves the pickers and the default lists; its data stays.
    pub fn set_project_archived(&self, id: i64, on: bool) -> Result<()> {
        self.project(id)?;
        self.inner.db.set_project_archived(id, on)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Deletes a project. Its meetings are detached, or deleted with `delete_meetings`. Its queued
    /// and running work is cancelled.
    pub fn delete_project(&self, id: i64, delete_meetings: bool) -> Result<()> {
        self.remove_project(id, delete_meetings)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Deletes a project as [`Core::delete_project`] does, without telling the windows: the caller
    /// emits `MeetingsChanged`, once for a bulk deletion. Returns how many meetings it had, deleted
    /// with it or detached.
    pub(in crate::core) fn remove_project(&self, id: i64, delete_meetings: bool) -> Result<usize> {
        let (ids, withdrawn) = self.inner.db.delete_project(id, delete_meetings)?;
        self.inner.settle(&withdrawn);
        if delete_meetings {
            crate::maintenance::backups_outdated(&self.inner.db);
            Self::remove_meeting_folders(&ids);
        } else {
            // The detached meetings lose the project's context: a report still waiting for
            // the context delay is pushed back, as after any context change.
            for m in &ids {
                self.meeting_context_changed(m)?;
            }
            // Their note-vault files no longer name it.
            self.inner.refresh_auto_exports(&ids);
        }
        self.sync_live_project(&ids, None);
        Ok(ids.len())
    }

    /// Adds a document to the project's base context (content in base64).
    pub fn add_project_file(&self, id: i64, name: &str, data_base64: &str) -> Result<ProjectFile> {
        self.project(id)?;
        let d = decode_document(name, data_base64)?;
        let fid = self.inner.db.add_project_file(id, &d.name, d.kind, d.size, &d.text, d.truncated)?;
        self.project_touched(id)?;
        self.inner.db.project_files(id)?.into_iter().find(|f| f.id == fid).context("document introuvable")
    }

    pub fn delete_project_file(&self, file_id: i64) -> Result<()> {
        if let Some(pid) = self.inner.db.delete_project_file(file_id)? {
            self.project_touched(pid)?;
        }
        Ok(())
    }

    /// Current report of each of the project's meetings, newest first.
    pub fn project_reports(&self, id: i64) -> Result<Vec<ProjectReport>> {
        self.project(id)?;
        self.inner.db.project_reports(id)
    }
}
