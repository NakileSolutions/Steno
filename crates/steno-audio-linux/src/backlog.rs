//! Transcription backlog of one channel: the utterances the VAD thread finished and the ASR
//! thread has not transcribed yet.
//!
//! Parakeet runs on the CPU and both channels share one recognizer. On a slow or busy computer
//! the two channels together can need more time than the meeting lasts: utterances then wait
//! longer and longer. This module keeps that wait visible and bounded:
//! - above `Limits::warn_lag` between the end of an utterance and its transcription, the user is
//!   told (recoverable `asr_failed`, at most once per `Limits::report_every`);
//! - the queued speech never exceeds `Limits::max_queued` (plus the time spent waiting for the
//!   model to load, which is not lag either): the oldest utterances are dropped so
//!   the live transcript (and the wake word) catches up with the meeting, and the user is told
//!   how much speech was skipped;
//! - after `stop`, transcription goes on until the deadline `ChannelPipeline::finish` sets
//!   (the core waits 5 s for `stopped`); what is left then is counted and reported, never
//!   dropped silently.

use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError};

use crate::segmenter::Utterance;
use steno_protocol::{Channel, ErrorCode};

/// Time left to the ASR thread after `stop` to transcribe its backlog. The core waits 5 s for
/// `stopped` before it replaces the sidecar; an utterance being transcribed when the deadline
/// passes still finishes (a decode cannot be interrupted).
pub(crate) const STOP_DRAIN_BUDGET: Duration = Duration::from_secs(4);

pub(crate) struct Limits {
    /// Wait between the end of an utterance and its transcription above which the user is told.
    pub warn_lag: Duration,
    /// Most speech kept waiting for transcription (≈ 7.7 MB of samples per channel for 120 s).
    pub max_queued: Duration,
    /// Shortest interval between two reports to the user (lag or skipped speech).
    pub report_every: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { warn_lag: Duration::from_secs(30), max_queued: Duration::from_secs(120), report_every: Duration::from_secs(300) }
    }
}

/// When the ASR thread must give up its backlog: set once, by `stop`.
#[derive(Default)]
pub(crate) struct StopDeadline(OnceLock<Instant>);

impl StopDeadline {
    pub(crate) fn set(&self, at: Instant) {
        let _ = self.0.set(at);
    }

    fn get(&self) -> Option<Instant> {
        self.0.get().copied()
    }
}

/// Transcribes the utterances of `rx` in order with `transcribe`, until the VAD thread ends,
/// keeping the backlog within `limits` and reporting through `on_error`. `transcribe` returns
/// how long it waited for the model to load: that time (the first download of the model can
/// take minutes) is not counted as lag, and the speech queued meanwhile is not dropped.
pub(crate) fn run(
    (channel, start): (Channel, Instant),
    rx: &Receiver<Utterance>,
    stop: &StopDeadline,
    limits: &Limits,
    on_error: impl Fn(ErrorCode, String, bool),
    mut transcribe: impl FnMut(Utterance) -> Duration,
) {
    let name = channel.as_str();
    let mut queue = Queue::default();
    // Speech skipped and not reported yet, in seconds.
    let mut skipped = 0.0;
    let mut last_report: Option<Instant> = None;
    let mut stop_logged = false;
    // Total time spent waiting for the model.
    let mut waited = Duration::ZERO;
    loop {
        queue.pull(rx);
        if queue.items.is_empty() {
            match rx.recv() {
                Ok(u) => queue.push(u),
                Err(_) => break,
            }
            continue;
        }
        if let Some(deadline) = stop.get() {
            if !stop_logged {
                stop_logged = true;
                crate::log::info(&format!(
                    "channel {name}: stop with {} utterance(s) ({:.1} s of speech) still to transcribe",
                    queue.items.len(),
                    queue.seconds
                ));
            }
            if Instant::now() >= deadline {
                // What the VAD thread still flushes is left too.
                while let Ok(u) = rx.recv() {
                    queue.push(u);
                }
                crate::log::warn(&format!(
                    "channel {name}: stop deadline reached, {} utterance(s) ({:.1} s of speech) not transcribed",
                    queue.items.len(),
                    queue.seconds
                ));
                skipped += queue.seconds;
                break;
            }
        }
        let (count, seconds) = queue.drop_oldest_beyond((limits.max_queued + waited).as_secs_f64());
        if count > 0 {
            crate::log::warn(&format!(
                "channel {name}: transcription too far behind, {count} oldest utterance(s) ({seconds:.1} s of speech) dropped"
            ));
            skipped += seconds;
        }
        let Some(u) = queue.pop() else { continue };
        let now = Instant::now();
        let due = last_report.is_none_or(|t| now.duration_since(t) >= limits.report_every);
        let lag = now.saturating_duration_since(end_instant(start, &u)).saturating_sub(waited);
        if due && skipped > 0.0 {
            on_error(ErrorCode::AsrFailed, skipped_message(skipped), true);
            skipped = 0.0;
            last_report = Some(now);
        } else if due && lag >= limits.warn_lag {
            crate::log::warn(&format!("channel {name}: transcription {:.0} s behind the meeting", lag.as_secs_f64()));
            on_error(
                ErrorCode::AsrFailed,
                format!(
                    "La transcription a {:.0} s de retard : cet ordinateur ne transcrit pas aussi vite que la réunion avance. Les phrases arrivent en retard ; fermer d'autres applications peut aider.",
                    lag.as_secs_f64()
                ),
                true,
            );
            last_report = Some(now);
        }
        waited += transcribe(u);
    }
    // The last word: whatever was skipped and not reported yet, whatever the interval.
    if skipped > 0.0 {
        on_error(ErrorCode::AsrFailed, skipped_message(skipped), true);
    }
}

