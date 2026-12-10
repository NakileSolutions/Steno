//! Façade du cœur : état partagé (`Inner`) et API utilisée par l'app et la CLI.

mod agent_run;
mod bulk;
mod capabilities;
mod extracts;
#[cfg(test)]
mod extracts_tests;
mod meetings;
#[cfg(test)]
mod notepad_tests;
#[cfg(test)]
mod privacy_tests;
mod projects;
mod requests;
mod run_scope;
mod session;
pub(crate) use session::RESUMABLE;
mod share;
mod share_selection;
mod system;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use agent_run::AgentCall;
pub use bulk::{BulkOutcome, MAX_BULK_IDS, SkipReason, Skipped};
pub(crate) use bulk::{checked_meeting_ids, checked_project_ids};
pub(crate) use capabilities::LOCAL_ONLY;
pub use capabilities::{AgentCapabilities, LocalOnly};
pub use extracts::{EXTRACT_FORMATS, MARK_AFTER_S, MARK_BEFORE_S};
pub(crate) use projects::{MAX_NAME_CHARS as MAX_PROJECT_NAME_CHARS, join_series_project};
pub(crate) use requests::{create_request, run_control};
#[cfg(test)]
pub(crate) use run_scope::pause;
pub(crate) use run_scope::{RunOrigin, RunScope, SourcesChanged};
pub(crate) use share_selection::{checked_archive_meeting_ids, checked_archive_project_ids};

use crate::agents::{self, AgentAdapter};
use crate::db::{Db, Drainer};
use crate::events::{CoreEvent, LiveState};
use crate::live::{LiveCmd, LiveHandle, SidecarSpec};
use crate::model::*;
use crate::prompts::Sources;
use crate::settings::Settings;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;
use tokio::sync::{Notify, broadcast};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// Options de construction du cœur.
#[derive(Debug, Clone, Default)]
pub struct CoreOptions {
    /// Exécutable qui répond à `policy-hook` (l'app ou la CLI elle-même).
    pub hook_exe: Option<PathBuf>,
    /// Sidecar audio à lancer (absent : pas de capture, demandes texte uniquement).
    pub sidecar: Option<SidecarSpec>,
}

/// `runtime` key changed on every settings save (see `Inner::reload_settings_if_changed`).
const SETTINGS_REV: &str = "settings_rev";

/// Longest wait, once the jobs still running at the shutdown deadline are told to stop, for
/// their tasks to drop them.
const STOP_JOBS_GRACE: Duration = Duration::from_millis(200);

