//! Agent runs: tier choice, sources, sessions and the read-only policy.

use super::{Core, Inner, RunScope, SourcesChanged};
use crate::agents::{self, AgentError, AgentEvent, RunRequest, RunResult, SessionMode, ToolAccess};
use crate::model::*;
use crate::policy::ReadOnlyPolicy;
use crate::prompts::Sources;
use crate::settings::Settings;
use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

impl Sources {
    pub(crate) fn repo_paths(&self) -> Vec<PathBuf> {
        self.repos.iter().map(|(_, p)| PathBuf::from(p)).collect()
    }
}

impl Inner {
    /// Lance l'agent choisi. `SessionMode::New("")` = « session de la réunion » (reprise si
    /// l'agent sait le faire).
    pub(crate) async fn run_agent(&self, call: AgentCall<'_>) -> Result<RunResult> {
        self.run_agent_with(call, CancellationToken::new()).await
    }

    pub(crate) async fn run_agent_with(&self, call: AgentCall<'_>, parent_cancel: CancellationToken) -> Result<RunResult> {
        let scope = call.scope();
        let AgentCall { meeting, tier, mut tools, session, prompt, budget, repos, json_schema, agent, local_only, .. } = call;
        // Confidential: no AI call that leaves the computer. Only a summary by the local AI (D-001).
        if meeting.is_some_and(|m| m.confidential) && !local_only {
            bail!("réunion confidentielle : aucun appel IA");
        }
        if local_only && (tier != Tier::Summary || !matches!(tools, ToolAccess::None)) {
            bail!("réunion confidentielle : aucun appel IA");
        }
        self.db.check_run(&scope)?;
        let s = self.settings_for_project(scope.project)?;
        // The agent asked for: the local AI alone for a local-only run, whatever the settings.
        let requested = if local_only { crate::local_model::AGENT_ID.to_string() } else { s.agent.agent_for(tier) };
        let adapter = if local_only {
            agents::adapter_for(crate::local_model::AGENT_ID, "").context("agent inconnu")?
        } else {
            self.adapter_in(&s, tier)?
        };
        // The local model only writes summaries (the settings never give it another use), and with
        // it as the main engine nothing else runs, whatever a project's own agents (a job queued
        // before the switch included).
        if tier != Tier::Summary && (adapter.id() == crate::local_model::AGENT_ID || self.settings().agent.local_only()) {
            return Err(super::LocalOnly.into());
        }
        // The settings changed since the request was prepared for another agent: dropped like a
        // withdrawal (the job starts again with what it may use now).
        if agent.as_deref().is_some_and(|a| a != requested) {
            return Err(SourcesChanged::default().into());
        }
        let caps = adapter.capabilities();
        if let ToolAccess::ReadOnly { connectors } = &mut tools
            && !caps.tool_deny_list
            && !connectors.is_empty()
        {
            tracing::warn!("{} ne sait pas bloquer les outils MCP en écriture : connecteurs retirés", adapter.id());
            connectors.clear();
        }
        let key = meeting.map(|m| m.id.clone()).unwrap_or_else(|| "_global".into());
        let run_dir = crate::paths::meeting_subdir(&crate::paths::runs_dir(), &key).context("identifiant de réunion invalide")?;
        let instructions = crate::instructions::build(&s);
        let prompt = crate::instructions::expand(&prompt, &s);
        let mut base_policy = ReadOnlyPolicy::no_tools();
        base_policy.readable_dirs = vec![run_dir.clone()];
        agents::prepare_run_dir(adapter.as_ref(), &run_dir, &instructions, &base_policy).await?;

        let uses_meeting_session = matches!(&session, SessionMode::New(id) if id.is_empty());
        // Held until the end, retry included: no other run of the meeting resumes or saves its
        // session meanwhile.
        let _guard;
        let mut session = if uses_meeting_session {
            match meeting {
                Some(m) if caps.resume_session => {
                    let lock = self.meeting_lock(&m.id);
                    _guard = lock.lock_owned().await;
                    // Relire : une exécution précédente a pu enregistrer la session.
                    let fresh = self.db.get_meeting(&m.id)?.context("réunion introuvable")?;
                    match (&fresh.agent_session_id, &fresh.agent_provider) {
                        // Only an id that cannot be read as an option on the agent's command line.
                        (Some(id), Some(p)) if p == adapter.id() && agents::valid_session_id(id) => SessionMode::Resume(id.clone()),
                        _ => SessionMode::New(uuid::Uuid::new_v4().to_string()),
                    }
                }
                _ => SessionMode::None,
            }
        } else {
            session
        };
        let repos = repos.unwrap_or_default();
        let exclude_globs = self.exclude_globs_for(&repos)?;
        let timeout = s.agent.timeout_for(tier);
        let req = RunRequest {
            run_dir,
            prompt,
            model: run_model(&s, tier, local_only),
            effort: run_effort(&s, tier, local_only),
            session: session.clone(),
            repos,
            exclude_globs,
            tools,
            max_tool_calls: budget,
            timeout,
            allow_api_key: s.agent.allow_api_key,
            run_id: new_run_id(),
            hook_exe: self.hook_exe.clone(),
            skills: s.agent.use_skills,
            json_schema,
        };
        // Kept for a retry: only a resumed session can have been purged.
        let resumed = matches!(session, SessionMode::Resume(_)).then(|| req.clone());
        let first = self.run_attempt(adapter.as_ref(), &scope, req, &parent_cancel, local_only).await?;
        let mut res = first.res;
        let retry = match (&res, resumed) {
            (Err(e), Some(req)) if matches!(AgentError::find(e), Some(AgentError::SessionNotFound { .. })) => Some((req, format!("{e:#}"))),
            _ => None,
        };
        // The agent CLI purged the session: it is never resumed again, whatever happens next. A
        // failure to forget it does not change how the request ends (a later run retries again).
        if let (Some(_), Some(m)) = (&retry, meeting)
            && let Err(e) = self.db.clear_agent_session(&m.id, adapter.id())
        {
            tracing::warn!(meeting = %m.id, "cannot forget the purged agent session: {e:#}");
        }
        // Read again before the answer is used, or the question asked again: what it was written
        // from must still be readable.
        if first.withdrawn {
            return Err(SourcesChanged::default().into());
        }
        // Asked once more in a new session, so that nobody has to ask a live question again out
        // loud. Only once: a second failure ends the request.
        if let Some((mut req, lost)) = retry {
            if parent_cancel.is_cancelled() || self.shutdown.is_cancelled() {
                return Err(AgentError::Cancelled.into());
            }
            // A withdrawal committed elsewhere meanwhile ends it as one, before the settings are read.
            self.db.check_run(&scope)?;
            // A new agent process: the settings of now apply, as they did to the first one.
            if tier != Tier::Summary && self.settings().agent.local_only() {
                return Err(super::LocalOnly.into());
            }
            let now = self.settings_for_project(scope.project)?;
            if now.agent.agent_for(tier) != requested {
                return Err(SourcesChanged::default().into());
            }
            // The prompt names the sources of the first run: the retry may lose some, never gain any.
            if !req.repos.is_empty() || matches!(req.tools, ToolAccess::ReadOnly { .. }) {
                let current = self.sources_for(true, meeting)?;
                let paths = current.repo_paths();
                req.repos.retain(|p| paths.contains(p));
                if let ToolAccess::ReadOnly { connectors } = &mut req.tools {
                    connectors.retain(|c| current.connectors.contains(c));
                }
            }
            tracing::info!(agent = adapter.id(), "saved agent session not found ({lost}): retrying once with a new session");
            session = SessionMode::New(uuid::Uuid::new_v4().to_string());
            let req = RunRequest {
                model: run_model(&now, tier, local_only),
                effort: run_effort(&now, tier, local_only),
                session: session.clone(),
                exclude_globs: self.exclude_globs_for(&req.repos)?,
                timeout: now.agent.timeout_for(tier),
                allow_api_key: now.agent.allow_api_key,
                run_id: new_run_id(),
                skills: now.agent.use_skills,
                ..req
            };
            let retry = self.run_attempt(adapter.as_ref(), &scope, req, &parent_cancel, local_only).await?;
            if retry.withdrawn {
                return Err(SourcesChanged::default().into());
            }
            res = retry.res;
        }
        if res.is_ok() {
            self.db.check_answer(&scope)?;
        }
        if let (Ok(r), Some(m)) = (&mut res, meeting)
            && uses_meeting_session
            && let Some(sid) = r.session_id.clone().or(match &session {
                SessionMode::New(id) | SessionMode::Resume(id) => Some(id.clone()),
                SessionMode::None => None,
            })
        {
            #[cfg(test)]
            {
                super::pause::reached("session");
            }
            self.db.set_agent_session(&m.id, &scope, adapter.id(), &sid)?;
        }
        res
    }

