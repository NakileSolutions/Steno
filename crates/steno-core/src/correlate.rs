//! Corrélation du compte rendu avec la codebase et les connecteurs (PLAN §7.2).

use crate::agents::ToolAccess;
use crate::core::{AgentCall, Inner, RunOrigin, SourcesChanged};
use crate::events::CoreEvent;
use crate::model::{CorrelationMode, JobKind, Meeting, Project, ReportRef, Tier};
use crate::prompts::Sources;
use anyhow::{Context, Result, bail};

pub(crate) const SECTION: &str = "Liens avec le code et les outils";
/// Reasons shown to the user, translated by `i18n_messages`.
pub(crate) const DISABLED: &str = "la corrélation est désactivée";
pub(crate) const UNREADABLE: &str = "projet illisible";

/// Correlation mode of a meeting: its project's when the project sets one, else the meeting's
/// (copied from the settings when listening started). The settings' « off » still wins.
fn meeting_mode(project: Option<&Project>, meeting: &Meeting) -> Option<CorrelationMode> {
    project.and_then(|p| p.correlation).or(meeting.correlation)
}

/// The meeting's project; an unreadable or missing one is an error, never "no project".
fn project_of(inner: &Inner, meeting: &Meeting) -> Result<Option<Project>> {
    let Some(pid) = meeting.project_id else { return Ok(None) };
    Ok(Some(inner.db.get_project(pid)?.context("projet introuvable")?))
}

/// Pourquoi la corrélation est impossible pour cette réunion (ou `None`).
pub(crate) fn blocked_reason(inner: &Inner, meeting: &Meeting) -> Option<String> {
    match project_of(inner, meeting) {
        Ok(project) => blocked_by(inner, meeting, project.as_ref()).map(Into::into),
        Err(e) => {
            tracing::error!("correlation refused, project of meeting {} unreadable: {e:#}", meeting.id);
            Some(UNREADABLE.into())
        }
    }
}

fn blocked_by(inner: &Inner, meeting: &Meeting, project: Option<&Project>) -> Option<&'static str> {
    let s = inner.settings();
    if meeting.confidential {
        return Some("réunion confidentielle : aucun appel IA");
    }
    if s.agent.local_only() {
        return Some(crate::core::LOCAL_ONLY);
    }
    if project.is_some_and(|p| p.confidential) {
        return Some("projet confidentiel : aucun appel IA");
    }
    if s.correlation.mode == CorrelationMode::Off || meeting_mode(project, meeting) == Some(CorrelationMode::Off) {
        return Some(DISABLED);
    }
    if s.correlation.is_excluded(meeting.title.as_deref()) {
        return Some("le titre contient un mot d'exclusion");
    }
    None
}

/// Faut-il lancer la corrélation automatiquement après le compte rendu ?
pub(crate) fn should_auto(inner: &Inner, meeting: &Meeting) -> bool {
    let project = match project_of(inner, meeting) {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("no automatic correlation, project of meeting {} unreadable: {e:#}", meeting.id);
            return false;
        }
    };
    let mode = meeting_mode(project.as_ref(), meeting).unwrap_or_else(|| inner.settings().correlation.mode);
    mode == CorrelationMode::Auto && blocked_by(inner, meeting, project.as_ref()).is_none()
}

/// What a correlation of the meeting works with now: its agent and model, repositories and connectors.
pub(crate) fn origin(inner: &Inner, meeting: &Meeting) -> Result<RunOrigin> {
    origin_of(inner, meeting, &inner.sources_for(false, Some(meeting))?)
}

fn origin_of(inner: &Inner, meeting: &Meeting, sources: &Sources) -> Result<RunOrigin> {
    let agent = inner.settings_for(Some(meeting))?.agent;
    Ok(RunOrigin {
        project: meeting.project_id,
        agent: agent.agent_for(Tier::Search),
        model: agent.model_for(Tier::Search),
        repos: sources.repos.iter().map(|(_, path)| path.clone()).collect(),
        connectors: sources.connectors.clone(),
    })
}