/// État partagé entre l'app, la file de tâches et la session en direct.
pub(crate) struct Inner {
    pub db: Db,
    pub(super) events: broadcast::Sender<CoreEvent>,
    pub(super) settings: RwLock<Settings>,
    /// Revision of the saved settings this process last loaded or wrote (`settings_rev` in
    /// `runtime`): another process (the CLI) changing it means the settings must be reloaded.
    pub(super) settings_rev: Mutex<Option<String>>,
    pub hook_exe: Option<PathBuf>,
    pub jobs_notify: Notify,
    /// True while this process owns the heartbeat (`Db::beat_heartbeat`): only the owner
    /// claims jobs, so a second core next to the app leaves the queue to it.
    pub(crate) owns_heartbeat: AtomicBool,
    /// Set by the first drain of the queue (CLI), held as long as this core lives: its claimed
    /// jobs are left to it.
    pub(crate) drainer: OnceLock<Drainer>,
    /// Cancellation tokens of the requests being answered.
    pub cancels: Mutex<HashMap<String, CancellationToken>>,
    /// Agent runs in flight (see `run_scope`).
    pub(super) runs: Mutex<run_scope::ActiveRuns>,
    /// Meetings whose immediate automatic summary waits for the user to be done with the window
    /// shown after the stop: meeting id and the UTC time it starts anyway.
    pub(crate) summary_holds: Mutex<HashMap<String, String>>,
    /// Per meeting, cancelled when it is resumed: see [`Inner::post_meeting_work`].
    post_meeting: Mutex<HashMap<String, CancellationToken>>,
    /// Meeting whose stop window the interface has yet to show (`take_stop_prompt`).
    pub(crate) stop_prompt: Mutex<Option<String>>,
    /// État des mises à jour (voir `updates`).
    pub update: Mutex<crate::updates::UpdateStatus>,
    /// Derniers événements du calendrier reçus du sidecar.
    pub calendar_cache: Mutex<Vec<crate::planning::CalendarEvent>>,
    /// Download of the local model in progress or last ended, and how to stop it.
    pub(crate) local_download: Mutex<Option<(crate::local_model::Download, CancellationToken)>>,
    /// Recording import in progress or last ended, and how to cancel it (`recording_import`).
    pub(crate) recording_import: Mutex<Option<(crate::recording_import::RecordingImport, CancellationToken)>>,
    /// Held while a backup is written. It reads on its own connection, so "Delete everything"
    /// takes it too: a copy still being made would keep the deleted data, and keep its vacuum
    /// from emptying the write-ahead log.
    pub(crate) backups: Mutex<()>,
    pub(super) meeting_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub live_state: Mutex<LiveState>,
    pub live: Mutex<Option<LiveHandle>>,
    /// Dernière liste de périphériques reçue du sidecar.
    pub audio_devices: Mutex<crate::sidecar::AudioDevices>,
    pub sidecar_spec: Option<SidecarSpec>,
    pub shutdown: CancellationToken,
    /// Cancelled by `Core::shutdown_and_wait` when jobs are still running at its deadline: their
    /// tasks drop what they were doing, so an agent run kills its process group instead of
    /// outliving Sténo, and the job stays `running` for the next start (`recover_jobs`).
    pub(crate) stop_jobs: CancellationToken,
    /// Owner of the background loops and of the job tasks, awaited by `Core::shutdown_and_wait`.
    pub(crate) tasks: TaskTracker,
}

impl Inner {
    pub(crate) fn emit(&self, e: CoreEvent) {
        let e = match e {
            CoreEvent::Request(r) => CoreEvent::Request(self.localized_request(r)),
            e => e,
        };
        let _ = self.events.send(e);
    }

    pub(crate) fn settings(&self) -> Settings {
        self.settings.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Removes the automatic exports (`<auto_export_dir>/<id>.md`, or the note-vault files) of
    /// meetings made confidential or deleted, when an export folder is set.
    pub(crate) fn remove_auto_exports<'a>(&self, ids: impl IntoIterator<Item = &'a String>) {
        let Some(dir) = self.settings().privacy.auto_export_dir.filter(|d| !d.trim().is_empty()) else { return };
        for id in ids {
            crate::export::remove_auto_export(std::path::Path::new(&dir), id);
        }
    }

    /// Queues the automatic export again of meetings whose note-vault file shows what just changed
    /// (title, project): the file is rewritten under its new name and the old one removed, so a
    /// rename leaves no orphan file. Only in the note-vault format (the plain file's name and
    /// content do not change), and only for meetings with a summary that are not confidential.
    pub(crate) fn refresh_auto_exports(&self, ids: &[String]) {
        if !self.settings().privacy.auto_export_vault {
            return;
        }
        self.queue_auto_exports(ids);
    }

    /// Queues the automatic export of the meetings with a summary, not confidential, when an
    /// export folder is set and none is pending for them. Failures are logged: what asked for it
    /// is done.
    pub(crate) fn queue_auto_exports(&self, ids: &[String]) {
        if !self.settings().privacy.auto_export_dir.is_some_and(|d| !d.trim().is_empty()) {
            return;
        }
        let queue = |id: &str| -> Result<bool> {
            if !self.db.get_meeting(id)?.is_some_and(|m| !m.confidential)
                || self.db.get_report(id)?.is_none()
                || self.db.has_job(JobKind::Export, id, &["pending"])?
            {
                return Ok(false);
            }
            self.db.enqueue_job(JobKind::Export, Some(id), &serde_json::json!({}))?;
            Ok(true)
        };
        let mut queued = false;
        for id in ids {
            match queue(id) {
                Ok(q) => queued |= q,
                Err(e) => tracing::warn!("automatic export of meeting {id} not queued: {e:#}"),
            }
        }
        if queued {
            self.jobs_notify.notify_one();
        }
    }

