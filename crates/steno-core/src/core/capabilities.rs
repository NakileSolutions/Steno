//! What the agents of the settings can do. The local model only writes summaries: when it is the
//! main engine ([`crate::settings::AgentSettings::local_only`]), questions (live, typed, about
//! the history or a project), correlation, action checks, project status, format suggestions and
//! meeting preparation are refused here, whatever asks (app, menu bar panel, CLI, HTTP backend),
//! and the interface greys them out from [`AgentCapabilities`].

use super::{Core, Inner};
use crate::local_model::AGENT_ID;
use crate::model::Tier;
use anyhow::Result;
use serde::Serialize;

/// Agent features available with the current settings (`agent_capabilities`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AgentCapabilities {
    /// The local model is the main engine: it only writes summaries.
    pub local_only: bool,
    /// Questions, correlation, action checks, project status, format suggestions and meeting
    /// preparation can run (`!local_only`).
    pub agent_features: bool,
    /// The summaries are written by the local model.
    pub local_summary: bool,
    /// A confidential meeting gets a summary written by the local model (D-001): the setting
    /// `privacy.confidential_local_summary` is on and a local model is ready.
    pub confidential_summary: bool,
}

/// An agent feature asked while the local model is the main engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalOnly;

impl std::fmt::Display for LocalOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(LOCAL_ONLY)
    }
}

impl std::error::Error for LocalOnly {}

/// Message of [`LocalOnly`], translated by `i18n_messages`.
pub(crate) const LOCAL_ONLY: &str = "indisponible avec l'IA locale : elle ne rédige que les comptes rendus. Choisissez un agent IA dans Réglages → Agent pour poser des questions, corréler avec le code ou vérifier les actions";

impl LocalOnly {
    /// The refusal behind `err`, if any.
    pub fn find(err: &anyhow::Error) -> bool {
        err.chain().any(|cause| cause.downcast_ref::<LocalOnly>().is_some())
    }
}

impl Inner {
    pub(crate) fn agent_capabilities(&self) -> AgentCapabilities {
        let a = self.settings().agent;
        let local_only = a.local_only();
        AgentCapabilities {
            local_only,
            agent_features: !local_only,
            local_summary: a.agent_for(Tier::Summary) == AGENT_ID,
            confidential_summary: self.confidential_local_summary(),
        }
    }

    /// The local AI can run now: its helper is installed and the model chosen in the settings
    /// (or the catalogue's default) is downloaded and checked.
    pub(crate) fn local_ready(&self) -> bool {
        crate::local_model::helper().is_some() && self.chosen_local_model_installed()
    }

    /// The model chosen in the settings (or the catalogue's default) is downloaded and checked.
    fn chosen_local_model_installed(&self) -> bool {
        crate::local_model::model(&self.settings().agent.local_model).is_some_and(|m| crate::local_model::installed(&m))
    }

    /// A confidential meeting gets a summary written by the local AI (D-001): the user keeps
    /// `privacy.confidential_local_summary` on, and the helper and the chosen model are ready.
    pub(crate) fn confidential_local_summary(&self) -> bool {
        self.settings().privacy.confidential_local_summary && self.local_ready()
    }

    /// Refuses an agent feature other than the summary when the local model is the main engine.
    pub(crate) fn require_agent_features(&self) -> Result<()> {
        if self.settings().agent.local_only() { Err(LocalOnly.into()) } else { Ok(()) }
    }
}

impl Core {
    pub fn agent_capabilities(&self) -> AgentCapabilities {
        self.inner.agent_capabilities()
    }

    /// The local models of the catalogue: downloaded or not, which one is chosen, which ones this
    /// machine can run, download in progress.
    pub fn local_model_status(&self) -> crate::local_model::LocalModelStatus {
        crate::local_model::status(&self.inner)
    }

    /// Starts downloading a model of the catalogue; progress comes as `steno://local-model` events.
    pub fn download_local_model(&self, id: &str) -> Result<crate::local_model::LocalModelStatus> {
        crate::local_model::start_download(self.inner.clone(), id)
    }

    /// Deletes a local model's file, or stops its download.
    pub fn delete_local_model(&self, id: &str) -> Result<crate::local_model::LocalModelStatus> {
        crate::local_model::delete(&self.inner, id)
    }
}

#[cfg(test)]
mod tests {
    use super::LocalOnly;
    use crate::core::Core;
    use crate::model::{JobKind, Tier};
    use crate::settings::{Settings, TierChoice};

    fn core_with(f: impl FnOnce(&mut Settings)) -> Core {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut s = core.settings();
        s.profile.language = "fr".into();
        f(&mut s);
        core.save_settings(s).unwrap();
        core
    }

    fn cloud(agent: &str) -> TierChoice {
        TierChoice { agent: agent.into(), ..Default::default() }
    }

    #[test]
    fn local_main_engine_leaves_only_summaries() {
        let core = core_with(|s| s.agent.provider = "local".into());
        let c = core.agent_capabilities();
        assert!(c.local_only && !c.agent_features && c.local_summary);
    }

