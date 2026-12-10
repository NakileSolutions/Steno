//! What an agent run reads, and how it is stopped when a meeting or a project it depends on is
//! withdrawn (made confidential, deleted, moved).
//!
//! A run registers its scope **before** checking it against the database one last time. A change
//! is committed **before** it looks for the runs to stop. So a change either stops the run, or is
//! seen by that check.

use super::Inner;
use crate::db::Withdrawn;
use crate::events::CoreEvent;
use anyhow::Result;
use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

/// What an agent run reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RunScope {
    /// Meeting the run belongs to.
    pub meeting: Option<String>,
    /// Project whose settings, context or meetings the run reads.
    pub project: Option<i64>,
    /// Source revision of `project` its prompt was built from, when the prompt holds what any of
    /// the project's meetings may have contributed (status, decisions, carried actions).
    pub project_rev: Option<i64>,
    /// Other meetings quoted in the prompt, when they are known one by one.
    pub sources: Vec<String>,
    /// A run of the local AI that never leaves the computer (D-001): a confidential meeting or
    /// project may be read by it, and becoming confidential does not withdraw it.
    pub local: bool,
}

impl RunScope {
    fn touched_by(&self, w: &Withdrawn) -> bool {
        let gone = |id: &String| (!self.local && w.confidential.contains(id)) || w.deleted.contains(id);
        let reads = |id: &String| self.meeting.as_ref() == Some(id) || self.sources.contains(id);
        self.meeting.iter().chain(&self.sources).any(gone)
            || self.project.is_some_and(|p| {
                w.projects.contains(&p)
                    || (self.project_rev.is_some() && w.members.contains(&p))
                    || w.moved.iter().any(|(id, from)| *from == p && reads(id))
            })
    }
}

#[derive(Debug)]
struct ActiveRun {
    scope: RunScope,
    cancel: CancellationToken,
    withdrawn: bool,
}

/// Agent runs in flight, with what each one reads.
#[derive(Debug, Default)]
pub(crate) struct ActiveRuns {
    next: u64,
    runs: HashMap<u64, ActiveRun>,
}

/// Registration of a run in flight, removed when it is dropped.
#[must_use = "dropping it unregisters the run, which nothing can stop any more"]
#[derive(Debug)]
pub(crate) struct RunGuard<'a> {
    runs: &'a Mutex<ActiveRuns>,
    id: u64,
}

impl RunGuard<'_> {
    /// Something the run reads was withdrawn since it was registered.
    pub(crate) fn withdrawn(&self) -> bool {
        self.runs.lock().unwrap_or_else(|e| e.into_inner()).runs.get(&self.id).is_some_and(|r| r.withdrawn)
    }
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        self.runs.lock().unwrap_or_else(|e| e.into_inner()).runs.remove(&self.id);
    }
}

/// Cancellation token of a request being answered, removed when it is dropped.
#[must_use = "dropping it makes the request impossible to cancel"]
pub(crate) struct RequestToken<'a> {
    inner: &'a Inner,
    id: String,
    pub(crate) cancel: CancellationToken,
}

impl Drop for RequestToken<'_> {
    fn drop(&mut self) {
        self.inner.cancels.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.id);
    }
}

/// What a run that reads sources was given to work with.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct RunOrigin {
    /// Project of its meeting.
    pub project: Option<i64>,
    /// Agent the text went to, and its model: some agents reach several vendors, which the model
    /// chooses (`None`: the agent's default).
    pub agent: String,
    pub model: Option<String>,
    /// Readable repositories (paths) and connectors.
    pub repos: Vec<String>,
    pub connectors: Vec<String>,
}

impl RunOrigin {
    /// The text goes where it went `before`.
    pub(crate) fn same_agent(&self, before: &RunOrigin) -> bool {
        self.agent == before.agent && self.model == before.model
    }

    /// `self` goes where `before` went and reads nothing that `before` did not.
    pub(crate) fn within(&self, before: &RunOrigin) -> bool {
        self.same_agent(before)
            && self.repos.iter().all(|r| before.repos.contains(r))
            && self.connectors.iter().all(|c| before.connectors.contains(c))
    }
}

/// What a run reads changed while it was prepared or running: its answer is dropped. Handled like
/// a cancellation; a background job starts again only with what it already had (`origin`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SourcesChanged {
    pub origin: Option<Box<RunOrigin>>,
}

impl SourcesChanged {
    /// The withdrawal behind `err`, if any.
    pub(crate) fn find(err: &anyhow::Error) -> Option<&SourcesChanged> {
        err.chain().find_map(|cause| cause.downcast_ref::<SourcesChanged>())
    }

    /// Adds what the run was given to an error that comes from a withdrawal.
    pub(crate) fn with_origin(err: anyhow::Error, origin: RunOrigin) -> anyhow::Error {
        if SourcesChanged::find(&err).is_some() { SourcesChanged { origin: Some(Box::new(origin)) }.into() } else { err }
    }
}

impl fmt::Display for SourcesChanged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("les réunions utilisées ont changé entre-temps")
    }
}

impl std::error::Error for SourcesChanged {}

