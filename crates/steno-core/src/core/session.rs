//! Live session control: start, stop, pause, aside and meeting preparation.

use super::{Core, Inner};
use crate::events::LiveState;
use crate::live::LiveCmd;
use crate::model::*;
use crate::now_iso;
use anyhow::{Context, Result, bail};
use tokio_util::sync::CancellationToken;

/// Runtime key holding the last stopped meeting, the only one that may be resumed.
pub(crate) const RESUMABLE: &str = "resumable_meeting";
/// How long after its end a stopped meeting may be resumed.
const RESUME_WINDOW: jiff::SignedDuration = jiff::SignedDuration::from_mins(15);

impl Inner {
    /// Forgets the tokens of meetings deleted or ended more than [`RESUME_WINDOW`] ago: nothing
    /// can cancel them any more. A job holding one keeps its clone, which is never cancelled.
    /// `keep`, the meeting being asked for, is left to the caller; a meeting still live, or one
    /// that cannot be read, keeps its token.
    fn sweep_post_meeting_work(&self, keep: &str) {
        let ids: Vec<String> =
            self.post_meeting.lock().unwrap_or_else(|e| e.into_inner()).keys().filter(|id| *id != keep).cloned().collect();
        let now = jiff::Timestamp::now();
        let expired: Vec<String> = ids
            .into_iter()
            .filter(|id| match self.past_resume_window(id, now) {
                Ok(past) => past,
                Err(e) => {
                    tracing::warn!("post-meeting token of meeting {id} kept: {e:#}");
                    false
                }
            })
            .collect();
        if !expired.is_empty() {
            let mut tokens = self.post_meeting.lock().unwrap_or_else(|e| e.into_inner());
            for id in &expired {
                tokens.remove(id);
            }
        }
    }

    /// The meeting is gone, or ended more than [`RESUME_WINDOW`] before `now`.
    fn past_resume_window(&self, meeting_id: &str, now: jiff::Timestamp) -> Result<bool> {
        let Some(m) = self.db.get_meeting(meeting_id)? else {
            return Ok(true);
        };
        Ok(m.ended_at
            .as_deref()
            .and_then(steno_protocol::parse_rfc3339)
            .and_then(|end| end.timestamp().checked_add(RESUME_WINDOW).ok())
            .is_some_and(|until| until <= now))
    }

    /// Meetings that still hold a post-meeting token.
    #[cfg(test)]
    pub(crate) fn post_meeting_tokens(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.post_meeting.lock().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Until when `m` may be resumed: the last stopped meeting, while no other one has started and
    /// for 15 minutes after its end. `None` when it may not.
    pub(crate) fn resumable_until(&self, m: &Meeting) -> Result<Option<String>> {
        if !matches!(m.status.as_str(), "ended" | "processing" | "done" | "error")
            || self.db.get_runtime(RESUMABLE)?.is_none_or(|(id, _)| id != m.id)
            || self.db.live_meeting()?.is_some()
        {
            return Ok(None);
        }
        let until = m
            .ended_at
            .as_deref()
            .and_then(steno_protocol::parse_rfc3339)
            .and_then(|end| end.timestamp().checked_add(RESUME_WINDOW).ok())
            .filter(|until| *until > jiff::Timestamp::now());
        Ok(until.map(|t| t.to_string()))
    }

    /// The token of what follows the end of a meeting (transcription again, diarization, summary,
    /// correlation): cancelled when the meeting is resumed, after which none of it is kept.
    /// Also drops the tokens of the other meetings that can no longer be resumed.
    pub(crate) fn post_meeting_work(&self, meeting_id: &str) -> CancellationToken {
        self.sweep_post_meeting_work(meeting_id);
        self.post_meeting.lock().unwrap_or_else(|e| e.into_inner()).entry(meeting_id.to_string()).or_default().clone()
    }

    /// The meeting is listened to again: drops its queued processing and stops what runs.
    pub(crate) fn supersede_post_meeting_work(&self, meeting_id: &str) -> Result<()> {
        // What runs is stopped first, so a failed deletion of the queued jobs still stops it
        // (and those jobs do nothing while the meeting is live).
        if let Some(token) = self.post_meeting.lock().unwrap_or_else(|e| e.into_inner()).remove(meeting_id) {
            token.cancel();
        }
        self.summary_holds.lock().unwrap_or_else(|e| e.into_inner()).remove(meeting_id);
        self.db.delete_post_meeting_jobs(meeting_id)
    }
}

impl Core {
    /// Listens to the last stopped meeting again, on the user's request.
    pub async fn resume_stopped_meeting(&self, id: &str) -> Result<Meeting> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if !self.inner.send_live(LiveCmd::Resume { meeting_id: id.into(), reply: tx }) {
            bail!("la session en direct n'est pas démarrée");
        }
        rx.await.context("session en direct arrêtée")?
    }