    fn apply_settings(&self, s: Settings) {
        *self.settings.write().unwrap_or_else(|e| e.into_inner()) = s.clone();
        self.send_live(LiveCmd::SettingsChanged);
        self.emit(CoreEvent::SettingsChanged(Box::new(s)));
    }

    /// Reloads the settings when another process (`steno settings import`) saved them, so
    /// the next save from the UI does not overwrite them. True if they were reloaded.
    pub(crate) fn reload_settings_if_changed(&self) -> Result<bool> {
        let rev = self.db.get_runtime(SETTINGS_REV)?.map(|(v, _)| v);
        {
            let mut seen = self.settings_rev.lock().unwrap_or_else(|e| e.into_inner());
            if *seen == rev {
                return Ok(false);
            }
            *seen = rev;
        }
        self.apply_settings(Settings::load(&self.db)?);
        Ok(true)
    }

    /// Jobs left `running` by a process that stopped go back to `pending`; those abandoned after
    /// 3 attempts end as failed jobs do ([`crate::jobs::recover_jobs`]). Only the heartbeat owner
    /// may call it: another process's jobs are running.
    pub(crate) fn recover_jobs(&self) {
        crate::jobs::recover_jobs(self);
    }

    /// Records the result of a heartbeat beat; taking the heartbeat over wakes the job runner.
    pub(crate) fn set_heartbeat_owner(&self, owner: bool) {
        let was = self.owns_heartbeat.swap(owner, Ordering::SeqCst);
        if owner && !was {
            tracing::info!("this process now owns the heartbeat and runs the job queue");
            self.jobs_notify.notify_one();
        } else if !owner && was {
            tracing::warn!("another Sténo process took the heartbeat over; this one stops claiming jobs");
        }
    }

    pub(crate) fn adapter(&self) -> Result<Arc<dyn AgentAdapter>> {
        let s = self.settings();
        agents::adapter_for(&s.agent.provider, &s.agent.custom_command).with_context(|| format!("agent inconnu : {}", s.agent.provider))
    }

    /// Agent choisi pour un usage dans ces réglages (Réglages → Agent IA → Modèles et
    /// réflexion, éventuellement remplacés par le projet de la réunion : [`Inner::settings_for`]).
    pub(crate) fn adapter_in(&self, s: &Settings, tier: Tier) -> Result<Arc<dyn AgentAdapter>> {
        let id = s.agent.agent_for(tier);
        agents::adapter_for(&id, &s.agent.custom_command).with_context(|| format!("agent inconnu : {id}"))
    }

    /// Settings for a meeting's agent runs: the global ones, with the agent, model and effort
    /// its project sets per use. A use whose agent changes takes the project's model and effort
    /// (those of another agent do not apply); a blank field keeps the settings' value.
    pub(crate) fn settings_for(&self, meeting: Option<&Meeting>) -> Result<Settings> {
        self.settings_for_project(meeting.and_then(|m| m.project_id))
    }

    /// Settings for a project's agent runs (see [`Inner::settings_for`]); the global ones
    /// without a project.
    ///
    /// # Errors
    ///
    /// Fails when the project cannot be read: its choice of agent is never guessed.
    pub(crate) fn settings_for_project(&self, project_id: Option<i64>) -> Result<Settings> {
        let agent = match project_id {
            Some(p) => self.db.get_project(p)?.context("projet introuvable")?.agent,
            None => None,
        };
        Ok(self.settings_with_agent(agent))
    }

    /// The global settings with a project's agent, model and effort per use. Within a job handed
    /// to another agent because the chosen one was out of quota ([`crate::quota::job_agent`]),
    /// that agent for every use, with its CLI's default model and effort.
    pub(super) fn settings_with_agent(&self, agent: Option<crate::settings::TierChoices>) -> Settings {
        let mut s = self.settings_with_project_agent(agent);
        if let Some(id) = crate::quota::job_agent() {
            for tier in [&mut s.agent.tiers.search, &mut s.agent.tiers.summary, &mut s.agent.tiers.quick] {
                *tier = crate::settings::TierChoice { agent: id.clone(), ..Default::default() };
            }
        }
        s
    }

