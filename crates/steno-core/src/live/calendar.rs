//! Calendar requests to the sidecar, one at a time.
//!
//! The `calendar` event carries no request id, and the Linux sidecar answers each
//! `calendar_events` command on its own thread: with two requests in flight, the answers can
//! come back in either order and nothing tells which range each one covers (#225). So the next
//! request goes out only once the previous one is answered, or given up after
//! [`CALENDAR_TIMEOUT`](crate::planning::CALENDAR_TIMEOUT). A sidecar that answers after that
//! still answers the next request with the wrong range, but only then.

use super::*;
use crate::planning::CalendarEvent;
use std::collections::VecDeque;

pub(super) type CalendarReply = oneshot::Sender<Result<Vec<CalendarEvent>>>;

/// A calendar request waiting for its turn.
pub(super) struct QueuedCalendarRequest {
    from: Option<String>,
    to: Option<String>,
    reply: CalendarReply,
}

/// The request the sidecar is answering, and those queued behind it.
#[derive(Default)]
pub(super) struct CalendarRequests {
    /// When the request was sent, and its caller.
    sent: Option<(Instant, CalendarReply)>,
    queued: VecDeque<QueuedCalendarRequest>,
}

impl Session {
    pub(super) fn request_calendar(&mut self, from: Option<String>, to: Option<String>, reply: CalendarReply) {
        if self.sidecar.is_none() {
            let _ = reply.send(Err(anyhow!("sidecar absent")));
            return;
        }
        self.calendar.queued.push_back(QueuedCalendarRequest { from, to, reply });
        self.send_next_calendar_request();
    }

    /// Sends the oldest queued request whose caller still waits, unless one is being answered.
    fn send_next_calendar_request(&mut self) {
        if self.calendar.sent.is_some() {
            return;
        }
        while let Some(QueuedCalendarRequest { from, to, reply }) = self.calendar.queued.pop_front() {
            if reply.is_closed() {
                continue;
            }
            if self.send(SidecarCommand::CalendarEvents { from, to }) {
                self.calendar.sent = Some((Instant::now(), reply));
                return;
            }
            let _ = reply.send(Err(anyhow!("sidecar absent")));
        }
    }

    /// `calendar` event: the answer to the request sent last.
    pub(super) fn on_calendar_answer(&mut self, events: Vec<CalendarEvent>) {
        *self.inner.calendar_cache.lock().unwrap_or_else(|e| e.into_inner()) = events.clone();
        if let Some((_, reply)) = self.calendar.sent.take() {
            let _ = reply.send(Ok(events));
        }
        self.send_next_calendar_request();
    }

    /// Gives up the request sent if the sidecar has not answered it in time, so that the
    /// requests queued behind it go out.
    pub(super) fn expire_calendar_request(&mut self, now: Instant) {
        if self.calendar.sent.as_ref().is_some_and(|(at, _)| now.saturating_duration_since(*at) >= crate::planning::CALENDAR_TIMEOUT)
            && let Some((_, reply)) = self.calendar.sent.take()
        {
            tracing::warn!("calendar: the audio sidecar did not answer, request given up");
            let _ = reply.send(Err(anyhow!("calendrier : délai dépassé")));
            self.send_next_calendar_request();
        }
    }

    /// Fails the request sent and those queued (the sidecar stopped).
    pub(super) fn fail_calendar_requests(&mut self, message: &str) {
        let queued = self.calendar.queued.drain(..).map(|q| q.reply);
        for reply in self.calendar.sent.take().map(|(_, r)| r).into_iter().chain(queued) {
            let _ = reply.send(Err(anyhow!(message.to_string())));
        }
    }
}
