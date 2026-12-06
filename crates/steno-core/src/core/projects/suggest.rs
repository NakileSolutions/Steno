//! Suggested projects: series found in the history, and the likely project of a meeting.

use super::Core;
use crate::db::TitledMeeting;
use crate::model::{ProjectSuggestion, SuggestedMeeting};
use anyhow::{Context, Result};

/// Meetings with the same title from which a project is suggested.
const MIN_SERIES: usize = 2;
/// Suggestions returned at most.
const MAX_SUGGESTIONS: usize = 20;
/// Runtime key: normalized titles whose suggestion the user dismissed (JSON array).
pub(in crate::core) const DISMISSED_KEY: &str = "project_suggestions_dismissed";

impl Core {
    /// Projects to create (or join) from the history: finished meetings without a project
    /// whose titles match once dates and numbers are left out. Nothing is attached here.
    pub fn suggest_projects(&self) -> Result<Vec<ProjectSuggestion>> {
        let dismissed = self.dismissed_suggestions()?;
        let projects = self.inner.db.list_projects(false)?;
        let mut groups: Vec<(String, Vec<SuggestedMeeting>)> = vec![];
        for TitledMeeting { id, title, started_at } in self.inner.db.titled_meetings_without_project()? {
            let key = crate::text::title_key(&title);
            if key.is_empty() || dismissed.contains(&key) {
                continue;
            }
            let m = SuggestedMeeting { id, title: Some(title), started_at };
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, list)) => list.push(m),
                None => groups.push((key, vec![m])),
            }
        }
        let mut out: Vec<ProjectSuggestion> = groups
            .into_iter()
            .filter(|(_, list)| list.len() >= MIN_SERIES)
            .map(|(key, meetings)| {
                // The most frequent spelling of the title, the most recent one on a tie.
                let names: Vec<String> = meetings.iter().filter_map(|m| m.title.as_deref()).map(crate::text::series_name).collect();
                let name = names
                    .iter()
                    .filter(|n| !n.is_empty())
                    .max_by_key(|n| (names.iter().filter(|x| x == n).count(), std::cmp::Reverse(names.iter().position(|x| x == *n))))
                    .cloned()
                    .unwrap_or_else(|| key.clone());
                let project_id = projects.iter().find(|p| crate::text::title_key(&p.project.name) == key).map(|p| p.project.id);
                ProjectSuggestion { key, name, project_id, meetings }
            })
            .collect();
        // Largest series first, then the most recently held (instants: the offsets may differ).
        let latest =
            |s: &ProjectSuggestion| s.meetings.first().and_then(|m| steno_protocol::parse_rfc3339(&m.started_at)).map(|t| t.timestamp());
        out.sort_by(|a, b| b.meetings.len().cmp(&a.meetings.len()).then_with(|| latest(b).cmp(&latest(a))));
        out.truncate(MAX_SUGGESTIONS);
        Ok(out)
    }

    /// Likely project of a meeting about to start (`title`: the call's or the one typed) or just
    /// started (`meeting_id`, without a project yet). Nothing is attached: the user confirms.
    /// 1. the latest meeting with the same title (dates and numbers left out) in a project,
    ///    planned ones included;
    /// 2. for a started meeting, the habit: at least two meetings of one project on the same
    ///    weekday, within 30 minutes of the same time, from the same call app.
    pub fn suggest_project(&self, title: Option<&str>, meeting_id: Option<&str>) -> Result<Option<i64>> {
        let meeting = match meeting_id {
            Some(id) => Some(self.inner.db.get_meeting(id)?.context("réunion introuvable")?),
            None => None,
        };
        if meeting.as_ref().is_some_and(|m| m.project_id.is_some()) {
            return Ok(None);
        }
        let title = title
            .map(str::to_string)
            .or_else(|| meeting.as_ref().filter(|m| m.title_source.as_deref() != Some("inferred")).and_then(|m| m.title.clone()));
        let recent: Vec<_> =
            self.inner.db.recent_project_meetings()?.into_iter().filter(|r| Some(&r.id) != meeting.as_ref().map(|m| &m.id)).collect();
        if let Some(key) = title.as_deref().map(crate::text::title_key).filter(|k| !k.is_empty())
            && let Some(r) = recent.iter().find(|r| r.title.as_deref().map(crate::text::title_key).as_deref() == Some(key.as_str()))
        {
            return Ok(Some(r.project_id));
        }
        let Some(m) = meeting.filter(|m| m.call_app.as_deref().is_some_and(|a| a != crate::model::ROOM)) else {
            return Ok(None);
        };
        let Some(at) = steno_protocol::parse_rfc3339(&m.started_at) else {
            return Ok(None);
        };
        let minutes = |z: &jiff::ZonedDateTime| i32::from(z.hour()) * 60 + i32::from(z.minute());
        let mut counts: Vec<(i64, usize)> = vec![];
        for r in recent.iter().filter(|r| !r.planned) {
            let Some(z) = steno_protocol::parse_rfc3339(&r.started_at) else { continue };
            if r.call_app == m.call_app && z.weekday() == at.weekday() && (minutes(&z) - minutes(&at)).abs() <= 30 {
                match counts.iter_mut().find(|(p, _)| *p == r.project_id) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((r.project_id, 1)),
                }
            }
        }
        Ok(counts.into_iter().filter(|(_, n)| *n >= 2).max_by_key(|(_, n)| *n).map(|(p, _)| p))
    }

    /// The suggestion for these titles is not offered again.
    pub fn dismiss_project_suggestion(&self, key: &str) -> Result<()> {
        let key = crate::text::title_key(key);
        let mut list = self.dismissed_suggestions()?;
        if !key.is_empty() && !list.contains(&key) {
            list.push(key);
            self.inner.db.set_runtime(DISMISSED_KEY, &serde_json::to_string(&list)?)?;
        }
        Ok(())
    }

    fn dismissed_suggestions(&self) -> Result<Vec<String>> {
        match self.inner.db.get_runtime(DISMISSED_KEY)? {
            Some((v, _)) => serde_json::from_str(&v).context("suggestions de projets écartées illisibles"),
            None => Ok(vec![]),
        }
    }
}
