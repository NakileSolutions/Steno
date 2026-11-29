//! Projects: meetings grouped by hand, with a base context and a report format reused for
//! each of them (issue #116).

use super::Core;
use super::meetings::decode_document;
use crate::events::CoreEvent;
use crate::model::{Meeting, Project, ProjectDetail, ProjectFile, ProjectReport, ProjectSummary};
use anyhow::{Context, Result, bail};

/// Longest project name kept (characters).
const MAX_NAME_CHARS: usize = 120;

fn clean_name(name: &str) -> Result<String> {
    let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_NAME_CHARS).collect();
    if name.is_empty() {
        bail!("le nom du projet est vide");
    }
    Ok(name)
}

impl Core {
    /// Projects with their counters; archived ones only when `include_archived`.
    pub fn list_projects(&self, include_archived: bool) -> Result<Vec<ProjectSummary>> {
        self.inner.db.list_projects(include_archived)
    }

    fn project(&self, id: i64) -> Result<Project> {
        self.inner.db.get_project(id)?.context("projet introuvable")
    }

    pub fn project_detail(&self, id: i64) -> Result<ProjectDetail> {
        let project = self.project(id)?;
        let files = self.inner.db.project_files(id)?;
        let doc_chars = files.iter().map(|f| f.chars).sum();
        Ok(ProjectDetail { project, files, doc_chars, doc_limit: crate::context::MAX_PROJECT_CHARS as i64 })
    }

    pub fn create_project(&self, name: &str) -> Result<ProjectDetail> {
        let id = self.inner.db.insert_project(&clean_name(name)?)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(id)
    }

