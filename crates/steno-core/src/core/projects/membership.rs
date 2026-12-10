//! Which meetings belong to a project: attached by hand, merged, or joined through a calendar series.

use super::Core;
use crate::core::Inner;
use crate::events::CoreEvent;
use crate::model::{Meeting, ProjectDetail};
use anyhow::{Context, Result, bail};

impl Core {
    /// Attaches a meeting to a project, or detaches it (`None`). Allowed while listening and
    /// after the meeting: a report not written yet uses the new project's context and format.
    pub fn set_meeting_project(&self, meeting_id: &str, project_id: Option<i64>) -> Result<()> {
        let attached = self.inner.db.attach_meeting(meeting_id, project_id)?;
        self.inner.settle(&attached.withdrawn);
        if !attached.changed {
            return Ok(());
        }
        self.meeting_context_changed(meeting_id)?;
        self.sync_live_project(&[meeting_id.to_string()], project_id);
        // Its note-vault file names the project.
        self.inner.refresh_auto_exports(&[meeting_id.to_string()]);
        self.inner.emit(CoreEvent::MeetingsChanged);
        // Attached while listening: the same reminder as when listening starts in the project.
        if let Some(pid) = project_id
            && self.inner.db.get_meeting(meeting_id)?.is_some_and(|m| m.status == "live")
            && let Err(e) = crate::action_check::remind_overdue(&self.inner, pid)
        {
            tracing::warn!("overdue actions of project {pid} not reminded: {e:#}");
        }
        Ok(())
    }

    /// Attaches several meetings to a project (or detaches them with `None`), after the user
    /// reviewed them. Returns how many changed.
    pub fn set_meetings_project(&self, meeting_ids: &[String], project_id: Option<i64>) -> Result<usize> {
        let mut changed = 0;
        for id in meeting_ids {
            let before = self.inner.db.get_meeting(id)?.context("réunion introuvable")?.project_id;
            if before != project_id {
                self.set_meeting_project(id, project_id)?;
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Merges `from` into `into`: its meetings move with their actions and decisions (and become
    /// confidential if `into` is), its documents and history questions follow, its base context is
    /// added after `into`'s, then `from` is deleted. `into` keeps its own name and settings. Refused
    /// from a confidential project into one that is not, or when the base context or the documents
    /// would be too long; nothing changes then.
    pub fn merge_projects(&self, from: i64, into: i64) -> Result<ProjectDetail> {
        if from == into {
            bail!("un projet ne peut pas être fusionné avec lui-même");
        }
        let (ids, withdrawn) = self.inner.db.merge_projects(from, into)?;
        self.inner.settle(&withdrawn);
        self.sync_live_project(&ids, Some(into));
        self.project_touched(into)?;
        // The note-vault files of the moved meetings name `into` now (settle above already
        // removed those that became confidential).
        self.inner.refresh_auto_exports(&ids);
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(into)
    }

    /// Links the calendar series of a meeting's recurring event to the meeting's project (`link`),
    /// or unlinks it. Linking also brings the series' meetings that have no project yet into it;
    /// later occurrences join it when they are planned or when listening starts. Returns how many
    /// meetings joined.
    pub fn link_calendar_series(&self, meeting_id: &str, link: bool) -> Result<usize> {
        let m = self.inner.db.get_meeting(meeting_id)?.context("réunion introuvable")?;
        let (series, title) =
            self.inner.db.meeting_series(meeting_id)?.context("cette réunion ne vient pas d'un événement récurrent du calendrier")?;
        if !link {
            self.inner.db.unlink_series(&series)?;
            self.inner.emit(CoreEvent::MeetingsChanged);
            return Ok(0);
        }
        let pid = m.project_id.context("choisissez d'abord le projet de la réunion")?;
        if self.project(pid)?.archived {
            bail!("ce projet est archivé");
        }
        self.inner.db.link_series(&series, pid, &title)?;
        let ids = self.inner.db.series_meetings_without_project(&series)?;
        let n = self.set_meetings_project(&ids, Some(pid))?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(n)
    }

    /// Unlinks a calendar series from its project (from the project's settings). Its meetings
    /// stay in the project; later occurrences no longer join it.
    pub fn unlink_calendar_series(&self, series: &str) -> Result<()> {
        if !self.inner.db.unlink_series(series)? {
            bail!("série introuvable");
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Starts listening, in a project if given (`None`: the planned meeting's project, if any).
    /// The project is set before the capture starts, so its language reaches the recognizer.
    pub async fn start_meeting_in(&self, title: Option<String>, in_person: bool, project_id: Option<i64>) -> Result<Meeting> {
        if let Some(pid) = project_id
            && self.project(pid)?.archived
        {
            bail!("ce projet est archivé");
        }
        self.start_live(title, in_person, project_id).await
    }
}

/// A meeting linked to an occurrence of a calendar series joins the project the series is linked
/// to, if it has no project yet (and the project is not archived). A confidential project makes it
/// confidential: its pending requests and jobs are cancelled, as when the user ticks the box.
pub(crate) fn join_series_project(inner: &Inner, meeting_id: &str) -> Result<Option<i64>> {
    let Some((project_id, withdrawn)) = inner.db.join_series(meeting_id)? else { return Ok(None) };
    inner.settle(&withdrawn);
    // The meeting being listened to: the live state follows.
    inner.set_live_state_of(meeting_id, |m| m.project_id = Some(project_id));
    tracing::info!("meeting {meeting_id} joined project {project_id} through its calendar series");
    inner.emit(CoreEvent::MeetingsChanged);
    Ok(Some(project_id))
}