    #[test]
    fn local_summaries_next_to_a_cloud_agent_disable_nothing() {
        let core = core_with(|s| s.agent.tiers.summary = cloud("local"));
        let c = core.agent_capabilities();
        assert!(!c.local_only && c.agent_features && c.local_summary);
        // Local default agent, with a cloud agent for questions and searches.
        let core = core_with(|s| {
            s.agent.provider = "local".into();
            s.agent.tiers.quick = cloud("codex");
            s.agent.tiers.search = cloud("claude-code");
        });
        let c = core.agent_capabilities();
        assert!(!c.local_only && c.agent_features && c.local_summary);
        let c = core_with(|_| {}).agent_capabilities();
        assert!(!c.local_only && c.agent_features && !c.local_summary);
    }

    fn live_meeting(core: &Core) -> crate::model::Meeting {
        let m = crate::model::Meeting {
            id: "m1".into(),
            title: Some("Point Nova".into()),
            title_source: Some("user".into()),
            started_at: crate::now_iso(),
            ended_at: None,
            status: "live".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: Some(crate::model::CorrelationMode::Auto),
            call_app: None,
            project_id: None,
        };
        core.db().insert_meeting(&m).unwrap();
        m
    }

    /// A voice command during a meeting is refused where it shows (a refused request and its
    /// notification), never queued for the local AI; a voice note still goes in.
    #[test]
    fn voice_questions_are_refused_with_visible_feedback() {
        let core = core_with(|s| s.agent.provider = "local".into());
        let m = live_meeting(&core);
        let r = crate::core::create_request(&core.inner, Some(&m.id), "voice", crate::model::Intent::Search, "le ticket APP-12", None, &[])
            .unwrap();
        assert_eq!(r.status, "refused");
        assert!(r.summary.as_deref().unwrap().contains("IA locale"), "{r:?}");
        assert!(r.error.as_deref().unwrap().contains("ne rédige que les comptes rendus"));
        assert!(!core.db().has_job(JobKind::Request, &m.id, &["pending", "running"]).unwrap(), "nothing queued");
        let note =
            crate::core::create_request(&core.inner, Some(&m.id), "voice", crate::model::Intent::Note, "relire la MR", None, &[]).unwrap();
        assert_eq!(note.status, "done");
    }

    /// Whatever asks it, the core never hands anything but a summary to the local AI, and no
    /// correlation follows its summaries.
    #[tokio::test]
    async fn the_local_ai_never_runs_anything_but_summaries() {
        let core = core_with(|s| s.agent.provider = "local".into());
        let m = live_meeting(&core);
        for tier in [Tier::Quick, Tier::Search] {
            let err = core.inner.run_agent(crate::core::AgentCall::new(None, tier, "question".into())).await.unwrap_err();
            assert!(LocalOnly::find(&err), "{tier:?}: {err:#}");
        }
        assert!(!crate::correlate::should_auto(&core.inner, &m), "no automatic correlation");
        assert!(crate::correlate::blocked_reason(&core.inner, &m).is_some());
    }

    /// A project whose searches use a cloud agent does not lift the block once the local AI is the
    /// main engine, for a run asked now or a job queued before the switch.
    #[tokio::test]
    async fn a_project_cloud_agent_does_not_lift_the_block() {
        let core = core_with(|_| {});
        let p = core.create_project("Nova").unwrap().project;
        let cloud = crate::settings::TierChoices { search: cloud("codex"), quick: cloud("codex"), ..Default::default() };
        core.set_project_settings(p.id, &crate::model::ProjectSettings { agent: Some(cloud), ..Default::default() }).unwrap();
        // A check of the project's actions queued while a cloud agent was the default.
        assert!(crate::action_check::enqueue(&core.inner, p.id).unwrap());
        let mut s = core.settings();
        s.agent.provider = "local".into();
        core.save_settings(s).unwrap();
        let call = crate::core::AgentCall { project: Some(p.id), ..crate::core::AgentCall::new(None, Tier::Search, "question".into()) };
        assert!(LocalOnly::find(&core.inner.run_agent(call).await.unwrap_err()));
        assert!(LocalOnly::find(&crate::action_check::run(&core.inner, p.id).await.unwrap_err()));
    }

    /// A request prepared for one agent is never sent to another: the settings changed meanwhile,
    /// so the run is dropped like a withdrawal (and its job starts again).
    #[tokio::test]
    async fn a_request_only_goes_to_the_agent_it_was_prepared_for() {
        let core = core_with(|_| {});
        let call = crate::core::AgentCall { agent: Some("codex".into()), ..crate::core::AgentCall::new(None, Tier::Summary, "x".into()) };
        let err = core.inner.run_agent(call).await.unwrap_err();
        assert!(crate::core::SourcesChanged::find(&err).is_some(), "{err:#}");
    }