    /// Name, base context (free text) and report format (`None` = the settings' default).
    pub fn update_project(&self, id: i64, name: &str, context: &str, template: Option<&str>) -> Result<ProjectDetail> {
        self.project(id)?;
        let name = clean_name(name)?;
        let template = template.map(str::trim).filter(|t| !t.is_empty());
        if let Some(t) = template {
            crate::report::template(&self.settings(), t).with_context(|| format!("modèle de compte rendu inconnu : {t}"))?;
        }
        let (context, _) = crate::context::cap(context.trim(), crate::context::MAX_FILE_CHARS);
        self.inner.db.update_project(id, &name, &context, template)?;
        self.project_touched(id)?;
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

    /// Deletes a project. Its meetings are detached, or deleted with `delete_meetings`.
    pub fn delete_project(&self, id: i64, delete_meetings: bool) -> Result<()> {
        self.project(id)?;
        let ids = self.inner.db.project_meeting_ids(id)?;
        if delete_meetings {
            if ids.iter().any(|m| self.inner.db.get_meeting(m).ok().flatten().is_some_and(|m| m.status == "live")) {
                bail!("une réunion du projet est en cours");
            }
            for m in &ids {
                self.delete_meeting(m)?;
            }
        }
        self.inner.db.delete_project(id)?;
        if !delete_meetings {
            // The detached meetings lose the project's context: a report still waiting for
            // the context delay is pushed back, as after any context change.
            for m in &ids {
                self.meeting_context_changed(m)?;
            }
        }
        self.sync_live_project(&ids, None);
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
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

    /// Attaches a meeting to a project, or detaches it (`None`). Allowed while listening and
    /// after the meeting: a report not written yet uses the new project's context and format.
    pub fn set_meeting_project(&self, meeting_id: &str, project_id: Option<i64>) -> Result<()> {
        let m = self.inner.db.get_meeting(meeting_id)?.context("réunion introuvable")?;
        if let Some(pid) = project_id {
            let p = self.project(pid)?;
            if p.archived && m.project_id != Some(pid) {
                bail!("ce projet est archivé");
            }
        }
        if m.project_id == project_id {
            return Ok(());
        }
        self.inner.db.set_meeting_project(meeting_id, project_id)?;
        self.meeting_context_changed(meeting_id)?;
        self.sync_live_project(&[meeting_id.to_string()], project_id);
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Starts listening, in a project if given (`None`: the planned meeting's project, if any).
    pub async fn start_meeting_in(&self, title: Option<String>, in_person: bool, project_id: Option<i64>) -> Result<Meeting> {
        if let Some(pid) = project_id
            && self.project(pid)?.archived
        {
            bail!("ce projet est archivé");
        }
        let mut m = self.start_meeting_with(title, in_person).await?;
        if let Some(pid) = project_id
            && m.project_id != Some(pid)
        {
            self.set_meeting_project(&m.id, Some(pid))?;
            m.project_id = Some(pid);
        }
        Ok(m)
    }

    /// The project's base context or format changed: reports of its meetings that still wait
    /// for the context delay are pushed back.
    fn project_touched(&self, id: i64) -> Result<()> {
        for m in self.inner.db.project_meeting_ids(id)? {
            self.meeting_context_changed(&m)?;
        }
        Ok(())
    }

    fn meeting_context_changed(&self, meeting_id: &str) -> Result<()> {
        if self.inner.db.pending_job_start("report", meeting_id)?.is_some() {
            crate::report::context_touched(&self.inner, meeting_id)?;
        }
        Ok(())
    }

    /// Keeps the live state's meeting in step with its project.
    fn sync_live_project(&self, meeting_ids: &[String], project_id: Option<i64>) {
        let live = self.inner.live_state.lock().unwrap_or_else(|e| e.into_inner()).meeting.as_ref().map(|m| m.id.clone());
        if live.is_some_and(|id| meeting_ids.contains(&id)) {
            self.inner.set_live_state(|s| {
                if let Some(m) = &mut s.meeting {
                    m.project_id = project_id;
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;
    use base64::Engine;

    fn core() -> Core {
        Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap()
    }

    fn meeting(core: &Core, id: &str, title: &str, status: &str) {
        core.db()
            .insert_meeting(&Meeting {
                id: id.into(),
                title: Some(title.into()),
                title_source: Some("user".into()),
                started_at: "2026-11-24T10:00:00+01:00".into(),
                ended_at: None,
                status: status.into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id: None,
            })
            .unwrap();
    }

    #[test]
    fn create_update_archive_and_delete() {
        let core = core();
        assert!(core.create_project("   ").is_err(), "empty name refused");
        let p = core.create_project("  Refonte   Nova ").unwrap();
        assert_eq!(p.project.name, "Refonte Nova");
        assert!(core.update_project(p.project.id, "Nova", "", Some("inconnu")).is_err(), "unknown format refused");
        let p = core.update_project(p.project.id, "Nova", "  Objectif : TVA belge  ", Some("daily")).unwrap();
        assert_eq!((p.project.context.as_str(), p.project.template.as_deref()), ("Objectif : TVA belge", Some("daily")));

        meeting(&core, "m1", "Point Nova", "done");
        core.set_meeting_project("m1", Some(p.project.id)).unwrap();
        core.set_project_archived(p.project.id, true).unwrap();
        assert!(core.list_projects(false).unwrap().is_empty());
        // An archived project keeps its meetings but takes no new one.
        meeting(&core, "m2", "Autre point", "done");
        assert!(core.set_meeting_project("m2", Some(p.project.id)).is_err());
        assert!(core.set_meeting_project("m1", Some(p.project.id)).is_ok(), "no change for a meeting already in it");

        core.delete_project(p.project.id, false).unwrap();
        assert_eq!(core.db().get_meeting("m1").unwrap().unwrap().project_id, None);
        assert!(core.project_detail(p.project.id).is_err());
    }

    #[test]
    fn delete_with_meetings_removes_them() {
        let core = core();
        let p = core.create_project("Orion").unwrap().project.id;
        meeting(&core, "m1", "Comité Orion", "done");
        meeting(&core, "m2", "Point libre", "done");
        core.set_meeting_project("m1", Some(p)).unwrap();
        core.delete_project(p, true).unwrap();
        assert!(core.db().get_meeting("m1").unwrap().is_none());
        assert!(core.db().get_meeting("m2").unwrap().is_some(), "meetings of other projects stay");

        let p = core.create_project("Orion").unwrap().project.id;
        meeting(&core, "live", "Comité Orion", "live");
        core.set_meeting_project("live", Some(p)).unwrap();
        assert!(core.delete_project(p, true).is_err(), "a meeting in progress is never deleted with its project");
    }

    /// The project's format applies when the meeting has none, before the last meeting with
    /// the same title; its base context and documents reach the report.
    #[test]
    fn project_format_and_context_reach_the_report() {
        let core = core();
        meeting(&core, "old", "Point Nova", "done");
        core.set_meeting_context("old", "", Some("mail")).unwrap();
        meeting(&core, "m1", "Point Nova", "done");
        assert_eq!(core.meeting_context("m1").unwrap().inherited_source.as_deref(), Some("title"));

        let p = core.create_project("Nova").unwrap().project.id;
        core.update_project(p, "Nova", "Livraison prévue en mars.", Some("client")).unwrap();
        let doc = base64::engine::general_purpose::STANDARD.encode("Taux de TVA belge : 21 %.");
        let f = core.add_project_file(p, "cadrage.md", &doc).unwrap();
        assert_eq!(core.project_detail(p).unwrap().doc_chars, f.chars);
        core.set_meeting_project("m1", Some(p)).unwrap();

        let c = core.meeting_context("m1").unwrap();
        assert_eq!((c.inherited_template.as_deref(), c.inherited_source.as_deref()), (Some("client"), Some("project")));
        let m = core.db().get_meeting("m1").unwrap().unwrap();
        let ctx = crate::report::report_context(&core.inner, &m).unwrap();
        assert_eq!(ctx.template.as_ref().map(|t| t.0.as_str()), Some("Point client"));
        let project = ctx.project.as_ref().unwrap();
        assert_eq!(project.text, "Livraison prévue en mars.");
        assert_eq!(project.docs[0].0, "cadrage.md");

        // The meeting's own format wins.
        core.set_meeting_context("m1", "", Some("daily")).unwrap();
        let m = core.db().get_meeting("m1").unwrap().unwrap();
        let ctx = crate::report::report_context(&core.inner, &m).unwrap();
        assert_eq!(ctx.template.map(|t| t.0), Some("Daily / point d'équipe".to_string()));

        core.delete_project_file(f.id).unwrap();
        assert!(core.project_detail(p).unwrap().files.is_empty());
    }

    #[test]
    fn reports_of_the_project() {
        let core = core();
        let p = core.create_project("Nova").unwrap().project.id;
        meeting(&core, "m1", "Point Nova", "done");
        meeting(&core, "m2", "Point Nova", "done");
        core.set_meeting_project("m1", Some(p)).unwrap();
        core.set_meeting_project("m2", Some(p)).unwrap();
        core.set_confidential("m2", true).unwrap();
        core.db().save_report("m1", "# Point Nova\n## En bref\nTVA validée.", Some("fake"), None, false).unwrap();
        let reports = core.project_reports(p).unwrap();
        assert_eq!(reports.len(), 1);
        assert!(reports[0].markdown.contains("TVA validée"));
    }
}