    pub fn live_state(&self) -> LiveState {
        let mut s = self.inner.live_state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        s.pending_requests = self.inner.db.count_active_requests().unwrap_or(0);
        if let Some(m) = &s.meeting
            && let Ok(Some(fresh)) = self.inner.db.get_meeting(&m.id)
        {
            s.meeting = Some(fresh);
        }
        self.inner.localized_live(s)
    }

    /// The live session takes commands (start, stop…): `start_background` has started it.
    pub fn live_session_started(&self) -> bool {
        self.inner.live.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// Démarre une réunion manuellement.
    pub async fn start_meeting(&self, title: Option<String>) -> Result<Meeting> {
        self.start_meeting_with(title, false).await
    }

    /// `in_person` : réunion en présentiel, sans app de visio (micro du Mac seul).
    pub async fn start_meeting_with(&self, title: Option<String>, in_person: bool) -> Result<Meeting> {
        self.start_live(title, in_person, None).await
    }

    pub(super) async fn start_live(&self, title: Option<String>, in_person: bool, project_id: Option<i64>) -> Result<Meeting> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if !self.inner.send_live(LiveCmd::Start { title, in_person, project_id, reply: tx }) {
            bail!("la session en direct n'est pas démarrée");
        }
        rx.await.context("session en direct arrêtée")?
    }

    // ------------------------------------------------------------------ préparation

    /// Réunions prévues et événements du calendrier des `days` prochains jours.
    pub async fn upcoming(&self, days: i64) -> Result<crate::planning::Upcoming> {
        crate::planning::upcoming(&self.inner, days).await
    }

    pub fn plan_meeting(&self, title: &str, scheduled_at: &str, event_id: Option<&str>) -> Result<Meeting> {
        crate::planning::plan_meeting(&self.inner, title, scheduled_at, event_id)
    }

    /// Démarre l'écoute d'une réunion prévue, même en avance sur l'heure prévue.
    pub async fn start_planned(&self, id: &str, in_person: bool) -> Result<Meeting> {
        let m = self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        if m.status != "planned" {
            bail!("cette réunion n'est pas une réunion prévue");
        }
        // L'heure prévue devient maintenant : la réunion est reprise au démarrage.
        self.inner.db.with(|c| c.execute("UPDATE meetings SET started_at=?2 WHERE id=?1", rusqlite::params![id, now_iso()]))?;
        let started = self.start_meeting_with(None, in_person).await?;
        if started.id != id {
            bail!("une autre réunion a été démarrée ({})", started.id);
        }
        Ok(started)
    }

    pub fn participants(&self, id: &str) -> Result<Vec<crate::planning::Participant>> {
        self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        self.inner.db.participants(id)
    }

    pub fn set_participants(&self, id: &str, list: &[crate::planning::Participant]) -> Result<Vec<crate::planning::Participant>> {
        self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        self.inner.db.set_participants(id, list)?;
        crate::report::context_touched(&self.inner, id)?;
        self.inner.db.participants(id)
    }

    pub async fn prepare_questions(&self, id: &str) -> Result<Vec<String>> {
        self.inner.require_agent_features()?;
        crate::planning::prepare_questions(&self.inner, id).await
    }

    pub async fn prepare_apply(&self, id: &str, answers: &[crate::planning::PrepAnswer]) -> Result<crate::context::MeetingContext> {
        self.inner.require_agent_features()?;
        crate::planning::prepare_apply(&self.inner, id, answers).await?;
        self.meeting_context(id)
    }

