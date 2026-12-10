//! Requests: creation, control commands and cancellation.

use super::agent_run::is_publish_request;
use super::{Core, Inner};
use crate::events::CoreEvent;
use crate::live::LiveCmd;
use crate::model::*;
use crate::now_iso;
use anyhow::{Context, Result, bail};

impl Core {
    // ------------------------------------------------------------------ demandes

    /// Demande tapée (ou CLI). `meeting_id` absent : réunion en cours s'il y en a une.
    /// `Stop` or `Cancel` when the text starts with such a command verb.
    pub(crate) fn control_intent(&self, query: &str) -> Option<Intent> {
        crate::wake::Detector::new(&self.settings().voice)
            .detect_aside(query.trim())
            .filter(|d| d.verb.is_some() && matches!(d.intent, Intent::Stop | Intent::Cancel))
            .map(|d| d.intent)
    }

    pub fn ask(&self, query: &str, meeting_id: Option<&str>, origin: &str) -> Result<Request> {
        let q = query.trim();
        if q.is_empty() {
            bail!("la demande est vide");
        }
        let meeting_id = match meeting_id {
            Some(id) => Some(id.to_string()),
            None => self.inner.db.live_meeting()?.map(|m| m.id),
        };
        // Un verbe en tête choisit l'intention (« note … », « vérifie … »), sinon recherche.
        let det = crate::wake::Detector::new(&self.settings().voice);
        let (intent, query, verb) = match det.detect_aside(q) {
            Some(d) if d.verb.is_some() => (d.intent, if d.query.is_empty() { q.to_string() } else { d.query }, d.verb),
            _ => (Intent::Search, q.to_string(), None),
        };
        if intent.needs_agent() {
            self.inner.require_agent_features()?;
        }
        create_request(&self.inner, meeting_id.as_deref(), origin, intent, &query, verb.as_deref(), &[])
    }

    /// Question sur l'historique des réunions.
    pub fn ask_history(&self, query: &str, origin: &str) -> Result<Request> {
        self.ask_history_in(query, origin, RequestScope::AllMeetings)
    }

    /// Question about the history of the meetings in `scope`. Refused for a confidential project: no
    /// AI call.
    pub fn ask_history_in(&self, query: &str, origin: &str, scope: RequestScope) -> Result<Request> {
        // « arrête l'écoute », « annule » are commands, not questions about past meetings.
        if self.control_intent(query).is_some() {
            return self.ask(query, None, origin);
        }
        self.inner.require_agent_features()?;
        if let RequestScope::Project(pid) = scope {
            let p = self.inner.db.get_project(pid)?.context("projet introuvable")?;
            if p.confidential {
                bail!("projet confidentiel : aucun appel IA");
            }
        }
        create_request_in(&self.inner, None, origin, Intent::History, query.trim(), None, &[], scope)
    }

    pub fn cancel_request(&self, id: &str) -> Result<()> {
        cancel_request(&self.inner, id)
    }

    /// The latest requests, errors and refusals in the language of the settings.
    pub fn recent_requests(&self, limit: i64) -> Result<Vec<Request>> {
        Ok(self.inner.db.recent_requests(limit)?.into_iter().map(|r| self.inner.localized_request(r)).collect())
    }
}

/// Crée une demande et, si besoin, la tâche correspondante.
pub(crate) fn create_request(
    inner: &Inner,
    meeting_id: Option<&str>,
    origin: &str,
    intent: Intent,
    query: &str,
    verb: Option<&str>,
    segment_ids: &[i64],
) -> Result<Request> {
    create_request_in(inner, meeting_id, origin, intent, query, verb, segment_ids, RequestScope::AllMeetings)
}