    /// One run of the agent. It is registered before the last check of what it reads: a change in
    /// between either cancels the run or is seen by the check.
    async fn run_attempt(
        &self,
        adapter: &dyn agents::AgentAdapter,
        scope: &RunScope,
        req: RunRequest,
        parent_cancel: &CancellationToken,
        local_only: bool,
    ) -> Result<Attempt> {
        let cancel = parent_cancel.child_token();
        let run = self.register_run(scope.clone(), cancel.clone());
        self.db.check_run(scope)?;
        let (tx, mut rx) = mpsc::channel::<AgentEvent>(256);
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                if let AgentEvent::ToolCall { name } = ev {
                    tracing::info!("outil appelé : {}", agents::output::tool_name(&name));
                }
            }
        });
        // Last check, on the adapter about to run: a local-only run reaches nothing but the local AI.
        if local_only && !is_local(adapter) {
            bail!("réunion confidentielle : aucun appel IA");
        }
        // The adapter looks its program up from this async task.
        crate::paths::program_lookup_ready().await;
        let res = adapter.run(req, tx, cancel).await.and_then(|r| agents::output::checked_result(adapter.display_name(), r));
        Ok(Attempt { res, withdrawn: run.withdrawn() })
    }
}

/// What one run of the agent gave.
struct Attempt {
    res: Result<RunResult>,
    /// Something the run reads was withdrawn while it ran: its answer, or its failure, is dropped.
    withdrawn: bool,
}

