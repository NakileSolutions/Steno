//! Projects: meetings grouped by hand, with a base context and a report format reused for
//! each of them (issue #116).

mod crud;
mod export;
mod followup;
mod membership;
mod settings;
mod suggest;
mod template;
#[cfg(test)]
mod tests;

pub(crate) use membership::join_series_project;
pub(super) use suggest::DISMISSED_KEY;

use super::Core;
use crate::model::{JobKind, Project};
use anyhow::{Context, Result, bail};

/// Longest project name kept (characters).
pub(crate) const MAX_NAME_CHARS: usize = 120;

/// A project name on one line (control characters and line separators become spaces, as in any
/// title), cut beyond [`MAX_NAME_CHARS`].
fn clean_name(name: &str) -> Result<String> {
    let name = crate::inbound::text::single_line(name, MAX_NAME_CHARS);
    if name.is_empty() {
        bail!("le nom du projet est vide");
    }
    Ok(name)
}

impl Core {
    fn project(&self, id: i64) -> Result<Project> {
        self.inner.db.get_project(id)?.context("projet introuvable")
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
        if self.inner.db.pending_job_start(JobKind::Report, meeting_id)?.is_some() {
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