    fn settings_with_project_agent(&self, agent: Option<crate::settings::TierChoices>) -> Settings {
        let mut s = self.settings();
        let Some(over) = agent else { return s };
        for (mine, theirs) in
            [(&mut s.agent.tiers.search, over.search), (&mut s.agent.tiers.summary, over.summary), (&mut s.agent.tiers.quick, over.quick)]
        {
            if !theirs.agent.trim().is_empty() {
                *mine = theirs;
            } else {
                if !theirs.model.trim().is_empty() {
                    mine.model = theirs.model;
                }
                if !theirs.effort.trim().is_empty() {
                    mine.effort = theirs.effort;
                }
            }
        }
        s
    }

    /// Sources cochées pour le direct (`live = true`) ou la corrélation (connecteurs de l'agent
    /// des recherches).
    pub(crate) fn sources(&self, live: bool) -> Result<Sources> {
        self.sources_for(live, None)
    }

    /// Sources of a meeting's run: those checked in Settings, narrowed to the ones its project
    /// keeps (a project never adds a repository or a connector).
    pub(crate) fn sources_for(&self, live: bool, meeting: Option<&Meeting>) -> Result<Sources> {
        self.sources_for_project(live, meeting.and_then(|m| m.project_id))
    }

    /// Sources of a project's runs (see [`Inner::sources_for`]); those checked in Settings
    /// without a project.
    pub(crate) fn sources_for_project(&self, live: bool, project_id: Option<i64>) -> Result<Sources> {
        let project = match project_id {
            Some(pid) => Some(self.db.get_project(pid)?.context("projet introuvable")?),
            None => None,
        };
        let mut src = self.global_sources(live, &self.settings_with_agent(project.as_ref().and_then(|p| p.agent.clone())))?;
        if let Some(p) = project {
            if let Some(ids) = &p.repo_ids {
                let keep: Vec<String> = self.db.list_repos()?.into_iter().filter(|r| ids.contains(&r.id)).map(|r| r.path).collect();
                src.repos.retain(|(_, path)| keep.contains(path));
                src.projects = src.repos.iter().flat_map(|(_, p)| crate::prompts::find_projects(std::path::Path::new(p))).collect();
            }
            if let Some(names) = &p.connectors {
                src.connectors.retain(|c| names.contains(c));
            }
        }
        Ok(src)
    }

    /// Sources checked in Settings; connectors of the search agent of `s` (a project can choose
    /// another agent: its own connectors then apply).
    fn global_sources(&self, live: bool, s: &Settings) -> Result<Sources> {
        let provider = self.adapter_in(s, Tier::Search)?.id().to_string();
        let repos = self
            .db
            .list_repos()?
            .into_iter()
            .filter(|r| if live { r.use_live } else { r.use_correlation })
            .filter(|r| std::path::Path::new(&r.path).is_dir())
            .map(|r| (if r.label.is_empty() { r.path.clone() } else { r.label.clone() }, r.path))
            .collect::<Vec<(String, String)>>();
        let projects = repos.iter().flat_map(|(_, p)| crate::prompts::find_projects(std::path::Path::new(p))).collect();
        let connectors = self
            .db
            .list_connectors(Some(&provider))?
            .into_iter()
            .filter(|c| c.write_blockable && c.status != "absent")
            .filter(|c| if live { c.use_live } else { c.use_correlation })
            .map(|c| c.name)
            .collect();
        Ok(Sources { repos, projects, connectors, budget: if live { s.agent.live_tool_budget } else { s.correlation.budget } })
    }

    /// Excluded patterns (`Repo.exclude_globs`, one per line or comma-separated) of a run's
    /// readable repositories.
    fn exclude_globs_for(&self, repos: &[PathBuf]) -> Result<Vec<String>> {
        let all = self.db.list_repos()?;
        let mut out: Vec<String> = vec![];
        for r in all.iter().filter(|r| repos.iter().any(|p| p == std::path::Path::new(&r.path))) {
            for g in r.exclude_globs.split(['\n', ',']).map(str::trim).filter(|g| !g.is_empty()) {
                if !out.iter().any(|x| x == g) {
                    out.push(g.to_string());
                }
            }
        }
        Ok(out)
    }