/// Model of a run: for a local-only run, the local AI's, whatever the settings choose for `tier`.
fn run_model(s: &Settings, tier: Tier, local_only: bool) -> Option<String> {
    if local_only { crate::local_model::model(&s.agent.local_model).map(|m| m.id) } else { s.agent.model_for(tier) }
}

/// Reasoning level of a run (`None` for a local-only run).
fn run_effort(s: &Settings, tier: Tier, local_only: bool) -> Option<String> {
    if local_only { None } else { s.agent.effort_for(tier) }
}

/// Identifier of one run of the agent (its temporary files).
fn new_run_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

/// The adapter is the local AI (in tests, the fake installed in its place).
fn is_local(adapter: &dyn agents::AgentAdapter) -> bool {
    adapter.id() == crate::local_model::AGENT_ID || (cfg!(test) && adapter.id() == "fake")
}

/// Mots qui, en tête de demande, signifient « publier à l'extérieur ».
///
/// French and English requests are both checked, whatever the interface language: people
/// often speak the other language to the wake word.
pub(super) fn is_publish_request(query: &str) -> bool {
    let n = crate::text::normalize(query);
    let words: Vec<&str> = n.split(' ').collect();
    if n.contains("brouillon") || words.iter().any(|w| *w == "draft" || *w == "drafts") {
        return false;
    }
    const VERBS: &[&str] = &[
        "poste",
        "postes",
        "publie",
        "envoie",
        "envoies",
        "partage",
        "cree",
        "crees",
        "ouvre",
        "commente",
        "ferme",
        "transitionne",
        "merge",
        "fusionne",
        "deploie",
        "assigne",
        "supprime",
        "reponds",
        "transfere",
        "notifie",
    ];
    // English imperatives. Words that are also common French words ("comment", "transition",
    // "message") or common read queries ("open issues") are left out on purpose.
    const VERBS_EN: &[&str] =
        &["post", "publish", "send", "share", "create", "close", "deploy", "assign", "delete", "reply", "respond", "forward", "notify"];
    // Polite English openings before the verb: "can you please post this on Slack".
    const LEAD_EN: &[&[&str]] =
        &[&["please"], &["pls"], &["kindly"], &["can", "you"], &["could", "you"], &["would", "you"], &["will", "you"]];
    let mut start = 0;
    while let Some(lead) = LEAD_EN.iter().find(|l| words[start..].starts_with(l)) {
        start += lead.len();
    }
    let is_verb = |i: usize| {
        let (w, next) = (words.get(i).copied().unwrap_or(""), words.get(i + 1).copied().unwrap_or(""));
        // Nouns, not verbs: "merge requests from yesterday", "post mortem of the incident".
        if (w == "merge" && next.starts_with("request")) || (w == "post" && next == "mortem") {
            return false;
        }
        VERBS.contains(&w) || VERBS_EN.contains(&w)
    };
    is_verb(0)
        || is_verb(1)
        || (start > 0 && is_verb(start))
        || ["sur slack", "dans slack", "sur teams", "par mail", "par e-mail", "par email"].iter().any(|p| n.contains(p))
        || ["by email", "by e-mail", "by mail", "via email", "via e-mail", "via slack", "via teams"].iter().any(|p| n.contains(p))
}