    pub async fn stop_meeting(&self) -> Result<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if !self.inner.send_live(LiveCmd::Stop { reply: tx }) {
            bail!("la session en direct n'est pas démarrée");
        }
        rx.await.context("session en direct arrêtée")?
    }

    /// The meeting whose stop window is to be shown, once: `None` when the user did not just stop
    /// one, or it is gone or confidential by now.
    pub fn take_stop_prompt(&self) -> Result<Option<String>> {
        let Some(id) = self.inner.stop_prompt.lock().unwrap_or_else(|e| e.into_inner()).take() else { return Ok(None) };
        Ok(self.inner.db.get_meeting(&id)?.filter(|m| !m.confidential && m.status != "live").map(|m| m.id))
    }

    /// Aside on or off. No effect outside a meeting, and a meeting always starts out of aside.
    pub fn set_aside(&self, on: bool) {
        self.inner.send_live(LiveCmd::Aside(on));
    }

    /// Flips the aside from the live session's own state (`steno-app --aside`); no effect outside
    /// a meeting.
    pub fn toggle_aside(&self) {
        self.inner.send_live(LiveCmd::ToggleAside);
    }

    /// Met l'écoute en pause (rien n'est transcrit, la réunion continue) ou la reprend.
    pub fn pause_meeting(&self, on: bool) -> Result<()> {
        if self.live_state().meeting.is_none() {
            bail!("aucune écoute en cours");
        }
        self.inner.send_live(LiveCmd::Pause(on));
        Ok(())
    }

    /// Coupe ou rétablit le micro dans Sténo (indépendant du micro de l'app de visio).
    pub fn set_mic_muted(&self, on: bool) {
        self.inner.send_live(LiveCmd::Mute(on));
    }

    pub fn set_live_confidential(&self, on: bool) -> Result<()> {
        if let Some(m) = self.inner.db.live_meeting()? {
            self.set_confidential(&m.id, on)?;
        } else {
            self.inner.send_live(LiveCmd::NextConfidential(on));
        }
        Ok(())
    }

    /// Micros et sorties disponibles (dernière liste reçue du sidecar).
    pub fn audio_devices(&self) -> crate::sidecar::AudioDevices {
        self.inner.audio_devices.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Records the microphone for `seconds`, clamped to the bounds every sidecar applies
    /// ([`steno_protocol::WAKE_TEST_SECONDS`]), and returns what was heard. Gives up 30 s after
    /// the recording should have ended.
    ///
    /// # Errors
    ///
    /// Fails without a live session, when the sidecar reports an error, or when nothing comes
    /// back in time.
    pub async fn wake_test_record(&self, seconds: u32) -> Result<String> {
        let seconds = wake_test_seconds(seconds);
        let (tx, rx) = tokio::sync::oneshot::channel();
        if !self.inner.send_live(LiveCmd::WakeTest { seconds, reply: tx }) {
            bail!("la capture audio n'est pas disponible");
        }
        let Ok(reply) = tokio::time::timeout(std::time::Duration::from_secs(u64::from(seconds) + 30), rx).await else {
            bail!("le micro n'a rien renvoyé à temps");
        };
        reply.context("session en direct arrêtée")?
    }
}

/// Recording length actually asked of the sidecar: both sidecars clamp to the same bounds, so
/// asking for more would only lengthen the wait.
fn wake_test_seconds(requested: u32) -> u32 {
    let (min, max) = steno_protocol::WAKE_TEST_SECONDS;
    requested.clamp(min, max)
}

#[cfg(test)]
mod tests {
    use super::wake_test_seconds;

    #[test]
    fn wake_test_length_within_the_sidecar_bounds() {
        let (min, max) = steno_protocol::WAKE_TEST_SECONDS;
        assert_eq!(wake_test_seconds(0), min);
        assert_eq!(wake_test_seconds(8), 8);
        assert_eq!(wake_test_seconds(45), max);
        assert_eq!(wake_test_seconds(u32::MAX), max);
    }
}
