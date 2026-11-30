//! Project status (issue #116): where the project stands, written by the agent from the
//! project's recent summaries, open actions and decisions (no tool), with an update of the base
//! context it may suggest. The status is rewritten after each new summary of the project once the
//! user asked for it; a context proposal is only applied when the user accepts it.

use crate::core::{AgentCall, Inner};
use crate::events::CoreEvent;
use crate::model::{Project, Tier};
use anyhow::{Context, Result, bail};

/// Job kind, payload `{"project_id": <id>}`.
pub(crate) const KIND: &str = "project_status";
/// Summaries sent: the most recent ones.
const MAX_REPORTS: usize = 6;
const MAX_DECISIONS: usize = 20;
/// A base context proposal longer than this is not kept.
const MAX_PROPOSAL_CHARS: usize = 8000;

/// Why the project status cannot be written (or `None`).
pub(crate) fn blocked_reason(project: &Project) -> Option<String> {
    project.confidential.then(|| "projet confidentiel : aucun appel IA".into())
}

/// Queues a status update unless one is already pending (`false` then).
pub(crate) fn enqueue(inner: &Inner, project_id: i64) -> Result<bool> {
    if inner.db.has_project_job(KIND, project_id)? {
        return Ok(false);
    }
    inner.db.enqueue_job(KIND, None, &serde_json::json!({ "project_id": project_id }))?;
    inner.jobs_notify.notify_one();
    Ok(true)
}

/// After a summary of a project's meeting: rewrites the status if the project has one (the user
/// asked for it once) and is not confidential.
pub(crate) fn after_report(inner: &Inner, project_id: i64) -> Result<()> {
    let Some(p) = inner.db.get_project(project_id)? else { return Ok(()) };
    if blocked_reason(&p).is_none() && !p.archived && inner.db.project_status(project_id)?.is_some() {
        enqueue(inner, project_id)?;
    }
    Ok(())
}

/// The agent's base context proposal: kept only when it says something new.
pub(crate) fn clean_proposal(json: Option<&serde_json::Value>, current: &str) -> Option<String> {
    let p = json?.get("context_proposal")?.as_str()?.trim();
    (!p.is_empty() && p != current.trim() && p.chars().count() <= MAX_PROPOSAL_CHARS).then(|| p.to_string())
}

pub(crate) async fn run(inner: &Inner, project_id: i64) -> Result<()> {
    let project = inner.db.get_project(project_id)?.context("projet introuvable")?;
    if let Some(r) = blocked_reason(&project) {
        bail!("État du projet impossible : {r}");
    }
    let reports: Vec<(Option<String>, String, String)> = inner
        .db
        .project_reports(project_id)?
        .into_iter()
        .take(MAX_REPORTS)
        .map(|r| (r.title, r.started_at, crate::report::remove_section(&r.markdown, crate::correlate::SECTION)))
        .collect();
    if reports.is_empty() {
        bail!("aucun compte rendu dans ce projet");
    }
    let actions = crate::action_check::open_actions(inner, project_id)?;
    let mut decisions = Vec::new();
    for d in inner.db.list_decisions(None, Some(project_id))? {
        if decisions.len() == MAX_DECISIONS {
            break;
        }
        if d.replaced_in.is_none() && !inner.db.get_meeting(&d.meeting_id)?.map(|m| m.confidential).unwrap_or(true) {
            decisions.push((d.text, d.created_at));
        }
    }
    let previous = inner.db.project_status(project_id)?.map(|s| s.markdown);
    let material = crate::prompts::StatusMaterial {
        project: &project.name,
        context: &project.context,
        previous: previous.as_deref(),
        reports: &reports,
        actions: &actions,
        decisions: &decisions,
    };
    let prompt = crate::prompts::project_status(&material) + crate::i18n::answer_language(inner.lang());
    let call = AgentCall { project: Some(project_id), ..AgentCall::new(None, Tier::Summary, prompt) };
    let res = inner.run_agent(call).await?;
    // The project may have become confidential, or been deleted, while the agent was writing.
    let Some(now) = inner.db.get_project(project_id)? else { return Ok(()) };
    if now.confidential {
        bail!("État du projet impossible : projet confidentiel : aucun appel IA");
    }
    let (md, json) = crate::report::split_json(&res.answer);
    let md = md.trim();
    if md.is_empty() {
        bail!("l'agent n'a pas rédigé d'état du projet");
    }
    let proposal = clean_proposal(json.as_ref(), &now.context);
    inner.db.save_project_status(project_id, md, proposal.as_deref())?;
    inner.emit(CoreEvent::MeetingsChanged);
    if proposal.is_some() {
        inner.emit(CoreEvent::Notify {
            title: inner.tr("📝 Contexte de base : mise à jour proposée", "📝 Base context: update suggested"),
            body: project.name.clone(),
            route: Some(format!("/projects/{project_id}?tab=status")),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposal_kept_only_when_new() {
        let j = |v: serde_json::Value| Some(v);
        assert_eq!(
            clean_proposal(j(serde_json::json!({ "context_proposal": " Livraison le 12 mars. " })).as_ref(), "Livraison en mars."),
            Some("Livraison le 12 mars.".into())
        );
        assert_eq!(
            clean_proposal(j(serde_json::json!({ "context_proposal": "Livraison en mars." })).as_ref(), " Livraison en mars. "),
            None
        );
        assert_eq!(clean_proposal(j(serde_json::json!({ "context_proposal": null })).as_ref(), ""), None);
        assert_eq!(clean_proposal(j(serde_json::json!({ "context_proposal": "  " })).as_ref(), ""), None);
        assert_eq!(clean_proposal(j(serde_json::json!({ "context_proposal": "x".repeat(MAX_PROPOSAL_CHARS + 1) })).as_ref(), ""), None);
        assert_eq!(clean_proposal(None, ""), None);
    }
}
