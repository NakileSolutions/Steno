//! Follow-up between meetings: action checks, project status, base context proposal, brief.

use super::Core;
use crate::events::CoreEvent;
use crate::model::{ProjectBrief, ProjectDetail};
use anyhow::{Context, Result, bail};

impl Core {
    /// Queues a read-only check of the project's open actions by the agent (search use): each
    /// action gets a proposed status and its evidence, which the user confirms or dismisses.
    pub fn check_project_actions(&self, id: i64) -> Result<()> {
        self.inner.require_agent_features()?;
        let p = self.inner.db.get_project(id)?.context("projet introuvable")?;
        if let Some(r) = crate::action_check::blocked_reason(&self.inner, &p) {
            bail!("Vérification des actions impossible : {r}");
        }
        if crate::action_check::open_actions(&self.inner, id)?.is_empty() {
            bail!("aucune action en attente à vérifier");
        }
        let src = self.inner.sources_for_project(false, Some(id))?;
        if src.repos.is_empty() && src.connectors.is_empty() {
            bail!("aucune source lisible pour ce projet");
        }
        if !crate::action_check::enqueue(&self.inner, id)? {
            bail!("une vérification des actions est déjà en cours");
        }
        Ok(())
    }

    /// Queues a rewrite of the project status by the agent (summary use, no tool). Once a project
    /// has a status, it is also rewritten after each new summary of its meetings.
    pub fn refresh_project_status(&self, id: i64) -> Result<()> {
        self.inner.require_agent_features()?;
        let p = self.inner.db.get_project(id)?.context("projet introuvable")?;
        if let Some(r) = crate::project_status::blocked_reason(&p) {
            bail!("État du projet impossible : {r}");
        }
        if self.inner.db.project_reports(id)?.is_empty() {
            bail!("aucun compte rendu dans ce projet");
        }
        if !crate::project_status::enqueue(&self.inner, id)? {
            bail!("l'état du projet est déjà en cours de mise à jour");
        }
        Ok(())
    }

    /// Replaces the base context with the agent's proposal (the user accepted it). Refused when the
    /// proposal is no longer the `expected` one, which the user read.
    pub fn apply_context_proposal(&self, id: i64, expected: Option<&str>) -> Result<ProjectDetail> {
        self.project(id)?;
        self.inner.db.accept_context_proposal(id, expected)?;
        self.project_touched(id)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        self.project_detail(id)
    }

    /// Dismisses the agent's base context proposal (the base context is unchanged).
    pub fn dismiss_context_proposal(&self, id: i64) -> Result<()> {
        self.project(id)?;
        self.inner.db.clear_context_proposal(id)?;
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Brief before a meeting of the project (`meeting_id`: the planned meeting being prepared;
    /// none: the next one). No AI call; nothing from a confidential meeting.
    pub fn project_brief(&self, id: i64, meeting_id: Option<&str>) -> Result<ProjectBrief> {
        self.project(id)?;
        let before = match meeting_id {
            Some(mid) => self.inner.db.get_meeting(mid)?.context("réunion introuvable")?.started_at,
            None => crate::now_iso(),
        };
        let mut brief = ProjectBrief { actions: crate::action_check::open_actions(&self.inner, id)?, ..Default::default() };
        if let Some(last) = self.inner.db.last_project_meeting(id, &before, meeting_id)? {
            brief.decisions = self.inner.db.decisions(&last.id)?.into_iter().filter(|d| d.replaced_in.is_none()).collect();
            brief.questions = self
                .inner
                .db
                .get_report(&last.id)?
                .and_then(|r| crate::report::section(&r.markdown, "Questions ouvertes"))
                .unwrap_or_default();
            brief.last_meeting = Some(last);
        }
        Ok(brief)
    }

    /// A decision marked as replaced stands again (the user says it was not replaced).
    pub fn restore_decision(&self, id: i64) -> Result<()> {
        if !self.inner.db.restore_decision(id)? {
            bail!("décision introuvable");
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }

    /// Dismisses the agent's check of an action (the action itself is unchanged).
    pub fn dismiss_action_check(&self, action_id: i64) -> Result<()> {
        if !self.inner.db.clear_action_check(action_id)? {
            bail!("action introuvable");
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        Ok(())
    }
}
