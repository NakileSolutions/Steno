//! Check of a project's open actions by the agent (issue #116), read-only: for each action,
//! the agent looks through the project's readable sources (repositories, connectors) and
//! proposes a status with its evidence. Sténo never closes an action by itself: the user
//! confirms or dismisses each suggestion.

use crate::agents::ToolAccess;
use crate::core::{AgentCall, Inner};
use crate::events::CoreEvent;
use crate::model::{Action, Project, Tier};
use anyhow::{Context, Result, bail};

/// Job kind, payload `{"project_id": <id>}`.
pub(crate) const KIND: &str = "check_actions";
/// At most this many open actions per check (the most recent ones): one agent run, one budget.
const MAX_ACTIONS: usize = 30;
const STATUSES: &[&str] = &["done", "in_progress", "not_started", "unknown"];

/// Why the project's actions cannot be checked (or `None`): same rules as the correlation,
/// which reads the same sources.
pub(crate) fn blocked_reason(inner: &Inner, project: &Project) -> Option<String> {
    if project.confidential {
        return Some("projet confidentiel : aucun appel IA".into());
    }
    if inner.settings().correlation.mode == "off" || project.correlation.as_deref() == Some("off") {
        return Some(crate::correlate::DISABLED.into());
    }
    None
}

/// Queues a check unless one is already pending or running (`false` then).
pub(crate) fn enqueue(inner: &Inner, project_id: i64) -> Result<bool> {
    let queued = inner.db.enqueue_project_job(KIND, project_id)?;
    if queued {
        inner.jobs_notify.notify_one();
    }
    Ok(queued)
}

/// Open actions that may be sent to the agent: those of the project's non-confidential
/// meetings, most recent first.
pub(crate) fn open_actions(inner: &Inner, project_id: i64) -> Result<Vec<Action>> {
    let mut actions = inner.db.readable_open_actions(project_id)?;
    actions.truncate(MAX_ACTIONS);
    Ok(actions)
}

/// Every open action of the project (not from confidential meetings) whose due date
/// (`YYYY-MM-DD`) is before `today`; free-text due dates ("vendredi") are never overdue.
pub(crate) fn overdue_actions(inner: &Inner, project_id: i64, today: &str) -> Result<Vec<Action>> {
    let is_date = |d: &str| {
        d.len() >= 10 && d.as_bytes()[..10].iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
    };
    let mut actions = inner.db.readable_open_actions(project_id)?;
    actions.retain(|a| a.due.as_deref().is_some_and(|d| is_date(d) && &d[..10] < today));
    Ok(actions)
}

/// When listening starts in a meeting of the project: a notification listing its overdue
/// actions, if any. Only a reminder: nothing starts or changes.
pub(crate) fn remind_overdue(inner: &Inner, project_id: i64) -> Result<()> {
    let today = jiff::ZonedDateTime::now().strftime("%Y-%m-%d").to_string();
    let late = overdue_actions(inner, project_id, &today)?;
    if late.is_empty() {
        return Ok(());
    }
    let Some(project) = inner.db.get_project(project_id)? else { return Ok(()) };
    let mut items: Vec<String> = late
        .iter()
        .take(3)
        .map(|a| match a.owner.as_deref().filter(|o| !o.trim().is_empty()) {
            Some(o) => format!("{o} — {}", a.text),
            None => a.text.clone(),
        })
        .collect();
    if late.len() > 3 {
        items.push(if inner.lang() == "en" { format!("and {} more", late.len() - 3) } else { format!("et {} autre(s)", late.len() - 3) });
    }
    inner.emit(CoreEvent::Notify {
        title: if inner.lang() == "en" {
            format!("⏰ {}: {} overdue action(s)", project.name, late.len())
        } else {
            format!("⏰ {} : {} action(s) en retard", project.name, late.len())
        },
        body: crate::text::truncate(&items.join(" · "), 200),
        route: Some(format!("/projects/{project_id}?tab=actions")),
    });
    Ok(())
}

/// One proposed check, validated against the actions that were sent.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Check {
    pub id: i64,
    pub status: String,
    pub evidence: String,
    pub url: Option<String>,
}

