//! Corrélation du compte rendu avec la codebase et les connecteurs (PLAN §7.2).

use crate::agents::ToolAccess;
use crate::core::{AgentCall, Inner};
use crate::events::CoreEvent;
use crate::model::{Meeting, ReportRef, Tier};
use anyhow::{Context, Result, bail};

pub(crate) const SECTION: &str = "Liens avec le code et les outils";

/// Correlation mode of a meeting: its project's when the project sets one, else the meeting's
/// (copied from the settings when listening started). The settings' « off » still wins.
fn meeting_mode(inner: &Inner, meeting: &Meeting) -> Option<String> {
    meeting
        .project_id
        .and_then(|p| inner.db.get_project(p).ok().flatten())
        .and_then(|p| p.correlation)
        .or_else(|| meeting.correlation.clone())
}

/// Pourquoi la corrélation est impossible pour cette réunion (ou `None`).
pub(crate) fn blocked_reason(inner: &Inner, meeting: &Meeting) -> Option<String> {
    let s = inner.settings();
    if meeting.confidential {
        return Some("réunion confidentielle : aucun appel IA".into());
    }
    if s.correlation.mode == "off" || meeting_mode(inner, meeting).as_deref() == Some("off") {
        return Some("la corrélation est désactivée".into());
    }
    if s.correlation.is_excluded(meeting.title.as_deref()) {
        return Some("le titre contient un mot d'exclusion".into());
    }
    None
}

/// Faut-il lancer la corrélation automatiquement après le compte rendu ?
pub(crate) fn should_auto(inner: &Inner, meeting: &Meeting) -> bool {
    let mode = meeting_mode(inner, meeting).unwrap_or_else(|| inner.settings().correlation.mode.clone());
    mode == "auto" && blocked_reason(inner, meeting).is_none()
}

pub(crate) async fn run(inner: &Inner, meeting_id: &str) -> Result<()> {
    let meeting = inner.db.get_meeting(meeting_id)?.context("réunion introuvable")?;
    if let Some(r) = blocked_reason(inner, &meeting) {
        bail!("corrélation impossible : {r}");
    }
    let report = inner.db.get_report(meeting_id)?.context("aucun compte rendu à corréler")?;
    let sources = inner.sources_for(false, Some(&meeting))?;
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
    let res = inner.run_agent(call).await?;
    let (md, json) = crate::report::split_json(&res.answer);
    let refs: Vec<ReportRef> = json.and_then(|j| j.get("refs").cloned()).and_then(|r| serde_json::from_value(r).ok()).unwrap_or_default();
    let section_body = crate::report::section(&md, SECTION).unwrap_or_else(|| {
        // L'agent n'a pas mis le titre : tout son texte est la section.
        md.trim().to_string()
    });
    let heading = inner.tr(SECTION, "Links to code and tools");
    let new_md = format!("{base_md}\n\n## {heading}\n\n{section_body}\n");
    let version = inner.db.save_report(
        meeting_id,
        &new_md,
        Some(&inner.settings_for(Some(&meeting)).agent.agent_for(Tier::Search)),
        res.model.as_deref(),
        true,
    )?;
    inner.db.replace_refs(meeting_id, &refs)?;
    inner.emit(CoreEvent::Report { meeting_id: meeting_id.into(), version });
    inner.emit(CoreEvent::MeetingsChanged);
    inner.emit(CoreEvent::Notify {
        title: inner.tr("🔗 Corrélation terminée", "🔗 Correlation done"),
        body: if inner.lang() == "en" { format!("{} link(s) found", refs.len()) } else { format!("{} lien(s) trouvé(s)", refs.len()) },
        route: Some(format!("/meetings/{meeting_id}?tab=report")),
    });
    Ok(())
}