fn skipped_message(seconds: f64) -> String {
    format!(
        "Transcription incomplète : {:.0} s de parole n'ont pas été transcrits, car cet ordinateur ne transcrit pas assez vite pour suivre la réunion.",
        seconds.max(1.0)
    )
}

/// Monotonic instant at which the utterance ended (`t1` counts from the session's `start`).
fn end_instant(start: Instant, u: &Utterance) -> Instant {
    Duration::try_from_secs_f64(u.t1()).ok().and_then(|d| start.checked_add(d)).unwrap_or(start)
}

/// Utterances waiting for transcription, oldest first, and their total duration.
#[derive(Default)]
struct Queue {
    items: VecDeque<Utterance>,
    seconds: f64,
}

impl Queue {
    fn push(&mut self, u: Utterance) {
        self.seconds += u.duration();
        self.items.push_back(u);
    }

    fn pop(&mut self) -> Option<Utterance> {
        let u = self.items.pop_front()?;
        self.seconds = (self.seconds - u.duration()).max(0.0);
        Some(u)
    }

    /// Moves everything the VAD thread has queued so far into the backlog, without waiting.
    fn pull(&mut self, rx: &Receiver<Utterance>) {
        loop {
            match rx.try_recv() {
                Ok(u) => self.push(u),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return,
            }
        }
    }