    fn meeting_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.meeting_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    pub(crate) fn set_live_state(&self, f: impl FnOnce(&mut LiveState)) {
        let st = {
            let mut s = self.live_state.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut s);
            s.clone()
        };
        self.emit(CoreEvent::Live(self.localized_live(st)));
    }

    /// Updates the meeting being listened to in the live state, when it is this one.
    pub(crate) fn set_live_state_of(&self, meeting_id: &str, f: impl FnOnce(&mut Meeting)) {
        let listened = self.live_state.lock().unwrap_or_else(|e| e.into_inner()).meeting.as_ref().is_some_and(|m| m.id == meeting_id);
        if listened {
            self.set_live_state(|s| {
                if let Some(m) = s.meeting.as_mut().filter(|m| m.id == meeting_id) {
                    f(m);
                }
            });
        }
    }

    /// État du direct publié : dernière erreur dans la langue des réglages.
    pub(crate) fn localized_live(&self, mut st: LiveState) -> LiveState {
        if let Some(e) = &st.last_error {
            st.last_error = Some(crate::i18n_messages::localize(self.lang(), e));
        }
        st
    }

    /// A request as the interface shows it: its error, and the summary and answer the core wrote
    /// when it refused or cancelled it, in the language of the settings. Older versions stored
    /// them in French, and a row keeps the language it was written in. The summary and answer of
    /// any other request are the agent's (or the user's) words, left as they are.
    pub(crate) fn localized_request(&self, mut r: Request) -> Request {
        let lang = self.lang();
        let localize = |t: &mut Option<String>| {
            if let Some(m) = t.as_mut() {
                *m = crate::i18n_messages::localize(lang, m);
            }
        };
        localize(&mut r.error);
        if matches!(r.status.as_str(), "refused" | "cancelled") {
            localize(&mut r.summary);
            localize(&mut r.answer_md);
        }
        r
    }

    pub(crate) fn send_live(&self, cmd: LiveCmd) -> bool {
        if let Some(h) = self.live.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            return h.send(cmd);
        }
        false
    }
}

/// Cœur de Sténo (clonable).
#[derive(Clone)]
pub struct Core {
    pub(crate) inner: Arc<Inner>,
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core").field("db", &self.inner.db).finish_non_exhaustive()
    }
}

impl Core {
    pub fn new(db: Db, opts: CoreOptions) -> Result<Core> {
        if let Err(e) = Settings::upgrade(&db) {
            tracing::warn!("saved settings not upgraded: {e:#}");
        }
        let settings = Settings::load(&db)?;
        let settings_rev = db.get_runtime(SETTINGS_REV)?.map(|(v, _)| v);
        let (tx, _) = broadcast::channel(1024);
        Ok(Core {
            inner: Arc::new(Inner {
                db,
                events: tx,
                settings: RwLock::new(settings),
                settings_rev: Mutex::new(settings_rev),
                hook_exe: opts.hook_exe,
                jobs_notify: Notify::new(),
                owns_heartbeat: AtomicBool::new(false),
                drainer: OnceLock::new(),
                cancels: Mutex::new(HashMap::new()),
                runs: Mutex::default(),
                summary_holds: Mutex::default(),
                post_meeting: Mutex::default(),
                stop_prompt: Mutex::default(),
                update: Mutex::new(crate::updates::initial_status()),
                calendar_cache: Mutex::new(vec![]),
                local_download: Mutex::new(None),
                recording_import: Mutex::new(None),
                backups: Mutex::new(()),
                meeting_locks: Mutex::new(HashMap::new()),
                live_state: Mutex::new(LiveState::default()),
                live: Mutex::new(None),
                audio_devices: Mutex::new(Default::default()),
                sidecar_spec: opts.sidecar,
                shutdown: CancellationToken::new(),
                stop_jobs: CancellationToken::new(),
                tasks: TaskTracker::new(),
            }),
        })
    }

    pub fn db(&self) -> &Db {
        &self.inner.db
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.inner.events.subscribe()
    }