/// Reads the agent's `{"checks": [...]}`: only the ids that were sent, a known status
/// (`unknown` otherwise), a short evidence and an http(s) link. `None` without such an array:
/// nothing was checked.
pub(crate) fn parse_checks(answer: &str, sent: &[i64]) -> Option<Vec<Check>> {
    let (_, json) = crate::report::split_json(answer);
    let items = json.as_ref()?.get("checks")?.as_array()?;
    let mut out: Vec<Check> = Vec::new();
    for it in items {
        let Some(id) = it.get("id").and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))) else {
            continue;
        };
        if !sent.contains(&id) || out.iter().any(|c| c.id == id) {
            continue;
        }
        let status = it.get("status").and_then(|v| v.as_str()).map(str::trim).filter(|s| STATUSES.contains(s)).unwrap_or("unknown");
        let evidence = crate::text::truncate(it.get("evidence").and_then(|v| v.as_str()).unwrap_or("").trim(), 600);
        let url = it
            .get("url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|u| (u.starts_with("https://") || u.starts_with("http://")) && u.len() <= 500 && !u.contains(char::is_whitespace))
            .map(str::to_string);
        out.push(Check { id, status: status.to_string(), evidence, url });
    }
    Some(out)
}

pub(crate) async fn run(inner: &Inner, project_id: i64) -> Result<()> {
    // Queued before the local AI became the main engine: refused now.
    inner.require_agent_features()?;
    let project = inner.db.get_project(project_id)?.context("projet introuvable")?;
    if let Some(r) = blocked_reason(inner, &project) {
        bail!("Vérification des actions impossible : {r}");
    }
    let actions = open_actions(inner, project_id)?;
    if actions.is_empty() {
        return Ok(());
    }
    let sources = inner.sources_for_project(false, Some(project_id))?;
    if sources.repos.is_empty() && sources.connectors.is_empty() {
        bail!("aucune source lisible pour ce projet");
    }
    let budget = inner.settings().correlation.budget;
    let mut src = sources.clone();
    src.budget = budget;
    let prompt = crate::prompts::check_actions(&project.name, &actions, &src) + crate::i18n::answer_language(inner.lang());
    let mut meetings: Vec<String> = actions.iter().map(|a| a.meeting_id.clone()).collect();
    meetings.sort_unstable();
    meetings.dedup();
    let call = AgentCall {
        project: Some(project_id),
        sources: meetings,
        tools: ToolAccess::ReadOnly { connectors: sources.connectors.clone() },
        budget,
        repos: Some(sources.repo_paths()),
        ..AgentCall::new(None, Tier::Search, prompt)
    };
    let scope = call.scope();
    let res = inner.run_agent(call).await?;
    let sent: Vec<i64> = actions.iter().map(|a| a.id).collect();
    let checks = parse_checks(&res.answer, &sent).context("l'agent n'a pas renvoyé de vérification lisible")?;
    let checks: Vec<_> = checks.iter().filter_map(|c| Some((actions.iter().find(|a| a.id == c.id)?, c))).collect();
    #[cfg(test)]
    {
        crate::core::pause::reached("checks");
    }
    let done = inner.db.save_action_checks(project_id, &scope, &checks)?;
    inner.emit(CoreEvent::MeetingsChanged);
    inner.emit(CoreEvent::Notify {
        title: inner.tr("🔎 Actions vérifiées", "🔎 Actions checked"),
        body: if inner.lang() == "en" {
            format!("{}: {done} of {} action(s) look done", project.name, actions.len())
        } else {
            format!("{} : {done} action(s) sur {} semblent faites", project.name, actions.len())
        },
        route: Some(format!("/projects/{project_id}?tab=actions")),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_keeps_sent_ids_and_known_statuses() {
        let answer = "Vérifié.\n```json\n{\"checks\": [\
            {\"id\": 3, \"status\": \"done\", \"evidence\": \"Ticket NOVA-12 fermé\", \"url\": \"https://tickets.example.test/NOVA-12\"},\
            {\"id\": \"4\", \"status\": \"peut-être\", \"evidence\": \"\", \"url\": \"javascript:alert(1)\"},\
            {\"id\": 99, \"status\": \"done\", \"evidence\": \"inventée\"},\
            {\"id\": 3, \"status\": \"not_started\", \"evidence\": \"doublon\"}\
        ]}\n```";
        let got = parse_checks(answer, &[3, 4]).unwrap();
        assert_eq!(
            got,
            vec![
                Check {
                    id: 3,
                    status: "done".into(),
                    evidence: "Ticket NOVA-12 fermé".into(),
                    url: Some("https://tickets.example.test/NOVA-12".into())
                },
                Check { id: 4, status: "unknown".into(), evidence: String::new(), url: None },
            ]
        );
        // No readable answer is not an empty one.
        assert_eq!(parse_checks("pas de JSON", &[3]), None);
        assert_eq!(parse_checks("```json\n{\"checks\": \"aucune\"}\n```", &[3]), None);
        assert_eq!(parse_checks("```json\n{\"checks\": []}\n```", &[3]), Some(vec![]));
    }
}