/// Queues a correlation of the meeting with what it may read now: it never reads more, even if the
/// meeting changes project before its turn comes.
pub(crate) fn enqueue(inner: &Inner, meeting: &Meeting) -> Result<()> {
    // Not queued if the meeting became confidential since `meeting` was read.
    if inner.db.enqueue_meeting_job(JobKind::Correlate, &meeting.id, &serde_json::json!({ "origin": origin(inner, meeting)? }))? {
        inner.jobs_notify.notify_one();
    }
    Ok(())
}

/// `limit`: what the job was queued with; in another project, nothing more is read.
pub(crate) async fn run(inner: &Inner, meeting_id: &str, limit: Option<&RunOrigin>) -> Result<()> {
    let meeting = inner.db.get_meeting(meeting_id)?.context("réunion introuvable")?;
    if let Some(r) = blocked_reason(inner, &meeting) {
        bail!("corrélation impossible : {r}");
    }
    let report = inner.db.get_report(meeting_id)?.context("aucun compte rendu à corréler")?;
    let sources = inner.sources_for(false, Some(&meeting))?;
    let origin = origin_of(inner, &meeting, &sources)?;
    if let Some(limit) = limit.filter(|l| l.project != origin.project && !origin.within(l)) {
        return Err(SourcesChanged { origin: Some(Box::new(limit.clone())) }.into());
    }
    let connectors = sources.connectors.clone();
    let budget = inner.settings().correlation.budget;
    let mut src = sources.clone();
    src.budget = budget;
    let base_md = crate::report::remove_section(&report.markdown, SECTION);
    let prompt = crate::prompts::correlate(&meeting, &base_md, &src) + crate::i18n::answer_language(inner.lang());
    inner.emit(CoreEvent::Notify {
        title: inner.tr("🔗 Corrélation en cours", "🔗 Correlating"),
        body: meeting.title.clone().unwrap_or_default(),
        route: None,
    });
    let call = AgentCall {
        tools: ToolAccess::ReadOnly { connectors },
        budget,
        repos: Some(sources.repo_paths()),
        ..AgentCall::new(Some(&meeting), Tier::Search, prompt)
    };
    let scope = call.scope();
    let res = inner.run_agent(call).await.map_err(|e| SourcesChanged::with_origin(e, origin.clone()))?;
    let (md, json) = crate::report::split_json(&res.answer);
    let refs: Vec<ReportRef> = json.and_then(|j| j.get("refs").cloned()).and_then(|r| serde_json::from_value(r).ok()).unwrap_or_default();
    let section_body = crate::report::section(&md, SECTION).unwrap_or_else(|| {
        // L'agent n'a pas mis le titre : tout son texte est la section.
        md.trim().to_string()
    });
    let heading = inner.tr(SECTION, "Links to code and tools");
    let new_md = format!("{base_md}\n\n## {heading}\n\n{section_body}\n");
    #[cfg(test)]
    {
        crate::core::pause::reached("correlation");
    }
    let version = inner
        .db
        .save_correlation(meeting_id, &scope, &new_md, (&origin.agent, res.model.as_deref()), &refs)
        .map_err(|e| SourcesChanged::with_origin(e, origin))?;
    inner.emit(CoreEvent::Report { meeting_id: meeting_id.into(), version });
    inner.emit(CoreEvent::MeetingsChanged);
    inner.emit(CoreEvent::Notify {
        title: inner.tr("🔗 Corrélation terminée", "🔗 Correlation done"),
        body: if inner.lang() == "en" { format!("{} link(s) found", refs.len()) } else { format!("{} lien(s) trouvé(s)", refs.len()) },
        route: Some(format!("/meetings/{meeting_id}?tab=report")),
    });
    Ok(())
}