impl Inner {
    /// Registers a run; `cancel` stops it. See the module documentation for the order to follow.
    pub(crate) fn register_run(&self, scope: RunScope, cancel: CancellationToken) -> RunGuard<'_> {
        let mut active = self.runs.lock().unwrap_or_else(|e| e.into_inner());
        let id = active.next;
        active.next += 1;
        active.runs.insert(id, ActiveRun { scope, cancel, withdrawn: false });
        RunGuard { runs: &self.runs, id }
    }

    pub(crate) fn register_request(&self, id: &str) -> RequestToken<'_> {
        let cancel = CancellationToken::new();
        self.cancels.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), cancel.clone());
        RequestToken { inner: self, id: id.to_string(), cancel }
    }

    /// After a change that withdrew meetings or projects was committed: stops the runs that read
    /// them, tells the app about the requests it cancelled, and removes the automatic exports of
    /// the meetings made confidential or deleted.
    pub(crate) fn settle(&self, w: &Withdrawn) {
        for run in self.runs.lock().unwrap_or_else(|e| e.into_inner()).runs.values_mut() {
            if run.scope.touched_by(w) {
                run.withdrawn = true;
                run.cancel.cancel();
            }
        }
        for id in &w.requests {
            let token = self.cancels.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
            if let Some(token) = token {
                token.cancel();
            }
            if let Err(e) = self.announce_cancelled(id) {
                tracing::warn!("request {id} cancelled, but not announced: {e:#}");
            }
        }
        // Their kept audio goes (D-004): the rows went with the change.
        for id in w.confidential.iter().chain(&w.deleted) {
            crate::meeting_audio::remove_files(id);
        }
        for id in &w.confidential {
            self.set_live_state_of(id, |m| m.confidential = true);
            self.set_live_state(|s| {
                if s.meeting.as_ref().is_some_and(|m| m.id == *id) {
                    s.keep_audio = false;
                }
            });
            // Its summary was cancelled: with a 0-day retention, its recording goes now.
            if let Err(e) = crate::maintenance::release_audio_if_done(self, id) {
                tracing::warn!("cannot tell whether the audio of meeting {id} may be deleted: {e:#}");
            }
        }
        self.remove_auto_exports(w.confidential.iter().chain(&w.deleted));
    }

    fn announce_cancelled(&self, request_id: &str) -> Result<()> {
        self.db.set_cancelled_summary(request_id, &self.tr("Demande annulée.", "Request cancelled."))?;
        if let Some(r) = self.db.get_request(request_id)? {
            self.emit(CoreEvent::Request(r));
        }
        Ok(())
    }

    /// Stops every run and request in flight (all data is being deleted).
    pub(crate) fn stop_all_runs(&self) {
        for run in self.runs.lock().unwrap_or_else(|e| e.into_inner()).runs.values_mut() {
            run.withdrawn = true;
            run.cancel.cancel();
        }
        for (_, token) in self.cancels.lock().unwrap_or_else(|e| e.into_inner()).drain() {
            token.cancel();
        }
    }
}

/// Lets a test act at a point of a run that nothing can interleave with, as another process could.
#[cfg(test)]
pub(crate) mod pause {
    use std::cell::RefCell;

    type Action = Box<dyn FnOnce()>;

    thread_local! {
        static NEXT: RefCell<Option<(&'static str, Action)>> = const { RefCell::new(None) };
    }

    /// Runs `action` the next time this thread reaches `point`.
    pub(crate) fn at(point: &'static str, action: impl FnOnce() + 'static) {
        NEXT.with(|n| *n.borrow_mut() = Some((point, Box::new(action))));
    }

    pub(crate) fn reached(point: &str) {
        let action = NEXT.with(|n| n.borrow_mut().take_if(|(p, _)| *p == point));
        if let Some((_, action)) = action {
            action();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn withdrawn(f: impl FnOnce(&mut Withdrawn)) -> Withdrawn {
        let mut w = Withdrawn::default();
        f(&mut w);
        w
    }

    #[test]
    fn a_run_is_touched_only_by_what_it_reads() {
        let summary = RunScope { meeting: Some("m1".into()), project: Some(1), project_rev: Some(4), ..Default::default() };
        let correlation = RunScope { meeting: Some("m1".into()), project: Some(1), ..Default::default() };
        let check = RunScope { project: Some(1), sources: vec!["m1".into()], ..Default::default() };
        let history = RunScope { sources: vec!["m1".into()], ..Default::default() };
        let all = [&summary, &correlation, &check, &history];
        let touched = |w: &Withdrawn| all.map(|s| s.touched_by(w));

        assert_eq!(touched(&withdrawn(|w| w.confidential.push("m1".into()))), [true; 4]);
        assert_eq!(touched(&withdrawn(|w| w.deleted.push("m1".into()))), [true; 4]);
        assert_eq!(touched(&withdrawn(|w| w.projects.push(1))), [true, true, true, false]);
        assert_eq!(touched(&withdrawn(|w| w.moved.push(("m1".into(), 1)))), [true, true, true, false]);
        // Another meeting of the project: only the run that holds what any of them contributed.
        assert_eq!(
            touched(&withdrawn(|w| {
                w.confidential.push("m2".into());
                w.members.push(1);
            })),
            [true, false, false, false]
        );
        assert_eq!(
            touched(&withdrawn(|w| {
                w.projects.push(2);
                w.moved.push(("m1".into(), 2));
            })),
            [false; 4]
        );
    }

    #[test]
    fn registrations_end_with_their_guards() {
        let core = crate::core::Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let inner = &core.inner;
        let count = || inner.runs.lock().unwrap().runs.len();
        let (a, b) = (CancellationToken::new(), CancellationToken::new());
        let first = inner.register_run(RunScope { project: Some(1), ..Default::default() }, a.clone());
        let second = inner.register_run(RunScope { project: Some(2), ..Default::default() }, b.clone());
        inner.settle(&withdrawn(|w| w.projects.push(1)));
        assert!(a.is_cancelled() && first.withdrawn());
        assert!(!b.is_cancelled() && !second.withdrawn());
        drop(first);
        assert_eq!(count(), 1);
        drop(second);
        assert_eq!(count(), 0);

        let token = inner.register_request("r1");
        assert!(inner.cancels.lock().unwrap().contains_key("r1"));
        drop(token);
        assert!(inner.cancels.lock().unwrap().is_empty());
    }
}