    /// Démarre les tâches de fond : file de tâches, battement de cœur, maintenance,
    /// session en direct (sidecar).
    pub fn start_background(&self) {
        // Quit before the app finished starting: nothing would stop a live session started now.
        if self.inner.shutdown.is_cancelled() {
            return;
        }
        // Read before our own heartbeat overwrites it: another running process (the app while
        // `steno serve` starts) owns the meeting still marked live.
        let other_alive = match self.inner.db.other_process_running() {
            Ok(alive) => alive,
            Err(e) => {
                tracing::error!("cannot tell whether another process listens, its meeting is left alone: {e:#}");
                true
            }
        };
        // The job queue belongs to the heartbeat owner: its `running` jobs are running there, and
        // `control` jobs need its live session and cancellation tokens. A core started next to
        // it neither recovers nor claims jobs until it takes the heartbeat over.
        let owner = !other_alive
            && match self.inner.db.beat_heartbeat(std::process::id()) {
                Ok(owner) => owner,
                Err(e) => {
                    tracing::error!("heartbeat not written, jobs wait for the next beat: {e:#}");
                    false
                }
            };
        self.inner.owns_heartbeat.store(owner, Ordering::SeqCst);
        if owner {
            self.inner.recover_jobs();
        } else {
            tracing::info!("another Sténo process owns the heartbeat and runs the job queue; this one waits until it stops");
        }
        crate::jobs::spawn_runner(self.inner.clone(), owner);
        // Before the heartbeat task, which tells the session when to close a meeting left live.
        let handle = crate::live::spawn(self.inner.clone(), !other_alive);
        *self.inner.live.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        // Decoded audio left by an import whose process was killed.
        crate::recording_import::sweep_leftovers();
        crate::maintenance::spawn(self.inner.clone());
        crate::updates::spawn(self.inner.clone());
    }

    /// Signals every background task to stop and closes the task tracker, so that a wait ends
    /// once the tracked work is over; returns at once (callable from a thread without an async
    /// runtime, such as Tauri's exit handler).
    pub fn shutdown(&self) {
        self.inner.send_live(LiveCmd::Shutdown);
        self.inner.shutdown.cancel();
        self.inner.tasks.close();
    }

    /// Signals the shutdown, then waits up to `timeout` for the background loops and the job
    /// tasks to finish (the live session ends the meeting and stops the sidecar). Returns
    /// `false` when some work was still running at the deadline: the jobs still running are
    /// then stopped (an agent run kills its agent's process group, which would otherwise
    /// outlive the process) and picked up again on the next start.
    pub async fn shutdown_and_wait(&self, timeout: Duration) -> bool {
        self.shutdown();
        if tokio::time::timeout(timeout, self.inner.tasks.wait()).await.is_ok() {
            return true;
        }
        self.inner.stop_jobs.cancel();
        // Dropping a job is immediate; the wait only lets each job task run once more to do it.
        // Other work (the live session) may still be running past it.
        let _ = tokio::time::timeout(STOP_JOBS_GRACE, self.inner.tasks.wait()).await;
        false
    }

    // ------------------------------------------------------------------ réglages

    pub fn settings(&self) -> Settings {
        self.inner.settings()
    }

    pub fn save_settings(&self, s: Settings) -> Result<Settings> {
        let s = s.validated()?;
        let before = self.settings().privacy;
        s.save(&self.inner.db)?;
        let rev = uuid::Uuid::new_v4().to_string();
        self.inner.db.set_runtime(SETTINGS_REV, &rev)?;
        *self.inner.settings_rev.lock().unwrap_or_else(|e| e.into_inner()) = Some(rev);
        self.inner.apply_settings(s.clone());
        // Export format changed: the files already written are rewritten in the new one (and the
        // old ones removed).
        if (before.auto_export_vault, before.auto_export_wikilinks) != (s.privacy.auto_export_vault, s.privacy.auto_export_wikilinks)
            && before.auto_export_dir == s.privacy.auto_export_dir
        {
            match self.inner.db.exportable_meeting_ids() {
                Ok(ids) => self.inner.queue_auto_exports(&ids),
                Err(e) => tracing::warn!("automatic exports not rewritten in the new format: {e:#}"),
            }
        }
        Ok(s)
    }

    /// Tests of what follows an automatic summary: writes them as before it was a choice.
    #[cfg(test)]
    pub(crate) fn write_summaries_automatically(&self) {
        let mut s = self.settings();
        s.report.auto_summary = true;
        self.save_settings(s).unwrap();
    }

    pub fn export_settings(&self) -> Result<String> {
        self.settings().to_team_toml()
    }