    /// The local AI is ready only with the *chosen* model downloaded and checked: another model
    /// of the catalogue, or a file put in place without its checksum checked, does not count.
    #[test]
    fn the_chosen_local_model_must_be_downloaded_and_checked() {
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
                let _ = std::fs::remove_dir_all(crate::local_model::models_dir());
            }
        }
        let entry = |id: &str| {
            serde_json::json!({
                "id": id, "name": id, "size_class": "fast", "file": format!("{id}.gguf"),
                "url": format!("https://example.test/{id}.gguf"),
                "sha256": "f84c5e79871e45fe275ee4afda10b07fc30fb4aa30206f1ceab85197d7e01ff4", "size": 5,
                "license": "MIT", "author": "Sténo", "languages": ["fr"], "params_b": 1.0, "min_ram_gb": 1,
                "n_ctx": 8192, "quality": null
            })
        };
        let catalogue = crate::paths::home().join("agent").join("local-models.json");
        std::fs::create_dir_all(catalogue.parent().unwrap()).unwrap();
        std::fs::write(&catalogue, serde_json::json!({ "version": 1, "default": "a", "models": [entry("a"), entry("b")] }).to_string())
            .unwrap();
        let _cleanup = Cleanup(catalogue);
        let core = core_with(|s| s.agent.local_model = "b".into());
        std::fs::create_dir_all(crate::local_model::models_dir()).unwrap();
        // Another model of the catalogue is downloaded and checked: not the chosen one.
        std::fs::write(crate::local_model::models_dir().join("a.gguf"), b"GGUF.").unwrap();
        assert!(crate::local_model::verify_installed("a").unwrap());
        assert!(!core.inner.chosen_local_model_installed());
        // The chosen one put in place by hand: not until its checksum is checked.
        std::fs::write(crate::local_model::models_dir().join("b.gguf"), b"GGUF.").unwrap();
        assert!(!core.inner.chosen_local_model_installed());
        assert!(crate::local_model::verify_installed("b").unwrap());
        assert!(core.inner.chosen_local_model_installed());
        // A changed file is no longer the one checked.
        let b = crate::local_model::models_dir().join("b.gguf");
        std::fs::write(&b, b"GGUF!").unwrap();
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        std::fs::File::options().write(true).open(&b).unwrap().set_modified(old).unwrap();
        assert!(!core.inner.chosen_local_model_installed());
    }

    /// D-001: a confidential meeting's run goes to the local AI or nowhere, whatever the agent of
    /// the settings, and only for its summary, without tools.
    #[tokio::test]
    async fn confidential_runs_reach_the_local_ai_only() {
        let core = core_with(|s| s.agent.provider = "codex".into());
        let mut m = live_meeting(&core);
        core.db().set_confidential(&m.id, true).unwrap();
        m.confidential = true;
        let call = |tier| crate::core::AgentCall::new(Some(&m), tier, "Revoir le budget".into());
        let refused = |e: anyhow::Error| e.to_string().contains("réunion confidentielle");
        // Not marked local-only: refused, summary included.
        for tier in [Tier::Summary, Tier::Search, Tier::Quick] {
            assert!(refused(core.inner.run_agent(call(tier)).await.unwrap_err()), "{tier:?}");
        }
        // Local-only, but not a summary, or with tools: refused.
        for tier in [Tier::Search, Tier::Quick] {
            let c = crate::core::AgentCall { local_only: true, ..call(tier) };
            assert!(refused(core.inner.run_agent(c).await.unwrap_err()), "{tier:?}");
        }
        let tools = crate::agents::ToolAccess::ReadOnly { connectors: vec![] };
        let c = crate::core::AgentCall { local_only: true, tools, ..call(Tier::Summary) };
        assert!(refused(core.inner.run_agent(c).await.unwrap_err()));
        // Prepared for the cloud agent of the settings: never sent to it.
        let c = crate::core::AgentCall { local_only: true, agent: Some("codex".into()), ..call(Tier::Summary) };
        assert!(crate::core::SourcesChanged::find(&core.inner.run_agent(c).await.unwrap_err()).is_some());
        // The summary goes to the local AI (here neither its helper nor its model is installed).
        let c = crate::core::AgentCall { local_only: true, agent: Some("local".into()), ..call(Tier::Summary) };
        let err = format!("{:#}", core.inner.run_agent(c).await.unwrap_err());
        assert!(err.contains("steno-llm") || err.contains("modèle local"), "{err}");
        assert!(!core.inner.confidential_local_summary(), "no local model: no confidential summary");
    }

    #[test]
    fn questions_and_searches_never_go_to_the_local_model_by_name() {
        let core = Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        for tier in ["quick", "search"] {
            let mut s = core.settings();
            if tier == "quick" {
                s.agent.tiers.quick = cloud("local");
            } else {
                s.agent.tiers.search = cloud("local");
            }
            let err = core.save_settings(s).unwrap_err().to_string();
            assert!(err.contains("ne rédige que les comptes rendus"), "{tier}: {err}");
        }
    }
}