/// One agent run asked by the core, for [`Inner::run_agent`].
#[derive(Debug)]
pub(crate) struct AgentCall<'a> {
    /// Meeting the run belongs to: refused when it is confidential, and its agent session is
    /// resumed with `SessionMode::New("")`.
    pub meeting: Option<&'a Meeting>,
    /// Project of a run without a meeting (a check of the project's actions): its agent applies.
    pub project: Option<i64>,
    /// See [`RunScope::project_rev`].
    pub project_rev: Option<i64>,
    /// See [`RunScope::sources`].
    pub sources: Vec<String>,
    pub tier: Tier,
    pub tools: ToolAccess,
    pub session: SessionMode,
    pub prompt: String,
    /// Maximum number of tool calls.
    pub budget: u32,
    /// Repositories the agent may read.
    pub repos: Option<Vec<PathBuf>>,
    /// See [`RunRequest::json_schema`].
    pub json_schema: Option<agents::JsonOutput>,
    /// Agent the prompt was prepared for: the run is dropped if the settings now choose another.
    pub agent: Option<String>,
    /// Only the local AI may run it, whatever the settings: the summary of a confidential meeting
    /// (D-001). Anything else is refused.
    pub local_only: bool,
}

impl<'a> AgentCall<'a> {
    /// What the run reads, to check again when its answer is saved.
    pub(crate) fn scope(&self) -> RunScope {
        RunScope {
            meeting: self.meeting.map(|m| m.id.clone()),
            project: self.meeting.map_or(self.project, |m| m.project_id),
            project_rev: self.project_rev,
            sources: self.sources.clone(),
            local: self.local_only,
        }
    }

    /// A run without tools, session, tool budget or repositories.
    pub(crate) fn new(meeting: Option<&'a Meeting>, tier: Tier, prompt: String) -> Self {
        AgentCall {
            meeting,
            project: None,
            project_rev: None,
            sources: vec![],
            tier,
            tools: ToolAccess::None,
            session: SessionMode::None,
            prompt,
            budget: 0,
            repos: None,
            json_schema: None,
            agent: None,
            local_only: false,
        }
    }
}

impl Core {
    // ------------------------------------------------------------------ agents

    /// The known agents; why one is not usable (`error`) is in the settings' language.
    pub async fn detect_agents(&self) -> Vec<agents::AgentInfo> {
        let s = self.settings();
        let mut agents = agents::detect_all(&s.agent.custom_command).await;
        for a in &mut agents {
            a.error = a.error.take().map(|e| crate::i18n_messages::localize(s.lang(), &e));
        }
        agents
    }