/// [`create_request`] that may only draw from the past meetings in `scope`.
#[expect(clippy::too_many_arguments, reason = "the request's fields, passed through")]
pub(crate) fn create_request_in(
    inner: &Inner,
    meeting_id: Option<&str>,
    origin: &str,
    intent: Intent,
    query: &str,
    verb: Option<&str>,
    segment_ids: &[i64],
    scope: RequestScope,
) -> Result<Request> {
    let meeting = match meeting_id {
        Some(id) => inner.db.get_meeting(id)?,
        None => None,
    };
    let s = inner.settings();
    let mut r = Request {
        id: uuid::Uuid::new_v4().to_string(),
        meeting_id: meeting.as_ref().map(|m| m.id.clone()),
        created_at: now_iso(),
        origin: origin.into(),
        intent: intent.as_str().into(),
        query: query.into(),
        context_seconds: matches!(intent, Intent::Search | Intent::Check).then_some(s.agent.live_context_seconds as i64),
        tier: intent.tier().as_str().into(),
        status: "queued".into(),
        started_at: None,
        finished_at: None,
        error: None,
        summary: None,
        answer_md: None,
        tools_used: vec![],
        project_id: scope.project_id(),
    };
    let finish = |r: &mut Request, status: &str, summary: String, answer: String| {
        r.status = status.into();
        r.finished_at = Some(now_iso());
        r.summary = Some(summary);
        r.answer_md = Some(answer);
    };
    match intent {
        // Another process (the app) owns the live session and the running agents: the request
        // stays queued and a `control` job hands it over (see `jobs::run_control`).
        Intent::Cancel | Intent::Stop if inner.db.other_process_running()? => {}
        Intent::Cancel | Intent::Stop => {
            if let Some((summary, answer)) = run_control(inner, intent, meeting_id)? {
                finish(&mut r, "done", summary, answer);
            }
        }
        Intent::Note => {
            let Some(m) = &meeting else { bail!("aucune réunion en cours pour cette note") };
            let is_action = verb.map(|v| crate::text::normalize(v).contains("action")).unwrap_or(false)
                || crate::text::normalize(query).starts_with("action");
            let mut text = query.trim_start_matches([':', ' ']).to_string();
            for p in ["que ", "qu'", "qu’"] {
                if text.to_lowercase().starts_with(p) {
                    text = text[p.len()..].trim_start().to_string();
                    break;
                }
            }
            if let Some(first) = text.chars().next() {
                text = first.to_uppercase().collect::<String>() + &text[first.len_utf8()..];
            }
            if origin == "hotkey" {
                // Aside: the note stays in this private request, never in the meeting's notes or
                // actions (summary, export, MCP).
                let short = crate::text::truncate(&text, 120);
                let summary = if inner.lang() == "en" {
                    format!("🔒 Noted privately: {short}")
                } else {
                    format!("🔒 Noté en aparté : {short}")
                };
                finish(&mut r, "done", summary, text.clone());
            } else {
                inner.add_live_note(&m.id, &text, if origin == "voice" { "voice" } else { "user" }, NOTE_TEXT)?;
                if is_action {
                    inner.db.add_action(&m.id, None, &text, None)?;
                }
                let label =
                    if is_action { inner.tr("✅ Action notée :", "✅ Action noted:") } else { inner.tr("📝 Noté :", "📝 Noted:") };
                finish(&mut r, "done", format!("{label} {}", crate::text::truncate(&text, 120)), text.clone());
            }
        }
        _ => {
            if meeting.as_ref().map(|m| m.confidential).unwrap_or(false) {
                r.status = "refused".into();
                r.error = Some(crate::i18n_messages::localize(inner.lang(), "réunion confidentielle : aucun appel IA"));
                r.summary = Some(inner.tr("Réunion confidentielle : aucune recherche.", "Confidential meeting: no search."));
            } else if s.agent.local_only() {
                // A voice command during a meeting: refused where it shows, instead of being queued.
                r.status = "refused".into();
                r.finished_at = Some(now_iso());
                r.error = Some(crate::i18n_messages::localize(inner.lang(), super::capabilities::LOCAL_ONLY));
                r.summary = Some(inner.tr(
                    "Indisponible avec l'IA locale : elle ne rédige que les comptes rendus.",
                    "Unavailable with the local AI: it only writes summaries.",
                ));
            } else if is_publish_request(query) {
                finish(
                    &mut r,
                    "refused",
                    inner.tr("Je ne publie rien à l'extérieur.", "I never publish anything outside."),
                    inner.tr(
                        "Je ne publie rien à l'extérieur (Slack, Jira, Confluence, GitLab, Datadog…). \
                         Demandez plutôt « rédige un brouillon de … » : vous le publierez vous-même.",
                        "I never publish anything outside (Slack, Jira, Confluence, GitLab, Datadog…). \
                         Ask instead for “a draft of …”: you will publish it yourself.",
                    ),
                );
                r.status = "refused".into();
            }
        }
    }
    inner.db.insert_request(&r)?;
    if !segment_ids.is_empty() {
        inner.db.link_segments_to_request(segment_ids, &r.id)?;
        // L'interface affiche le badge « Demande » sur ces phrases.
        for id in segment_ids {
            if let Some(seg) = inner.db.get_segment(*id)? {
                inner.emit(CoreEvent::Segment(seg));
            }
        }
    }
    inner.emit(CoreEvent::Request(r.clone()));
    // Notifications of an aside: no private text in the banner (shared screen).
    let aside = origin == "hotkey";
    if r.status == "queued" && matches!(intent, Intent::Cancel | Intent::Stop) {
        // Not an AI job: never waits behind `agent.max_parallel` (the search it cancels).
        inner.db.enqueue_job(JobKind::Control, r.meeting_id.as_deref(), &serde_json::json!({ "request_id": r.id }))?;
    } else if r.status == "queued" {
        // The project also in the job: without it, a question whose project was deleted would look
        // like a question about every meeting.
        let payload = match scope {
            RequestScope::Project(p) => serde_json::json!({ "request_id": r.id, "project_id": p }),
            RequestScope::AllMeetings => serde_json::json!({ "request_id": r.id }),
        };
        inner.db.enqueue_job(JobKind::Request, r.meeting_id.as_deref(), &payload)?;
        inner.jobs_notify.notify_one();
        inner.emit(CoreEvent::Notify {
            title: inner.tr("🔎 Je cherche…", "🔎 Searching…"),
            body: if aside { inner.tr("Recherche en aparté.", "Private search.") } else { crate::text::truncate(query, 120) },
            route: None,
        });
    } else if let Some(sum) = &r.summary {
        let body = if aside { inner.tr("Aparté traité dans Sténo.", "Private request handled in Sténo.") } else { sum.clone() };
        inner.emit(CoreEvent::Notify { title: "Sténo".into(), body, route: None });
    }
    Ok(r)
}

