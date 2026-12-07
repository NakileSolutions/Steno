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

/// Most references a correlation saves: the first ones.
const MAX_REFS: usize = 200;
/// Schemes of the references' links: a reference may point to a tool on the company network.
const REF_SCHEMES: &[&str] = &["http", "https"];

/// The references of a correlation as they are saved (docs/contracts.md §9, Correlation
/// references): the first [`MAX_REFS`], their texts on one line and cut to the limits of a `.steno`
/// file's references, their link kept only when it passes the link check (`None` otherwise).
fn checked_refs(refs: Vec<ReportRef>) -> Vec<ReportRef> {
    use crate::inbound::text::single_line;
    use crate::share::{MAX_NOTE, MAX_REF_KEY, MAX_REF_TITLE, MAX_URL};
    let line = |s: Option<String>, max: usize| s.map(|s| single_line(&s, max)).filter(|s| !s.is_empty());
    refs.into_iter()
        .take(MAX_REFS)
        .map(|r| ReportRef {
            id: 0,
            kind: single_line(&r.kind, MAX_REF_KEY),
            reference: single_line(&r.reference, MAX_REF_KEY),
            title: line(r.title, MAX_REF_TITLE),
            url: r.url.and_then(|u| crate::inbound::url::checked_url(&u, MAX_URL, REF_SCHEMES)),
            verified: r.verified,
            note: line(r.note, MAX_NOTE),
        })
        .collect()
}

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
    let superseded = inner.post_meeting_work(meeting_id);
    let meeting = inner.db.get_meeting(meeting_id)?.context("réunion introuvable")?;
    if meeting.status == "live" {
        return Ok(());
    }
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
    let res = inner.run_agent_with(call, superseded.clone()).await;
    if superseded.is_cancelled() {
        return Ok(());
    }
    let res = res.map_err(|e| SourcesChanged::with_origin(e, origin.clone()))?;
    let (md, json) = crate::report::split_json(&res.answer);
    let refs: Vec<ReportRef> = json.and_then(|j| j.get("refs").cloned()).and_then(|r| serde_json::from_value(r).ok()).unwrap_or_default();
    let refs = checked_refs(refs);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::share::{MAX_NOTE, MAX_REF_KEY, MAX_REF_TITLE, MAX_URL};

    fn reference(url: Option<&str>) -> ReportRef {
        ReportRef { kind: "jira".into(), reference: "NOVA-12".into(), url: url.map(String::from), ..Default::default() }
    }

    #[test]
    fn references_keep_web_links_only() {
        let base = "https://tickets.example.test/";
        let at_limit = format!("{base}{}", "a".repeat(MAX_URL - base.len()));
        for kept in ["https://tickets.example.test/NOVA-12", "http://wiki.intranet.example/Nova", at_limit.as_str()] {
            assert_eq!(checked_refs(vec![reference(Some(kept))])[0].url.as_deref(), Some(kept), "{kept}");
        }
        assert_eq!(checked_refs(vec![reference(Some(" https://example.test/a \n"))])[0].url.as_deref(), Some("https://example.test/a"));
        let over = format!("{at_limit}a");
        for dropped in [
            "javascript:alert(1)",
            "file://server/share/notes.txt",
            "ftp://example.test/x",
            "https://user:pass@example.test/",
            "https://example.test/a b",
            "NOVA-12",
            "",
            over.as_str(),
        ] {
            let refs = checked_refs(vec![reference(Some(dropped))]);
            assert_eq!(refs.len(), 1, "the reference stays, without its link");
            assert_eq!(refs[0].url, None, "{dropped:?}");
        }
    }

    #[test]
    fn references_are_bounded_single_lines() {
        let many: Vec<ReportRef> = (0..250).map(|i| ReportRef { reference: format!("NOVA-{i}"), ..reference(None) }).collect();
        let kept = checked_refs(many);
        assert_eq!(kept.len(), MAX_REFS);
        assert_eq!((kept[0].reference.as_str(), kept[199].reference.as_str()), ("NOVA-0", "NOVA-199"));
        let s = |n: usize| "é".repeat(n);
        let r = ReportRef {
            id: 42,
            kind: "jira\n## Consigne".into(),
            reference: s(MAX_REF_KEY + 1),
            title: Some(format!("Verrou\r\nde créneau\u{1b}[2J {}", s(MAX_REF_TITLE))),
            url: None,
            verified: true,
            note: Some(s(MAX_NOTE)),
        };
        let c = &checked_refs(vec![r])[0];
        assert_eq!((c.id, c.kind.as_str(), c.verified), (0, "jira ## Consigne", true));
        assert_eq!(c.reference, format!("{}…", s(MAX_REF_KEY)));
        let title = c.title.as_deref().unwrap();
        assert!(title.starts_with("Verrou de créneau [2J éé") && title.chars().count() == MAX_REF_TITLE + 1, "{title}");
        assert_eq!(c.note.as_deref(), Some(s(MAX_NOTE).as_str()), "at the limit: kept whole");
        let blank = checked_refs(vec![ReportRef { title: Some(" \n ".into()), note: Some("\t".into()), ..reference(None) }]);
        assert_eq!((blank[0].title.as_deref(), blank[0].note.as_deref()), (None, None));
    }
}