    pub fn import_settings(&self, toml: &str) -> Result<Settings> {
        let s = self.settings().merge_team_toml(toml)?;
        self.save_settings(s)
    }

    // ------------------------------------------------------------------ divers

    pub fn delete_all_data(&self) -> Result<()> {
        let _no_backup = self.inner.backups.lock().unwrap_or_else(|e| e.into_inner());
        let sessions = self.inner.db.agent_sessions()?;
        let deleted = self.inner.db.delete_all()?;
        self.inner.stop_all_runs();
        self.inner.remove_auto_exports(&deleted);
        Self::forget_every_agent_session(sessions);
        let _ = std::fs::remove_dir_all(crate::paths::runs_dir());
        let _ = std::fs::remove_dir_all(crate::paths::cache_dir());
        let _ = std::fs::remove_dir_all(crate::paths::audio_dir());
        // Dismissed project suggestions are meeting titles.
        let suggestions = self.inner.db.delete_runtime(projects::DISMISSED_KEY);
        let files = erase_backups_and_logs();
        let _ = crate::paths::ensure_dirs();
        // Deleted rows stay in the free pages of the database file until they are rewritten.
        let vacuum = self.inner.db.vacuum();
        self.inner.emit(CoreEvent::MeetingsChanged);
        suggestions.and(files).and(vacuum)
    }

    /// Exécute toutes les tâches en attente (CLI quand l'app ne tourne pas).
    pub async fn run_pending_jobs(&self) -> Result<usize> {
        crate::jobs::drain(self.inner.clone()).await
    }

    /// Runs pending jobs in a tracked background task until `request_id` is answered (CLI while
    /// the app is not running): requests first, then older jobs, as the queue orders them, and
    /// none after the answer or the shutdown. `shutdown_and_wait` waits for the job in progress.
    pub fn spawn_jobs_until_answered(&self, request_id: &str) {
        let (inner, rid) = (self.inner.clone(), request_id.to_string());
        self.inner.tasks.spawn(async move {
            let unanswered = |i: &Inner| match i.db.get_request(&rid) {
                Ok(r) => r.is_some_and(|r| matches!(r.status.as_str(), "queued" | "running")),
                Err(e) => {
                    tracing::warn!("pending jobs stopped, request {rid} unreadable: {e:#}");
                    false
                }
            };
            if let Err(e) = crate::jobs::drain_while(inner, unanswered).await {
                tracing::warn!("pending jobs: {e:#}");
            }
        });
    }
}

/// "Delete everything": removes the backups (full copies of the database) and empties the log
/// files (they name meetings). A log file is truncated rather than removed: the app keeps
/// `steno.log` open in append mode and would go on writing to a removed file nobody can read.
fn erase_backups_and_logs() -> Result<()> {
    let backups = crate::paths::backups_dir();
    match std::fs::remove_dir_all(&backups) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(e).with_context(|| format!("impossible d'effacer les sauvegardes ({})", backups.display()));
        }
        _ => {}
    }
    let logs = crate::paths::logs_dir();
    let empty = |logs: &std::path::Path| -> std::io::Result<()> {
        let entries = match std::fs::read_dir(logs) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                std::fs::remove_dir_all(entry.path())?;
            } else if kind.is_file() {
                std::fs::OpenOptions::new().write(true).open(entry.path())?.set_len(0)?;
            } else {
                // A link is removed, never followed.
                std::fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    };
    empty(&logs).with_context(|| format!("impossible de vider les journaux ({})", logs.display()))
}

/// Longest UI error message written to the log, in characters.
const UI_ERROR_MAX_CHARS: usize = 4000;

/// Logs an error reported by the UI (app and HTTP backend). The text comes from the WebView:
/// it is cut at a character boundary and recorded as a debug-escaped field, so a newline or an
/// ANSI sequence in it can neither forge a log line nor rewrite the terminal.
pub fn log_ui_error(message: &str) {
    tracing::error!(target: "ui", text = ?ui_error_text(message), "ui error");
}

fn ui_error_text(message: &str) -> &str {
    match message.char_indices().nth(UI_ERROR_MAX_CHARS) {
        Some((end, _)) => &message[..end],
        None => message,
    }
}