/// Runs « annule » (the last active request) or « arrête l'écoute » in this process.
/// Returns the request's summary and answer; `None` for any other intent.
pub(crate) fn run_control(inner: &Inner, intent: Intent, meeting_id: Option<&str>) -> Result<Option<(String, String)>> {
    Ok(Some(match intent {
        Intent::Cancel => match inner.db.last_active_request(meeting_id)? {
            Some(last) => {
                cancel_request(inner, &last.id)?;
                // Aside or confidential meeting: the request's text does not come out.
                let confidential = match last.meeting_id.as_deref() {
                    Some(id) => inner.db.get_meeting(id)?.is_none_or(|m| m.confidential),
                    None => false,
                };
                let cancelled = inner.tr("Demande annulée.", "Request cancelled.");
                let summary = if last.origin == "hotkey" || confidential {
                    cancelled.clone()
                } else {
                    format!("{} {}", inner.tr("Demande annulée :", "Request cancelled:"), crate::text::truncate(&last.query, 80))
                };
                (summary, cancelled)
            }
            None => {
                let none = inner.tr("Aucune demande en cours.", "No request in progress.");
                (none.clone(), none)
            }
        },
        Intent::Stop => match inner.db.live_meeting()? {
            Some(_) => {
                inner.send_live(LiveCmd::StopRequested);
                let answer = if inner.settings().report.auto_summary {
                    inner.tr("Écoute arrêtée. Le compte rendu est en préparation.", "Listening stopped. The summary is being prepared.")
                } else {
                    inner.tr("Écoute arrêtée.", "Listening stopped.")
                };
                (inner.tr("⏹ Écoute arrêtée.", "⏹ Listening stopped."), answer)
            }
            None => {
                let none = inner.tr("Aucune écoute en cours.", "Not listening.");
                (none.clone(), none)
            }
        },
        _ => return Ok(None),
    }))
}

pub(crate) fn cancel_request(inner: &Inner, id: &str) -> Result<()> {
    if let Some(tok) = inner.cancels.lock().unwrap_or_else(|e| e.into_inner()).remove(id) {
        tok.cancel();
    }
    let note = inner.tr("Demande annulée.", "Request cancelled.");
    if inner.db.finish_request(id, "cancelled", Some(&note), None, &[], None)?
        && let Some(r) = inner.db.get_request(id)?
    {
        inner.emit(CoreEvent::Request(r));
    }
    Ok(())
}