    /// Modèles proposés par un agent (liste indicative ; la saisie libre reste possible).
    pub async fn list_models(&self, provider: &str) -> Result<Vec<agents::ModelInfo>> {
        let s = self.settings();
        let adapter = agents::adapter_for(provider, &s.agent.custom_command).context("agent inconnu")?;
        let mut models = agents::output::checked_models(adapter.list_models().await?);
        // The notes are shown next to the model: in the settings' language, like the errors.
        for m in &mut models {
            m.note = m.note.take().map(|n| crate::i18n_messages::localize(s.lang(), &n));
        }
        Ok(models)
    }

    /// Envoie une invite de test à un agent (modèle et niveau de réflexion facultatifs).
    pub async fn test_agent(&self, provider: &str) -> Result<(bool, String, u128)> {
        self.test_agent_with(provider, None, None).await
    }

    pub async fn test_agent_with(&self, provider: &str, model: Option<String>, effort: Option<String>) -> Result<(bool, String, u128)> {
        // Both values go to the agent's command line: refused before anything is started.
        let model = model.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
        if let Some(m) = model.as_deref().filter(|m| !crate::settings::valid_model_id(m)) {
            bail!("modèle invalide : {}", crate::prompts::sanitize_inline(m, 60));
        }
        let effort = effort.map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty());
        if let Some(e) = effort.as_deref().filter(|e| !crate::settings::valid_effort(e)) {
            bail!("niveau de réflexion invalide : {}", crate::prompts::sanitize_inline(e, 60));
        }
        let s = self.settings();
        let adapter = agents::adapter_for(provider, &s.agent.custom_command).context("agent inconnu")?;
        let run_dir = crate::paths::runs_dir().join("_test");
        let instructions = crate::instructions::build(&s);
        agents::prepare_run_dir(adapter.as_ref(), &run_dir, &instructions, &ReadOnlyPolicy::no_tools()).await?;
        crate::paths::program_lookup_ready().await;
        let start = std::time::Instant::now();
        let (tx, _rx) = mpsc::channel(64);
        let r = adapter
            .run(
                RunRequest {
                    run_dir,
                    prompt: crate::prompts::agent_test(),
                    model,
                    effort,
                    session: SessionMode::None,
                    repos: vec![],
                    exclude_globs: vec![],
                    tools: ToolAccess::None,
                    max_tool_calls: 0,
                    timeout: Duration::from_secs(120),
                    allow_api_key: s.agent.allow_api_key,
                    run_id: "test".into(),
                    hook_exe: self.inner.hook_exe.clone(),
                    skills: false,
                    json_schema: None,
                },
                tx,
                CancellationToken::new(),
            )
            .await
            .and_then(|r| agents::output::checked_result(adapter.display_name(), r));
        let ms = start.elapsed().as_millis();
        Ok(match r {
            Ok(r) => {
                let ok = !r.answer.trim().is_empty();
                (ok, crate::report::extract_summary(&r.answer), ms)
            }
            Err(e) => (false, e.to_string(), ms),
        })
    }

    /// Relit les connecteurs MCP de l'agent choisi. When the list cannot be read (the CLI failed,
    /// did not answer or could not start), the stored connectors are left as they are and the
    /// error says so.
    pub async fn refresh_connectors(&self) -> Result<Vec<Connector>> {
        let adapter = self.inner.adapter()?;
        let listed = adapter.list_mcp().await.map_err(|e| anyhow::anyhow!("Connecteurs non relus (état précédent conservé) : {e:#}"))?;
        let servers = agents::output::checked_servers(listed);
        let list: Vec<(String, String)> = servers.into_iter().map(|s| (s.name, s.status)).collect();
        self.inner.db.sync_connectors(adapter.id(), &list, adapter.capabilities().tool_deny_list)?;
        self.inner.db.list_connectors(Some(adapter.id()))
    }

    pub fn list_connectors(&self) -> Result<Vec<Connector>> {
        let provider = self.inner.adapter()?.id().to_string();
        self.inner.db.list_connectors(Some(&provider))
    }
}