    /// Drops the oldest utterances while more than `max` seconds wait (the newest one always
    /// stays). Returns how many were dropped and their duration.
    fn drop_oldest_beyond(&mut self, max: f64) -> (usize, f64) {
        let (mut count, mut seconds) = (0, 0.0);
        while self.seconds > max && self.items.len() > 1 {
            if let Some(u) = self.pop() {
                count += 1;
                seconds += u.duration();
            }
        }
        (count, seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resample::samples;
    use crate::segmenter::{SegmenterConfig, UtteranceSegmenter};
    use crossbeam_channel::unbounded;
    use std::sync::Mutex;

    /// About `seconds` of speech starting `t0` seconds after the session start.
    fn utterance(t0: f64, seconds: f64) -> Utterance {
        let mut s = UtteranceSegmenter::new(SegmenterConfig::default());
        assert!(s.skip(samples(t0 * 16_000.0)).is_none());
        let mut out = vec![];
        for _ in 0..samples(seconds * 16_000.0 / 512.0) {
            out.extend(s.push(&[0.5; 512], 1.0));
        }
        out.extend(s.flush());
        assert_eq!(out.len(), 1);
        out.pop().unwrap()
    }

    type Report = (ErrorCode, String, bool);

    /// Runs the backlog over `utterances` (all already queued, VAD thread ended) and returns
    /// the `t0` of the transcribed ones and the reports.
    fn run_over(
        utterances: Vec<Utterance>,
        start: Instant,
        limits: Limits,
        stop: &StopDeadline,
        mut on_transcribe: impl FnMut(&Utterance),
    ) -> (Vec<f64>, Vec<Report>) {
        let (tx, rx) = unbounded();
        for u in utterances {
            tx.send(u).unwrap();
        }
        drop(tx);
        let reports = Mutex::new(vec![]);
        let mut done = vec![];
        run(
            (Channel::Me, start),
            &rx,
            stop,
            &limits,
            |code, message, recoverable| reports.lock().unwrap().push((code, message, recoverable)),
            |u| {
                on_transcribe(&u);
                done.push(u.t0());
                Duration::ZERO
            },
        );
        (done, reports.into_inner().unwrap())
    }

    fn ago(seconds: u64) -> Instant {
        Instant::now().checked_sub(Duration::from_secs(seconds)).unwrap()
    }

    #[test]
    fn a_transcription_far_behind_the_meeting_is_reported_once() {
        // Speech that ended 85 to 90 s ago is only being transcribed now.
        let utterances = (10..16).map(|t| utterance(f64::from(t), 0.5)).collect();
        let (done, reports) = run_over(utterances, ago(100), Limits::default(), &StopDeadline::default(), |_| {});
        assert_eq!(done.len(), 6, "nothing is dropped below the queue limit");
        assert_eq!(reports.len(), 1, "{reports:?}");
        let (code, message, recoverable) = &reports[0];
        assert_eq!((*code, *recoverable), (ErrorCode::AsrFailed, true));
        assert!(message.starts_with("La transcription a "), "{message}");
        assert!(message.contains(" s de retard"), "{message}");
    }

    #[test]
    fn a_transcription_that_keeps_up_reports_nothing() {
        let utterances = (0..4).map(|t| utterance(f64::from(t), 0.5)).collect();
        let stop = StopDeadline::default();
        stop.set(Instant::now() + Duration::from_secs(60));
        let (done, reports) = run_over(utterances, Instant::now(), Limits::default(), &stop, |_| {});
        assert_eq!(done.len(), 4);
        assert!(reports.is_empty(), "{reports:?}");
    }

    #[test]
    fn a_full_queue_drops_its_oldest_speech_and_says_how_much() {
        let utterances = (0..5).map(|t| utterance(f64::from(2 * t), 1.0)).collect();
        let limits = Limits { max_queued: Duration::from_millis(2_500), ..Limits::default() };
        let (done, reports) = run_over(utterances, Instant::now(), limits, &StopDeadline::default(), |_| {});
        assert_eq!(done.len(), 2, "{done:?}");
        assert!(done[0] > 5.0 && done[1] > 7.0, "the newest speech is kept: {done:?}");
        assert_eq!(reports.len(), 1, "{reports:?}");
        let (code, message, recoverable) = &reports[0];
        assert_eq!((*code, *recoverable), (ErrorCode::AsrFailed, true));
        assert!(message.starts_with("Transcription incomplète : 3 s de parole n'ont pas été transcrits"), "{message}");
    }

    #[test]
    fn skipped_speech_and_lag_share_one_report_per_interval() {
        let utterances = (0..5).map(|t| utterance(f64::from(2 * t), 1.0)).collect();
        let limits = Limits { max_queued: Duration::from_millis(2_500), ..Limits::default() };
        let (done, reports) = run_over(utterances, ago(100), limits, &StopDeadline::default(), |_| {});
        assert_eq!(done.len(), 2);
        assert_eq!(reports.len(), 1, "the lag warning waits for the next interval: {reports:?}");
        assert!(reports[0].1.contains("n'ont pas été transcrits"), "{reports:?}");
    }

    #[test]
    fn what_is_left_at_the_stop_deadline_is_reported_not_dropped_silently() {
        let utterances = (0..5).map(|t| utterance(f64::from(2 * t), 1.0)).collect();
        let stop = StopDeadline::default();
        // `stop` arrives (and its deadline passes) while the first utterance is transcribed.
        let (done, reports) = run_over(utterances, Instant::now(), Limits::default(), &stop, |_| stop.set(Instant::now()));
        assert_eq!(done.len(), 1, "{done:?}");
        assert_eq!(reports.len(), 1, "{reports:?}");
        let (code, message, recoverable) = &reports[0];
        assert_eq!((*code, *recoverable), (ErrorCode::AsrFailed, true));
        assert!(message.starts_with("Transcription incomplète : 4 s de parole n'ont pas été transcrits"), "{message}");
    }

    #[test]
    fn time_spent_waiting_for_the_model_is_neither_lag_nor_dropped() {
        // The first utterance, just said, waits 100 s for the model's first download; four
        // utterances said 90 s ago or more (as if during that wait) queue up meanwhile: they are
        // all transcribed, without any report.
        let (tx, rx) = unbounded();
        tx.send(utterance(98.0, 1.0)).unwrap();
        let mut tx = Some(tx);
        let reports = Mutex::new(vec![]);
        let mut done = vec![];
        let limits = Limits { max_queued: Duration::from_millis(2_500), ..Limits::default() };
        run(
            (Channel::Me, ago(100)),
            &rx,
            &StopDeadline::default(),
            &limits,
            |code, message, recoverable| reports.lock().unwrap().push((code, message, recoverable)),
            |u| {
                done.push(u.t0());
                match tx.take() {
                    Some(tx) => {
                        for t in 1..5 {
                            tx.send(utterance(f64::from(2 * t), 1.0)).unwrap();
                        }
                        Duration::from_secs(100)
                    }
                    None => Duration::ZERO,
                }
            },
        );
        assert_eq!(done.len(), 5, "{done:?}");
        assert!(reports.into_inner().unwrap().is_empty());
    }

    #[test]
    fn before_its_deadline_stop_transcribes_the_whole_backlog() {
        let utterances = (0..5).map(|t| utterance(f64::from(2 * t), 1.0)).collect();
        let stop = StopDeadline::default();
        let (done, reports) =
            run_over(utterances, Instant::now(), Limits::default(), &stop, |_| stop.set(Instant::now() + Duration::from_secs(60)));
        assert_eq!(done.len(), 5);
        assert!(reports.is_empty(), "{reports:?}");
    }
}
