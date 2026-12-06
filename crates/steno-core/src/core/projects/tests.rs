use super::MAX_NAME_CHARS;
use super::join_series_project;
use super::template::MAX_TEMPLATE_BYTES;
use crate::Db;
use crate::core::Core;
use crate::events::CoreEvent;
use crate::model::*;
use anyhow::Result;
use base64::Engine;

fn core() -> Core {
    Core::new(Db::open_in_memory().unwrap(), Default::default()).unwrap()
}

/// A core whose texts are in this language, whatever the computer's.
fn core_in(lang: &str) -> Core {
    let core = core();
    let mut s = core.settings();
    s.profile.language = lang.into();
    core.save_settings(s).unwrap();
    core
}

fn meeting(core: &Core, id: &str, title: &str, status: &str) {
    core.db()
        .insert_meeting(&Meeting {
            id: id.into(),
            title: Some(title.into()),
            title_source: Some("user".into()),
            started_at: "2026-11-24T10:00:00+01:00".into(),
            ended_at: None,
            status: status.into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: None,
        })
        .unwrap();
}

#[test]
fn create_update_archive_and_delete() {
    let core = core();
    assert!(core.create_project("   ").is_err(), "empty name refused");
    let p = core.create_project("  Refonte   Nova ").unwrap();
    assert_eq!(p.project.name, "Refonte Nova");
    assert!(core.update_project(p.project.id, "Nova", "", Some("inconnu"), None).is_err(), "unknown format refused");
    let p = core.update_project(p.project.id, "Nova", "  Objectif : TVA belge  ", Some("daily"), None).unwrap();
    assert_eq!((p.project.context.as_str(), p.project.template.as_deref()), ("Objectif : TVA belge", Some("daily")));

    meeting(&core, "m1", "Point Nova", "done");
    core.set_meeting_project("m1", Some(p.project.id)).unwrap();
    core.set_project_archived(p.project.id, true).unwrap();
    assert!(core.list_projects(false).unwrap().is_empty());
    // An archived project keeps its meetings but takes no new one.
    meeting(&core, "m2", "Autre point", "done");
    assert!(core.set_meeting_project("m2", Some(p.project.id)).is_err());
    assert!(core.set_meeting_project("m1", Some(p.project.id)).is_ok(), "no change for a meeting already in it");

    core.delete_project(p.project.id, false).unwrap();
    assert_eq!(core.db().get_meeting("m1").unwrap().unwrap().project_id, None);
    assert!(core.project_detail(p.project.id).is_err());
}

#[test]
fn delete_with_meetings_removes_them() {
    let core = core();
    let p = core.create_project("Orion").unwrap().project.id;
    meeting(&core, "m1", "Comité Orion", "done");
    meeting(&core, "m2", "Point libre", "done");
    core.set_meeting_project("m1", Some(p)).unwrap();
    core.delete_project(p, true).unwrap();
    assert!(core.db().get_meeting("m1").unwrap().is_none());
    assert!(core.db().get_meeting("m2").unwrap().is_some(), "meetings of other projects stay");

    let p = core.create_project("Orion").unwrap().project.id;
    meeting(&core, "live", "Comité Orion", "live");
    core.set_meeting_project("live", Some(p)).unwrap();
    assert!(core.delete_project(p, true).is_err(), "a meeting in progress is never deleted with its project");
}

/// The project's format applies when the meeting has none, before the last meeting with
/// the same title; its base context and documents reach the report.
#[test]
fn project_format_and_context_reach_the_report() {
    let core = core();
    meeting(&core, "old", "Point Nova", "done");
    core.set_meeting_context("old", "", Some("mail")).unwrap();
    meeting(&core, "m1", "Point Nova", "done");
    assert_eq!(core.meeting_context("m1").unwrap().inherited_source.as_deref(), Some("title"));

    let p = core.create_project("Nova").unwrap().project.id;
    core.update_project(p, "Nova", "Livraison prévue en mars.", Some("client"), None).unwrap();
    let doc = base64::engine::general_purpose::STANDARD.encode("Taux de TVA belge : 21 %.");
    let f = core.add_project_file(p, "cadrage.md", &doc).unwrap();
    assert_eq!(core.project_detail(p).unwrap().doc_chars, f.chars);
    core.set_meeting_project("m1", Some(p)).unwrap();

    let c = core.meeting_context("m1").unwrap();
    assert_eq!((c.inherited_template.as_deref(), c.inherited_source.as_deref()), (Some("client"), Some("project")));
    let m = core.db().get_meeting("m1").unwrap().unwrap();
    let ctx = crate::report::report_context(&core.inner, &m).unwrap();
    assert_eq!(ctx.template.as_ref().map(|t| t.0.as_str()), Some("Point client"));
    let project = ctx.project.as_ref().unwrap();
    assert_eq!(project.text, "Livraison prévue en mars.");
    assert_eq!(project.docs[0].0, "cadrage.md");

    // The meeting's own format wins.
    core.set_meeting_context("m1", "", Some("daily")).unwrap();
    let m = core.db().get_meeting("m1").unwrap().unwrap();
    let ctx = crate::report::report_context(&core.inner, &m).unwrap();
    assert_eq!(ctx.template.map(|t| t.0), Some("Daily / point d'équipe".to_string()));

    core.delete_project_file(f.id).unwrap();
    assert!(core.project_detail(p).unwrap().files.is_empty());
}

/// Recurring titles without a project become suggestions; inferred titles, single meetings,
/// planned ones and dismissed series are left out; a project with the same name is joined.
#[test]
fn suggestions_from_the_history() {
    let core = core();
    let dated = |id: &str, title: &str, day: u8, source: &str, status: &str| {
        core.db()
            .insert_meeting(&Meeting {
                id: id.into(),
                title: Some(title.into()),
                title_source: Some(source.into()),
                started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
                ended_at: None,
                status: status.into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id: None,
            })
            .unwrap();
    };
    dated("d1", "Daily équipe 03/11 | Microsoft Teams", 3, "call_window", "done");
    dated("d2", "Daily équipe 10/11", 10, "calendar", "done");
    dated("d3", "DAILY ÉQUIPE 17/11", 17, "user", "done");
    dated("guess", "Daily équipe", 18, "inferred", "done");
    dated("next", "Daily équipe 24/11", 24, "calendar", "planned");
    dated("c1", "Comité Orion", 4, "user", "done");
    dated("c2", "Comité Orion", 11, "user", "done");
    dated("one", "Point client Brindille", 12, "user", "done");

    let s = core.suggest_projects().unwrap();
    assert_eq!(s.len(), 2, "{s:?}");
    assert_eq!((s[0].name.as_str(), s[0].project_id), ("Daily équipe", None), "most frequent spelling");
    assert_eq!(s[0].meetings.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["d3", "d2", "d1"]);
    assert_eq!(s[1].name, "Comité Orion");

    // A project with the same name: the series joins it.
    let orion = core.create_project("comité orion").unwrap().project.id;
    let s = core.suggest_projects().unwrap();
    assert_eq!(s.iter().find(|x| x.key == "comite orion").unwrap().project_id, Some(orion));
    assert_eq!(core.set_meetings_project(&["c1".into(), "c2".into()], Some(orion)).unwrap(), 2);
    assert_eq!(core.set_meetings_project(&["c1".into()], Some(orion)).unwrap(), 0, "already there");
    assert!(core.suggest_projects().unwrap().iter().all(|x| x.key != "comite orion"));

    core.dismiss_project_suggestion(&s[0].key).unwrap();
    core.dismiss_project_suggestion(&s[0].key).unwrap();
    assert!(core.suggest_projects().unwrap().is_empty());
}

/// Two series of the same size: the one held most recently comes first, whatever offset each
/// meeting was written with (here New York at 13:30 UTC, after Paris at 08:00 UTC).
#[test]
fn suggested_series_compare_instants() {
    let core = core();
    for (id, title, started_at) in [
        ("o1", "Comité Orion", "2026-11-23T09:00:00+01:00"),
        ("o2", "Comité Orion", "2026-11-30T09:00:00+01:00"),
        ("v1", "Point Vega", "2026-11-23T08:30:00-05:00"),
        ("v2", "Point Vega", "2026-11-30T08:30:00-05:00"),
    ] {
        core.db()
            .insert_meeting(&Meeting {
                id: id.into(),
                title: Some(title.into()),
                title_source: Some("user".into()),
                started_at: started_at.into(),
                ended_at: None,
                status: "done".into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id: None,
            })
            .unwrap();
    }
    let s = core.suggest_projects().unwrap();
    assert_eq!(s.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Point Vega", "Comité Orion"]);
}

/// The project's language wins over the settings' for the summary; an unknown code is refused.
#[test]
fn project_language_reaches_the_report() {
    let core = core();
    meeting(&core, "m1", "Client call", "done");
    let m = core.db().get_meeting("m1").unwrap().unwrap();
    assert_eq!(crate::report::meeting_language(&core.inner, &m).unwrap(), None);
    let p = core.create_project("Acme").unwrap().project.id;
    assert!(core.update_project(p, "Acme", "", None, Some("xx")).is_err(), "unknown language refused");
    core.update_project(p, "Acme", "", None, Some("en")).unwrap();
    core.set_meeting_project("m1", Some(p)).unwrap();
    let m = core.db().get_meeting("m1").unwrap().unwrap();
    assert_eq!(crate::report::meeting_language(&core.inner, &m).unwrap().as_deref(), Some("en"));
    assert_eq!(crate::report::report_context(&core.inner, &m).unwrap().lang, "en");
    // Back to the settings' language.
    core.update_project(p, "Acme", "", None, None).unwrap();
    assert_eq!(crate::report::meeting_language(&core.inner, &m).unwrap(), None);
}

/// The same title as a meeting of a project suggests that project; without a title, the
/// habit (same weekday, time and call app) does; nothing is attached.
#[test]
fn project_suggested_at_start() {
    let core = core();
    let p = core.create_project("Orion").unwrap().project.id;
    let add = |id: &str, title: &str, source: &str, started: &str, app: Option<&str>, project: Option<i64>| {
        core.db()
            .insert_meeting(&Meeting {
                id: id.into(),
                title: Some(title.into()),
                title_source: Some(source.into()),
                started_at: started.into(),
                ended_at: None,
                status: "done".into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: app.map(Into::into),
                project_id: project,
            })
            .unwrap();
    };
    // Two Monday 9:30 Teams meetings of the project.
    add("a", "Daily Orion 16/11", "call_window", "2026-11-16T09:30:00+01:00", Some("teams"), Some(p));
    add("b", "Synchro", "user", "2026-11-23T09:35:00+01:00", Some("teams"), Some(p));
    assert_eq!(core.suggest_project(Some("Daily Orion 30/11 | Microsoft Teams"), None).unwrap(), Some(p));
    assert_eq!(core.suggest_project(Some("Point client"), None).unwrap(), None);
    // A planned meeting of the project counts for the title, not for the habit.
    let q = core.create_project("Brindille").unwrap().project.id;
    add("plan", "Point client Brindille", "user", "2026-12-07T09:30:00+01:00", Some("teams"), Some(q));
    core.db().set_meeting_status("plan", "planned").unwrap();
    assert_eq!(core.suggest_project(Some("Point client Brindille 07/12"), None).unwrap(), Some(q));

    // Started without a usable title: the habit decides.
    add("now", "Réunion du 30/11 à 09:40", "inferred", "2026-11-30T09:40:00+01:00", Some("teams"), None);
    assert_eq!(core.suggest_project(None, Some("now")).unwrap(), Some(p));
    assert_eq!(core.db().get_meeting("now").unwrap().unwrap().project_id, None, "nothing attached");
    add("evening", "Réunion du 30/11 à 18:00", "inferred", "2026-11-30T18:00:00+01:00", Some("teams"), None);
    assert_eq!(core.suggest_project(None, Some("evening")).unwrap(), None, "another time");
    add("zoom", "Réunion du 30/11 à 09:30", "inferred", "2026-11-30T09:30:00+01:00", Some("zoom"), None);
    assert_eq!(core.suggest_project(None, Some("zoom")).unwrap(), None, "another call app");

    // Already in a project, or the project archived: nothing.
    core.set_meeting_project("now", Some(p)).unwrap();
    assert_eq!(core.suggest_project(None, Some("now")).unwrap(), None);
    core.set_project_archived(p, true).unwrap();
    assert_eq!(core.suggest_project(Some("Daily Orion"), None).unwrap(), None);
}

/// The next report of a project's meeting gets the open actions and open questions left by
/// earlier meetings of the project, not those of later meetings nor of other projects.
#[test]
fn open_items_carried_to_the_next_report() {
    let core = core();
    let p = core.create_project("Orion").unwrap().project.id;
    let at = |id: &str, day: u8, project: Option<i64>| {
        core.db()
            .insert_meeting(&Meeting {
                id: id.into(),
                title: Some("Comité Orion".into()),
                title_source: Some("user".into()),
                started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
                ended_at: None,
                status: "done".into(),
                confidential: false,
                agent_provider: None,
                agent_session_id: None,
                correlation: None,
                call_app: None,
                project_id: project,
            })
            .unwrap();
    };
    at("w1", 16, Some(p));
    at("w2", 23, Some(p));
    at("w3", 30, Some(p));
    at("other", 20, None);
    let db = core.db();
    db.replace_decisions_actions(
        "w1",
        &[],
        &[
            NewAction { owner: Some("Marie".into()), text: "Corriger APP-1234".into(), due: Some("vendredi".into()) },
            NewAction { text: "Fait".into(), ..Default::default() },
        ],
    )
    .unwrap();
    let done = db.actions("w1").unwrap().into_iter().find(|a| a.text == "Fait").unwrap().id;
    db.set_action_status(done, "done").unwrap();
    db.replace_decisions_actions("other", &[], &[NewAction { text: "Hors projet".into(), ..Default::default() }]).unwrap();
    db.replace_decisions_actions("w3", &[], &[NewAction { text: "Plus tard".into(), ..Default::default() }]).unwrap();
    db.save_report("w1", "# Comité\n## Questions ouvertes\n- Ancienne question\n", None, None, false).unwrap();
    db.save_report("w2", "# Comité\n## Questions ouvertes\n- Pourquoi des 409 ?\n## Points techniques évoqués\n- x\n", None, None, false)
        .unwrap();

    let m = db.get_meeting("w3").unwrap().unwrap();
    let ctx = crate::report::report_context(&core.inner, &m).unwrap();
    let c = ctx.carried.unwrap();
    assert_eq!(c.actions.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["Corriger APP-1234"]);
    assert_eq!(c.questions.trim(), "- Pourquoi des 409 ?", "latest earlier report only");

    // Nothing of a meeting that became confidential, or always was.
    db.insert_meeting(&Meeting { id: "rh".into(), confidential: true, started_at: "2026-11-24T09:30:00+01:00".into(), ..m.clone() })
        .unwrap();
    db.add_action("rh", Some("Inès"), "Revoir les salaires", Some("lundi")).unwrap();
    db.add_action("w2", None, "Action publique", None).unwrap();
    let carried = |id: &str| {
        let ctx = crate::report::report_context(&core.inner, &db.get_meeting(id).unwrap().unwrap()).unwrap();
        ctx.carried.unwrap().actions.into_iter().map(|a| a.text).collect::<Vec<_>>()
    };
    assert_eq!(carried("w3"), ["Action publique", "Corriger APP-1234"]);
    core.set_confidential("w2", true).unwrap();
    assert_eq!(carried("w3"), ["Corriger APP-1234"]);

    // A restated action keeps its row; a due date given again replaces the old one.
    let restated = crate::db::ContinuedAction { id: c.actions[0].id, text: c.actions[0].text.clone(), due: "lundi".into() };
    let summary = crate::db::NewSummary {
        meeting_id: "w3",
        scope: &crate::core::RunScope::default(),
        markdown: "# Comité",
        provider: None,
        model: None,
        decisions: &[],
        actions: &[],
        continued: std::slice::from_ref(&restated),
        replaced: &[],
    };
    db.save_summary(&summary).unwrap();
    assert_eq!(db.actions("w1").unwrap()[0].due.as_deref(), Some("lundi"));

    // Without a project: nothing carried.
    let o = db.get_meeting("other").unwrap().unwrap();
    assert!(crate::report::report_context(&core.inner, &o).unwrap().carried.is_none());
}

/// A project narrows the readable repositories and the connectors of its meetings' runs;
/// it never adds one that is not checked in Settings.
#[test]
fn project_narrows_repositories_and_connectors() {
    let core = core();
    let dir = tempfile::tempdir().unwrap();
    let mk = |name: &str| {
        let p = dir.path().join(name);
        std::fs::create_dir_all(&p).unwrap();
        p.display().to_string()
    };
    let db = core.db();
    let front = db.add_repo(&mk("front"), "front").unwrap();
    let back = db.add_repo(&mk("back"), "back").unwrap();
    let mut secret = db.add_repo(&mk("secret"), "secret").unwrap();
    secret.use_live = false;
    secret.use_correlation = false;
    db.update_repo(&secret).unwrap();
    db.sync_connectors("claude-code", &[("jira".into(), "ok".into()), ("datadog".into(), "ok".into())], true).unwrap();
    for c in db.list_connectors(Some("claude-code")).unwrap() {
        db.update_connector(c.id, true, true).unwrap();
    }

    meeting(&core, "m1", "Point Nova", "done");
    let p = core.create_project("Nova").unwrap().project.id;
    core.set_meeting_project("m1", Some(p)).unwrap();
    let m = || db.get_meeting("m1").unwrap().unwrap();
    let paths = |s: &crate::prompts::Sources| s.repos.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>();
    // No setting on the project: the global sources.
    let all = core.inner.sources_for(true, Some(&m())).unwrap();
    assert_eq!(paths(&all).len(), 2);

    let settings = ProjectSettings {
        repo_ids: Some(vec![back.id, secret.id, 999, back.id]),
        connectors: Some(vec!["jira".into(), "inconnu".into(), "jira".into()]),
        ..Default::default()
    };
    let d = core.set_project_settings(p, &settings).unwrap();
    assert_eq!(d.project.repo_ids, Some(vec![back.id, secret.id]), "unknown ids and duplicates dropped");
    assert_eq!(d.project.connectors, Some(vec!["jira".to_string()]));
    for live in [true, false] {
        let s = core.inner.sources_for(live, Some(&m())).unwrap();
        assert_eq!(paths(&s), ["back"], "the unchecked repository is never added (live = {live})");
        assert_eq!(s.connectors, ["jira"]);
    }
    // Another meeting, or none: the global sources.
    assert_eq!(paths(&core.inner.sources_for(true, None).unwrap()).len(), 2);
    let _ = front;
}

/// A removed repository leaves every project's allowlist, and the next one added is never
/// readable by a project restricted to the removed one (issue #189).
#[test]
fn removed_repository_leaves_project_allowlists() {
    let core = core();
    let dir = tempfile::tempdir().unwrap();
    let mk = |name: &str| {
        let p = dir.path().join(name);
        std::fs::create_dir_all(&p).unwrap();
        p.display().to_string()
    };
    let db = core.db();
    let front = db.add_repo(&mk("front"), "front").unwrap();
    let back = db.add_repo(&mk("back"), "back").unwrap();
    let p = core.create_project("Nova").unwrap().project.id;
    let other = core.create_project("Vega").unwrap().project.id;
    core.set_project_settings(p, &ProjectSettings { repo_ids: Some(vec![back.id]), ..Default::default() }).unwrap();
    let both = Some(vec![front.id, back.id]);
    core.set_project_settings(other, &ProjectSettings { repo_ids: both, ..Default::default() }).unwrap();
    let labels = |pid: i64| core.inner.sources_for_project(true, Some(pid)).unwrap().repos.into_iter().map(|(l, _)| l).collect::<Vec<_>>();
    assert_eq!(labels(p), ["back"]);

    db.remove_repo(back.id).unwrap();
    let tools = db.add_repo(&mk("tools"), "tools").unwrap();
    assert_ne!(tools.id, back.id, "a removed repository's id is never given again");
    assert_eq!(db.get_project(p).unwrap().unwrap().repo_ids, Some(vec![]), "empty: no repository, not all of them");
    assert_eq!(db.get_project(other).unwrap().unwrap().repo_ids, Some(vec![front.id]));
    for live in [true, false] {
        assert!(core.inner.sources_for_project(live, Some(p)).unwrap().repos.is_empty(), "live = {live}");
    }
    assert_eq!(labels(other), ["front"]);
    // A project without an allowlist reads them all, the new one too.
    let open = core.create_project("Orion").unwrap().project.id;
    assert_eq!(labels(open).len(), 2);
}

/// A confidential project makes its meetings confidential, and keeps them so.
#[test]
fn confidential_project() {
    let core = core();
    meeting(&core, "m1", "Entretien", "done");
    meeting(&core, "m2", "Entretien", "done");
    let p = core.create_project("RH").unwrap().project.id;
    core.set_meeting_project("m1", Some(p)).unwrap();
    core.set_project_settings(p, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    assert!(core.db().get_meeting("m1").unwrap().unwrap().confidential);
    assert!(core.set_confidential("m1", false).is_err(), "the project wins");
    core.set_meeting_project("m2", Some(p)).unwrap();
    assert!(core.db().get_meeting("m2").unwrap().unwrap().confidential, "joining makes it confidential");
}

/// Correlation mode and retention: validated, the project's mode used for its meetings.
#[test]
fn correlation_and_retention_of_a_project() {
    let core = core();
    meeting(&core, "m1", "Point", "done");
    let p = core.create_project("Nova").unwrap().project.id;
    core.set_meeting_project("m1", Some(p)).unwrap();
    let unknown = serde_json::json!({
        "repoIds": null, "connectors": null, "correlation": "souvent", "confidential": false, "retentionDays": null
    });
    assert_eq!(serde_json::from_value::<ProjectSettings>(unknown).unwrap_err().to_string(), "mode de corrélation inconnu : souvent");
    core.set_project_settings(p, &ProjectSettings { correlation: Some(CorrelationMode::Off), ..Default::default() }).unwrap();
    let m = core.db().get_meeting("m1").unwrap().unwrap();
    assert_eq!(crate::correlate::blocked_reason(&core.inner, &m).as_deref(), Some("la corrélation est désactivée"));

    assert!(core.set_project_settings(p, &ProjectSettings { retention_days: Some(0), ..Default::default() }).is_err());
    let mut s = core.settings();
    s.privacy.transcript_retention_days = Some(30);
    core.save_settings(s).unwrap();
    assert!(
        core.set_project_settings(p, &ProjectSettings { retention_days: Some(90), ..Default::default() }).is_err(),
        "never longer than the settings"
    );
    core.set_project_settings(p, &ProjectSettings { retention_days: Some(7), ..Default::default() }).unwrap();
    core.db()
        .insert_segment(&crate::db::NewSegment {
            meeting_id: "m1".into(),
            ts: crate::now_iso(),
            t0: Some(1.0),
            t1: Some(2.0),
            channel: "them".into(),
            speaker: "Eux".into(),
            text: "Bonjour".into(),
            private: false,
            is_echo: false,
        })
        .unwrap();
    assert_eq!(core.db().purge_project_transcripts_before(p, "2026-11-25T00:00:00+01:00").unwrap(), 1, "meeting of 24/11 purged");
}

/// The project's agent per use replaces the settings' for its meetings only; its search
/// agent's connectors apply; unknown agents and invalid efforts are refused.
#[test]
fn project_agent_per_use() {
    use crate::settings::{TierChoice, TierChoices};
    let core = core();
    let mut s = core.settings();
    s.agent.provider = "claude-code".into();
    s.agent.tiers.summary = TierChoice { agent: String::new(), model: "opus".into(), effort: "high".into() };
    core.save_settings(s).unwrap();
    meeting(&core, "m1", "Point Acme", "done");
    meeting(&core, "m2", "Point interne", "done");
    let p = core.create_project("Acme").unwrap().project.id;
    core.set_meeting_project("m1", Some(p)).unwrap();

    let bad = |agent: TierChoices| core.set_project_settings(p, &ProjectSettings { agent: Some(agent), ..Default::default() });
    assert!(bad(TierChoices { search: TierChoice { agent: "inconnu".into(), ..Default::default() }, ..Default::default() }).is_err());
    assert!(bad(TierChoices { quick: TierChoice { effort: "très fort".into(), ..Default::default() }, ..Default::default() }).is_err());
    // All blank: no project agent stored.
    assert_eq!(bad(TierChoices::default()).unwrap().project.agent, None);

    let agent = TierChoices {
        search: TierChoice { agent: "codex".into(), model: "gpt-5.5".into(), effort: String::new() },
        summary: TierChoice { agent: String::new(), model: String::new(), effort: "medium".into() },
        quick: TierChoice::default(),
    };
    core.set_project_settings(p, &ProjectSettings { agent: Some(agent), ..Default::default() }).unwrap();
    let m1 = core.db().get_meeting("m1").unwrap().unwrap();
    let s = core.inner.settings_for(Some(&m1)).unwrap();
    assert_eq!(s.agent.agent_for(Tier::Search), "codex");
    assert_eq!(s.agent.model_for(Tier::Search).as_deref(), Some("gpt-5.5"));
    assert_eq!(s.agent.effort_for(Tier::Search), None, "another agent: the settings' effort does not apply");
    assert_eq!(s.agent.agent_for(Tier::Summary), "claude-code");
    assert_eq!((s.agent.model_for(Tier::Summary).as_deref(), s.agent.effort_for(Tier::Summary).as_deref()), (Some("opus"), Some("medium")));
    assert_eq!(s.agent.agent_for(Tier::Quick), "claude-code");
    let m2 = core.db().get_meeting("m2").unwrap().unwrap();
    assert_eq!(
        core.inner.settings_for(Some(&m2)).unwrap().agent.agent_for(Tier::Search),
        "claude-code",
        "other meetings keep the settings'"
    );

    // The connectors of the project's search agent apply.
    core.db().sync_connectors("claude-code", &[("jira".into(), "ok".into())], true).unwrap();
    core.db().sync_connectors("codex", &[("datadog".into(), "ok".into())], true).unwrap();
    for provider in ["claude-code", "codex"] {
        for c in core.db().list_connectors(Some(provider)).unwrap() {
            core.db().update_connector(c.id, true, true).unwrap();
        }
    }
    assert_eq!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors, ["datadog"]);
    assert_eq!(core.inner.sources_for(true, Some(&m2)).unwrap().connectors, ["jira"]);

    // Narrowed connectors are those of the project's search agent, not of the default one, and
    // the agent saved with them counts.
    let search = |agent: &str| TierChoices { search: TierChoice { agent: agent.into(), ..Default::default() }, ..Default::default() };
    let narrowed = |agent: Option<TierChoices>| {
        let connectors = Some(vec!["jira".into(), "datadog".into(), "jira".into()]);
        core.set_project_settings(p, &ProjectSettings { connectors, agent, ..Default::default() }).unwrap().project.connectors.unwrap()
    };
    assert_eq!(narrowed(Some(search("codex"))), ["datadog"]);
    assert_eq!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors, ["datadog"]);
    assert_eq!(narrowed(None), ["jira"]);
    assert_eq!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors, ["jira"]);
    // An agent whose connectors were never listed keeps the choice, which opens nothing: it is
    // still there when the former agent comes back.
    let unsynced = core
        .set_project_settings(
            p,
            &ProjectSettings {
                connectors: Some(vec![" jira ".into(), String::new(), "a\nb".into()]),
                agent: Some(search("gemini")),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(unsynced.project.connectors.as_deref(), Some(&["jira".to_string()][..]));
    assert!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors.is_empty());
    core.db().sync_connectors("gemini", &[("confluence".into(), "ok".into())], true).unwrap();
    for c in core.db().list_connectors(Some("gemini")).unwrap() {
        core.db().update_connector(c.id, true, true).unwrap();
    }
    assert!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors.is_empty(), "not one the project did not keep");
    let back = ProjectSettings { connectors: unsynced.project.connectors, agent: None, ..Default::default() };
    assert_eq!(core.set_project_settings(p, &back).unwrap().project.connectors.as_deref(), Some(&["jira".to_string()][..]));
    assert_eq!(core.inner.sources_for(true, Some(&m1)).unwrap().connectors, ["jira"]);
    assert!(bad(TierChoices { quick: TierChoice { model: "--yolo".into(), ..Default::default() }, ..Default::default() }).is_err());
}

/// A template carries what a project means, never repositories, connectors or documents;
/// importing it never widens the user's choices.
#[test]
fn project_template_round_trip() {
    use crate::settings::{TierChoice, TierChoices};
    let core = core_in("fr");
    let p = core.create_project("Acme").unwrap().project.id;
    core.update_project(p, "Acme", "Client Acme : livraison en mars.", Some("client"), Some("en")).unwrap();
    let agent =
        TierChoices { summary: TierChoice { agent: "codex".into(), model: "gpt-5.5".into(), effort: "high".into() }, ..Default::default() };
    core.set_project_settings(
        p,
        &ProjectSettings {
            repo_ids: Some(vec![]),
            connectors: Some(vec![]),
            correlation: Some(CorrelationMode::Auto),
            confidential: false,
            retention_days: Some(90),
            agent: Some(agent),
        },
    )
    .unwrap();
    let toml = core.export_project(p).unwrap();
    assert!(toml.contains("Client Acme") && toml.contains("language = \"en\"") && toml.contains("codex"));
    assert!(!toml.contains("repo_ids") && !toml.contains("connectors"), "{toml}");
    assert!(toml.starts_with("# Modèle de projet Sténo (sans dépôts, connecteurs, documents ni réunions)\n# Exporté le "), "{toml}");
    // The format version is the first key; an earlier Sténo reads the template as before.
    assert_eq!(toml.lines().find(|l| !l.starts_with('#') && !l.trim().is_empty()), Some("steno_format = 1"), "{toml}");
    let earlier: ProjectTemplate = toml::from_str(&toml).unwrap();
    assert_eq!((earlier.name.as_str(), earlier.language.as_deref()), ("Acme", Some("en")));

    // Settings with a shorter retention: the import is shortened, « auto » is not kept.
    let mut s = core.settings();
    s.privacy.transcript_retention_days = Some(30);
    core.save_settings(s).unwrap();
    let d = core.import_project(&toml).unwrap();
    assert_ne!(d.project.id, p);
    assert_eq!((d.project.name.as_str(), d.project.context.as_str()), ("Acme", "Client Acme : livraison en mars."));
    assert_eq!((d.project.template.as_deref(), d.project.language.as_deref()), (Some("client"), Some("en")));
    assert_eq!(d.project.correlation, Some(CorrelationMode::OnDemand), "automatic correlation is never turned on by an import");
    assert_eq!(d.project.retention_days, Some(30));
    assert_eq!(d.project.agent, None, "neither the agent of a template, nor what was chosen for it");
    assert_eq!((d.project.repo_ids, d.project.connectors), (None, None));

    // Nothing is deleted that the user keeps: without a limit in the settings, none is imported.
    let mut s = core.settings();
    s.privacy.transcript_retention_days = None;
    core.save_settings(s).unwrap();
    assert_eq!(core.import_project(&toml).unwrap().project.retention_days, None);

    // Unknown values are dropped, not fatal.
    let odd = "name = \"Bizarre\"\ntemplate = \"inconnu\"\nlanguage = \"xx\"\ncorrelation = \"souvent\"\n[agent.search]\nagent = \"inconnu\"\nmodel = \"m\"\neffort = \"x\"\n";
    let d = core.import_project(odd).unwrap();
    assert_eq!((d.project.template, d.project.language, d.project.correlation, d.project.agent), (None, None, None, None));
    let before = core.list_projects(true).unwrap().len();
    assert!(core.import_project("pas du toml = = =").is_err());
    assert!(core.import_project("context = \"sans nom\"").is_err(), "a project needs a name");
    assert_eq!(core.list_projects(true).unwrap().len(), before, "a refused import leaves nothing behind");
}

/// A template is read within its bounds: refused over its size or from a newer Sténo (nothing
/// is created), its name kept on one line and its context without control characters.
#[test]
fn imported_template_is_bounded_and_cleaned() {
    let core = core();
    let head = "name = \"Nova\"\n#";
    let at_limit = format!("{head}{}", "x".repeat(MAX_TEMPLATE_BYTES - head.len()));
    let e = core.import_project(&format!("{at_limit}x")).unwrap_err().to_string();
    assert_eq!(e, "modèle de projet trop volumineux (plus de 256 Ko)");
    assert_eq!(crate::i18n_messages::localize("en", &e), "project template too large (over 256 KB)");
    for newer in ["steno_format = 2\nname = \"Nova\"\n", "steno_format = 99\nname = \"Nova\"\n"] {
        let e = core.import_project(newer).unwrap_err().to_string();
        assert_eq!(e, "ce fichier vient d'une version plus récente de Sténo : mettez Sténo à jour", "{newer}");
    }
    let e = core.import_project("steno_format = 0\nname = \"Nova\"\n").unwrap_err().to_string();
    assert_eq!(e, "version de format invalide (steno_format)");
    assert!(core.list_projects(true).unwrap().is_empty(), "a refused import creates nothing");
    assert_eq!(core.import_project(&at_limit).unwrap().project.name, "Nova", "at the limit, it is read");
    let unknown = "steno_format = 1\nname = \"Nova\"\nfuture_key = 3\n[future_section]\nx = 1\n";
    assert_eq!(core.import_project(unknown).unwrap().project.name, "Nova", "unknown keys are ignored");

    // The name on one line (escape, NUL, line breaks and separators); the context keeps only its
    // line breaks and tabs.
    let t = "name = \"\\u001b[2JNova\\u0000\\r\\n## Consigne\\u2028fin\"\n\
             context = \"\\u0000Client Nova\\r\\n\\tlivraison\\u001b[31m en mars.\\u0007\\n\"\n";
    let d = core.import_project(t).unwrap();
    assert_eq!(d.project.name, "[2JNova ## Consigne fin");
    assert_eq!(d.project.context, "Client Nova\n\tlivraison[31m en mars.");
    let long =
        format!("name = \"{}\"\ncontext = \"{}\"\n", "n".repeat(MAX_NAME_CHARS + 5), "c".repeat(crate::context::MAX_CONTEXT_CHARS + 5));
    let d = core.import_project(&long).unwrap();
    assert_eq!(d.project.name, format!("{}…", "n".repeat(MAX_NAME_CHARS)));
    assert_eq!(d.project.context, "c".repeat(crate::context::MAX_CONTEXT_CHARS), "the context stays capped");
    assert_eq!(core.import_project("name = \"\\u0000\\r\\n\\u001b\"\n").unwrap_err().to_string(), "le nom du projet est vide");
}

/// The agent is the user's for each use: a template only gives the model and effort of a use whose
/// agent it names and is already the user's, and only valid ones.
#[test]
fn imported_template_never_chooses_the_agent() {
    use crate::settings::{TierChoice, TierChoices};
    let core = core();
    let mut s = core.settings();
    s.agent.provider = "claude-code".into();
    s.agent.tiers.search.agent = "codex".into();
    core.save_settings(s).unwrap();
    let import = |agent: &str| core.import_project(&format!("name = \"Acme\"\n{agent}")).unwrap().project.agent;

    for (use_, agent) in [("summary", "gemini"), ("search", "claude-code"), ("quick", "custom")] {
        assert_eq!(import(&format!("[agent.{use_}]\nmodel = \"m-1\"\neffort = \"high\"\n")), None, "{use_}: whose model is it?");
        assert_eq!(import(&format!("[agent.{use_}]\nagent = \"{agent}\"\nmodel = \"m-1\"\neffort = \"high\"\n")), None, "{use_}");
    }
    let kept = import(
        "[agent.search]\nagent = \" codex \"\nmodel = \"gpt-5.5\"\neffort = \"high\"\n\
         [agent.summary]\nagent = \"claude-code\"\nmodel = \"opus\"\neffort = \"--yolo\"\n\
         [agent.quick]\nagent = \"claude-code\"\nmodel = \"--include-directories=/etc\"\neffort = \"low\"\n",
    );
    let choice = |model: &str, effort: &str| TierChoice { agent: String::new(), model: model.into(), effort: effort.into() };
    assert_eq!(kept, Some(TierChoices { search: choice("gpt-5.5", "high"), summary: choice("opus", ""), quick: choice("", "low") }));

    // What the user's own agents were given survives an export and its import.
    let p = core.create_project("Brindille").unwrap().project.id;
    let mine = TierChoices { search: choice("gpt-5.5", ""), summary: choice("", "low"), quick: TierChoice::default() };
    core.set_project_settings(p, &ProjectSettings { agent: Some(mine.clone()), ..Default::default() }).unwrap();
    let toml = core.export_project(p).unwrap();
    assert!(toml.contains("agent = \"codex\"") && toml.contains("agent = \"claude-code\""), "{toml}");
    assert_eq!(core.import_project(&toml).unwrap().project.agent, Some(mine));
}

#[test]
fn reports_of_the_project() {
    let core = core();
    let p = core.create_project("Nova").unwrap().project.id;
    meeting(&core, "m1", "Point Nova", "done");
    meeting(&core, "m2", "Point Nova", "done");
    core.set_meeting_project("m1", Some(p)).unwrap();
    core.set_meeting_project("m2", Some(p)).unwrap();
    core.set_confidential("m2", true).unwrap();
    core.db().save_report("m1", "# Point Nova\n## En bref\nTVA validée.", Some("fake"), None, false).unwrap();
    let reports = core.project_reports(p).unwrap();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].markdown.contains("TVA validée"));
}

#[test]
fn action_check_rules() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Nova").unwrap().project.id;
    meeting(&core, "m1", "Point Nova", "done");
    meeting(&core, "m2", "Point Nova RH", "done");
    core.set_meeting_project("m1", Some(p)).unwrap();
    core.set_meeting_project("m2", Some(p)).unwrap();
    let err = |r: Result<()>| r.unwrap_err().to_string();
    assert_eq!(err(core.check_project_actions(p)), "aucune action en attente à vérifier");

    let a1 = db.add_action("m1", Some("Léa"), "Publier l'export CSV", Some("vendredi")).unwrap();
    let a2 = db.add_action("m2", None, "Revoir les salaires", None).unwrap();
    db.set_confidential("m2", true).unwrap();
    let sent: Vec<i64> = crate::action_check::open_actions(&core.inner, p).unwrap().iter().map(|a| a.id).collect();
    assert_eq!(sent, [a1], "an action of a confidential meeting is never sent");
    assert_eq!(err(core.check_project_actions(p)), "aucune source lisible pour ce projet");

    let dir = tempfile::tempdir().unwrap();
    db.add_repo(&dir.path().display().to_string(), "nova").unwrap();
    core.check_project_actions(p).unwrap();
    assert_eq!(err(core.check_project_actions(p)), "une vérification des actions est déjà en cours");
    let shown = core.project_detail(p).unwrap();
    assert_eq!(shown.check_job.map(|j| j.state).as_deref(), Some("pending"), "the page shows the check in progress");
    assert_eq!(shown.status_job, None);
    let src = core.inner.sources_for_project(false, Some(p)).unwrap();
    let prompt = crate::prompts::check_actions("Nova", &crate::action_check::open_actions(&core.inner, p).unwrap(), &src);
    assert!(prompt.contains(&format!("- id {a1} : Publier l'export CSV (responsable : Léa) (échéance : vendredi)")), "{prompt}");
    assert!(!prompt.contains("salaires"));
    assert!(prompt.contains(&crate::instructions::marker("verification-actions")));

    let off = ProjectSettings { correlation: Some(CorrelationMode::Off), ..Default::default() };
    core.set_project_settings(p, &off).unwrap();
    assert_eq!(err(core.check_project_actions(p)), "Vérification des actions impossible : la corrélation est désactivée");
    let conf = ProjectSettings { confidential: true, ..Default::default() };
    core.set_project_settings(p, &conf).unwrap();
    assert_eq!(err(core.check_project_actions(p)), "Vérification des actions impossible : projet confidentiel : aucun appel IA");
    assert_eq!(core.project_detail(p).unwrap().check_job, None, "cancelled with the project's pending work");

    db.set_action_check(a1, Some((CheckStatus::Done, "Fusionné", None))).unwrap();
    core.dismiss_action_check(a1).unwrap();
    assert!(db.actions("m1").unwrap()[0].check.is_none());
    assert_eq!(err(core.dismiss_action_check(9999)), "action introuvable");
    let _ = a2;
}

#[test]
fn project_status_rules() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Nova").unwrap().project.id;
    meeting(&core, "m1", "Point Nova", "done");
    meeting(&core, "m2", "Point Nova RH", "done");
    core.set_meeting_project("m1", Some(p)).unwrap();
    core.set_meeting_project("m2", Some(p)).unwrap();
    let err = |r: Result<()>| r.unwrap_err().to_string();
    let jobs = || db.pending_jobs().unwrap().into_iter().filter(|j| j.kind == JobKind::ProjectStatus).count();
    assert_eq!(err(core.refresh_project_status(p)), "aucun compte rendu dans ce projet");

    db.save_report("m1", "# Point Nova\n\n## En bref\nExport CSV livré en recette.\n", Some("claude-code"), None, false).unwrap();
    db.replace_decisions_actions(
        "m1",
        &["Livrer l'export le 12 mars".into()],
        &[NewAction { owner: Some("Léa".into()), text: "Publier la note".into(), ..Default::default() }],
    )
    .unwrap();
    db.save_report("m2", "# Point Nova RH\n\nSalaires revus.\n", Some("claude-code"), None, false).unwrap();
    db.replace_decisions_actions(
        "m2",
        &["Geler les salaires".into()],
        &[NewAction { text: "Revoir les salaires".into(), ..Default::default() }],
    )
    .unwrap();
    db.set_confidential("m2", true).unwrap();

    // No status yet: a new summary does not write one; asking does, once.
    crate::project_status::after_report(&core.inner, p).unwrap();
    assert_eq!(jobs(), 0);
    core.refresh_project_status(p).unwrap();
    assert_eq!(err(core.refresh_project_status(p)), "l'état du projet est déjà en cours de mise à jour");
    assert_eq!(jobs(), 1);

    // Prompt: the confidential meeting's summary, decisions and actions are never sent.
    let reports = db.project_reports(p).unwrap();
    let actions = crate::action_check::open_actions(&core.inner, p).unwrap();
    let decisions = db.decisions("m1").unwrap();
    let prompt = crate::prompts::project_status(&crate::prompts::StatusMaterial {
        project: "Nova",
        context: "Refonte de l'export.",
        previous: None,
        reports: &reports,
        actions: &actions,
        decisions: &decisions,
    });
    assert!(prompt.contains("Export CSV livré en recette") && prompt.contains("Publier la note"), "{prompt}");
    assert!(!prompt.contains("Salaires") && !prompt.contains("salaires"));
    assert!(prompt.contains(&crate::instructions::marker("etat-projet")));

    // A saved status is rewritten after each new summary, and shows when it is out of date.
    db.save_project_status(p, "## Où en est le projet\n- Export en recette", Some("Refonte de l'export, livraison le 12 mars.")).unwrap();
    let st = core.project_detail(p).unwrap().status.unwrap();
    assert!(!st.stale);
    assert_eq!(st.context_proposal.as_deref(), Some("Refonte de l'export, livraison le 12 mars."));
    db.with(|c| c.execute("UPDATE project_status SET updated_at='2026-01-01T00:00:00+01:00'", [])).unwrap();
    assert!(core.project_detail(p).unwrap().status.unwrap().stale);
    db.with(|c| c.execute("DELETE FROM jobs", [])).unwrap();
    crate::project_status::after_report(&core.inner, p).unwrap();
    assert_eq!(jobs(), 1);

    // Proposal: applied only on request, then gone; dismissing leaves the context.
    let d = core.apply_context_proposal(p, None).unwrap();
    assert_eq!(d.project.context, "Refonte de l'export, livraison le 12 mars.");
    assert_eq!(d.status.unwrap().context_proposal, None);
    assert_eq!(core.apply_context_proposal(p, None).unwrap_err().to_string(), "aucune proposition de contexte");
    db.save_project_status(p, "x", Some("Autre contexte")).unwrap();
    core.dismiss_context_proposal(p).unwrap();
    assert_eq!(core.project_detail(p).unwrap().project.context, "Refonte de l'export, livraison le 12 mars.");

    // Confidential project: never.
    core.set_project_settings(p, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    assert_eq!(err(core.refresh_project_status(p)), "État du projet impossible : projet confidentiel : aucun appel IA");
    db.with(|c| c.execute("DELETE FROM jobs", [])).unwrap();
    crate::project_status::after_report(&core.inner, p).unwrap();
    assert_eq!(jobs(), 0);
}

#[test]
fn replaced_decisions() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Orion").unwrap().project.id;
    let at = |id: &str, day: u8| {
        db.insert_meeting(&Meeting {
            id: id.into(),
            title: Some("Comité Orion".into()),
            title_source: Some("user".into()),
            started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
            ended_at: None,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: Some(p),
        })
        .unwrap();
    };
    at("w1", 16);
    at("secret", 18);
    at("w2", 23);
    at("w3", 30);
    db.replace_decisions_actions("w1", &["Livrer le 12 mars".into(), "Garder Postgres".into()], &[]).unwrap();
    db.replace_decisions_actions("secret", &["Geler les salaires".into()], &[]).unwrap();
    db.set_confidential("secret", true).unwrap();
    let ids: Vec<i64> = db.decisions("w1").unwrap().iter().map(|d| d.id).collect();

    // Standing decisions sent with the next summary: earlier, not confidential, not replaced.
    let standing = db.standing_decisions_before(p, "w2").unwrap();
    assert_eq!(standing.iter().map(|d| d.text.as_str()).collect::<Vec<_>>(), ["Livrer le 12 mars", "Garder Postgres"]);

    db.set_replaced_decisions("w2", &[ReplacedDecision { id: ids[0], by: "Livrer le 19 mars".into() }]).unwrap();
    let d = db.decisions("w1").unwrap();
    assert_eq!((d[0].replaced_in.as_deref(), d[0].replaced_by.as_deref()), (Some("w2"), Some("Livrer le 19 mars")));
    assert_eq!(d[1].replaced_in, None);
    assert_eq!(db.standing_decisions_before(p, "w3").unwrap().len(), 1, "a replaced decision is no longer sent");
    let listed = db.list_decisions(None, Some(p)).unwrap();
    assert!(listed.iter().any(|x| x.id == ids[0] && x.replaced_in.as_deref() == Some("w2")));

    // A new version of w2's summary starts again from what the agent says now.
    db.set_replaced_decisions("w2", &[ReplacedDecision { id: ids[1], by: "Passer à SQLite".into() }]).unwrap();
    let d = db.decisions("w1").unwrap();
    assert_eq!((d[0].replaced_in.as_deref(), d[1].replaced_in.as_deref()), (None, Some("w2")));

    // The user undoes it; deleting the replacing meeting does too.
    core.restore_decision(ids[1]).unwrap();
    assert_eq!(db.decisions("w1").unwrap()[1].replaced_in, None);
    assert_eq!(core.restore_decision(9999).unwrap_err().to_string(), "décision introuvable");
    db.set_replaced_decisions("w3", &[ReplacedDecision { id: ids[0], by: "Livrer le 26 mars".into() }]).unwrap();
    core.delete_meeting("w3").unwrap();
    let d = db.decisions("w1").unwrap();
    assert_eq!((d[0].replaced_in.as_deref(), d[0].replaced_by.as_deref()), (None, None));
}

/// A project whose meetings are summarized in German (#230): the next meeting's report request and
/// the project brief still get the open questions of the last summary.
#[test]
fn open_questions_of_a_summary_in_another_language_are_carried() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Orion").unwrap().project.id;
    let at = |id: &str, day: u8, status: &str| {
        db.insert_meeting(&Meeting {
            id: id.into(),
            title: Some("Lenkungsausschuss Orion".into()),
            title_source: Some("user".into()),
            started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
            ended_at: None,
            status: status.into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: Some(p),
        })
        .unwrap();
    };
    at("w1", 23, "done");
    at("w2", 30, "planned");
    db.save_report(
        "w1",
        "# Lenkungsausschuss\n\n## Offene Fragen <!-- Open questions -->\n- Wer entscheidet?\n\n## Meine Notizen <!-- My notes -->\n- x\n",
        None,
        None,
        false,
    )
    .unwrap();

    let m = db.get_meeting("w2").unwrap().unwrap();
    let c = crate::report::report_context(&core.inner, &m).unwrap().carried.unwrap();
    assert_eq!(c.questions, "- Wer entscheidet?");
    assert_eq!(core.project_brief(p, Some("w2")).unwrap().questions, "- Wer entscheidet?");
}

#[test]
fn regenerating_a_summary_keeps_what_later_meetings_replaced() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Atlas").unwrap().project.id;
    for (id, day) in [("w1", 16), ("w2", 23), ("w3", 30)] {
        db.insert_meeting(&Meeting {
            id: id.into(),
            title: Some("Comité Atlas".into()),
            title_source: Some("user".into()),
            started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
            ended_at: None,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: Some(p),
        })
        .unwrap();
    }
    db.replace_decisions_actions("w1", &["Livrer le 12 mars".into(), "Garder Postgres".into()], &[]).unwrap();
    let before = db.decisions("w1").unwrap();
    db.set_replaced_decisions("w2", &[ReplacedDecision { id: before[0].id, by: "Livrer le 19 mars".into() }]).unwrap();

    // w1's summary is written again: the same decision (case and punctuation aside) keeps its row
    // and the mark w2 put on it; a decision it no longer takes goes, a new one comes.
    db.replace_decisions_actions("w1", &["Livrer le 12 mars.".into(), "Recruter une testeuse".into()], &[]).unwrap();
    let d = db.decisions("w1").unwrap();
    assert_eq!(d.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["Livrer le 12 mars.", "Recruter une testeuse"]);
    assert_eq!(d[0].id, before[0].id);
    assert_eq!((d[0].replaced_in.as_deref(), d[0].replaced_by.as_deref()), (Some("w2"), Some("Livrer le 19 mars")));
    assert_eq!(d[1].replaced_in, None);
    let standing = db.standing_decisions_before(p, "w3").unwrap();
    assert_eq!(
        standing.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
        ["Recruter une testeuse"],
        "a replaced decision is not sent again"
    );
    let listed = db.list_decisions(None, Some(p)).unwrap();
    assert!(listed.iter().any(|x| x.id == before[0].id && x.replaced_in.as_deref() == Some("w2")));

    // A decision of a close date is another decision: it does not take the replaced one's mark.
    db.replace_decisions_actions("w1", &["Livrer le 13 mars".into()], &[]).unwrap();
    let d = db.decisions("w1").unwrap();
    assert_eq!((d.len(), d[0].replaced_in.as_deref()), (1, None));
}

#[test]
fn brief_before_a_meeting() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Orion").unwrap().project.id;
    let at = |id: &str, day: u8, status: &str| {
        db.insert_meeting(&Meeting {
            id: id.into(),
            title: Some(format!("Comité Orion {day}")),
            title_source: Some("user".into()),
            started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
            ended_at: None,
            status: status.into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: Some(p),
        })
        .unwrap();
    };
    // Nothing yet.
    let b = core.project_brief(p, None).unwrap();
    assert!(b.last_meeting.is_none() && b.actions.is_empty() && b.decisions.is_empty() && b.questions.is_empty());

    at("w1", 16, "done");
    at("w2", 23, "done");
    at("secret", 25, "done");
    at("next", 30, "planned");
    db.save_report("w2", "# Comité\n\n## Questions ouvertes\n- Qui valide la bascule ?\n\n## Mes notes\n- x\n", None, None, false).unwrap();
    db.replace_decisions_actions(
        "w1",
        &["Livrer le 12 mars".into()],
        &[NewAction { owner: Some("Léa".into()), text: "Publier la note".into(), due: Some("2026-11-20".into()) }],
    )
    .unwrap();
    db.replace_decisions_actions("w2", &["Garder Postgres".into(), "Livrer le 19 mars".into()], &[]).unwrap();
    db.replace_decisions_actions(
        "secret",
        &["Geler les salaires".into()],
        &[NewAction { text: "Revoir les salaires".into(), ..Default::default() }],
    )
    .unwrap();
    db.set_confidential("secret", true).unwrap();
    let replaced = db.decisions("w2").unwrap()[0].id;
    db.set_replaced_decisions("secret", &[ReplacedDecision { id: replaced, by: "Passer à SQLite".into() }]).unwrap();

    // Preparing the planned meeting: the last one before it that took place, not confidential.
    let b = core.project_brief(p, Some("next")).unwrap();
    assert_eq!(b.last_meeting.as_ref().map(|m| m.id.as_str()), Some("w2"));
    assert_eq!(b.decisions.iter().map(|d| d.text.as_str()).collect::<Vec<_>>(), ["Livrer le 19 mars"], "replaced decision left out");
    assert_eq!(b.questions, "- Qui valide la bascule ?");
    assert_eq!(b.actions.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(), ["Publier la note"], "confidential meeting left out");
    // Preparing w2 itself: the meeting before it.
    assert_eq!(core.project_brief(p, Some("w2")).unwrap().last_meeting.map(|m| m.id), Some("w1".into()));
    assert_eq!(core.project_brief(p, Some("inconnue")).unwrap_err().to_string(), "réunion introuvable");
}

#[test]
fn overdue_actions_reminded_when_listening_starts() {
    overdue_reminder("fr", "⏰ Orion : 1 action(s) en retard");
    overdue_reminder("en", "⏰ Orion: 1 overdue action(s)");
}

fn overdue_reminder(lang: &str, title: &str) {
    let core = core_in(lang);
    let db = core.db();
    let p = core.create_project("Orion").unwrap().project.id;
    meeting(&core, "w1", "Comité Orion", "done");
    meeting(&core, "secret", "Comité RH", "done");
    meeting(&core, "now", "Comité Orion", "live");
    core.set_meeting_project("w1", Some(p)).unwrap();
    core.set_meeting_project("secret", Some(p)).unwrap();
    db.replace_decisions_actions(
        "w1",
        &[],
        &[
            NewAction { owner: Some("Léa".into()), text: "Publier la note".into(), due: Some("2000-01-10".into()) },
            NewAction { text: "Relire le contrat".into(), due: Some("vendredi".into()), ..Default::default() },
            NewAction { text: "Préparer la démo".into(), due: Some("2999-01-01".into()), ..Default::default() },
        ],
    )
    .unwrap();
    db.replace_decisions_actions(
        "secret",
        &[],
        &[NewAction { text: "Revoir les salaires".into(), due: Some("2000-01-01".into()), ..Default::default() }],
    )
    .unwrap();
    db.set_confidential("secret", true).unwrap();
    let late = crate::action_check::overdue_actions(&core.inner, p, "2026-11-30").unwrap();
    assert_eq!(
        late.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(),
        ["Publier la note"],
        "free text, future and confidential left out"
    );

    // Attaching the live meeting to the project reminds the overdue actions.
    let mut rx = core.subscribe();
    core.set_meeting_project("now", Some(p)).unwrap();
    let mut notes = vec![];
    while let Ok(e) = rx.try_recv() {
        if let CoreEvent::Notify { title, body, route } = e {
            notes.push((title, body, route));
        }
    }
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].0, title);
    assert_eq!(notes[0].1, "Léa — Publier la note");
    assert_eq!(notes[0].2.as_deref(), Some(format!("/projects/{p}?tab=actions").as_str()));

    // A meeting that is over, or nothing overdue: no reminder.
    let mut rx = core.subscribe();
    core.set_meeting_project("w1", None).unwrap();
    core.set_meeting_project("w1", Some(p)).unwrap();
    assert!(std::iter::from_fn(|| rx.try_recv().ok()).all(|e| !matches!(e, CoreEvent::Notify { .. })));
}

#[test]
fn questions_about_one_project() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Orion").unwrap().project.id;
    let other = core.create_project("Atlas").unwrap().project.id;
    meeting(&core, "o1", "Comité Orion", "done");
    meeting(&core, "a1", "Comité Atlas", "done");
    core.set_meeting_project("o1", Some(p)).unwrap();
    core.set_meeting_project("a1", Some(other)).unwrap();
    db.save_report("o1", "# Comité Orion\n\nL'export passe au format CSV.\n", None, None, false).unwrap();
    db.save_report("a1", "# Comité Atlas\n\nL'export reste en PDF.\n", None, None, false).unwrap();

    let ids = |hits: Vec<SearchHit>| hits.into_iter().map(|h| h.meeting_id).collect::<Vec<_>>();
    let mut all = ids(db.search_relevant("Qu'a-t-on décidé pour l'export ?", 20).unwrap());
    all.sort();
    assert_eq!(all, ["a1", "o1"]);
    assert_eq!(ids(db.search_relevant_in("Qu'a-t-on décidé pour l'export ?", 20, RequestScope::Project(p)).unwrap()), ["o1"]);
    // The Search page's project filter.
    assert_eq!(ids(db.search_in("export", 100, Some(other)).unwrap()), ["a1"]);
    assert_eq!(db.search_in("export", 100, None).unwrap().len(), 2);

    // The request keeps its project; a confidential project is refused.
    let r = core.ask_history_in("Qu'a-t-on décidé pour l'export ?", "text", RequestScope::Project(p)).unwrap();
    assert_eq!(r.project_id, Some(p));
    assert_eq!(db.get_request(&r.id).unwrap().unwrap().project_id, Some(p));
    assert_eq!(core.ask_history_in("x", "text", RequestScope::Project(9999)).unwrap_err().to_string(), "projet introuvable");
    core.set_project_settings(other, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    assert_eq!(
        core.ask_history_in("export ?", "text", RequestScope::Project(other)).unwrap_err().to_string(),
        "projet confidentiel : aucun appel IA"
    );

    let prompt = crate::prompts::history_project("Orion", "Refonte de l'export.", Some("## Où en est le projet\n- Export en recette"));
    assert!(prompt.contains("« Orion »") && prompt.contains("Refonte de l'export.") && prompt.contains("Export en recette"), "{prompt}");
}

#[test]
fn project_exported_as_markdown() {
    let core = core_in("fr");
    let db = core.db();
    let p = core.create_project("Orion").unwrap().project.id;
    core.update_project(p, "Orion", "Refonte de l'export.", None, None).unwrap();
    meeting(&core, "w1", "Comité Orion", "done");
    core.set_meeting_project("w1", Some(p)).unwrap();
    db.save_report("w1", "# Comité Orion — 24/11\n\n## En bref\nExport en recette.\n\n```\n# pas un titre\n```\n", None, None, false)
        .unwrap();
    db.replace_decisions_actions(
        "w1",
        &["Livrer le 12 mars".into(), "Garder Postgres".into()],
        &[
            NewAction { owner: Some("Léa".into()), text: "Publier la note".into(), due: Some("2026-12-04".into()) },
            NewAction { text: "Relire le contrat".into(), ..Default::default() },
        ],
    )
    .unwrap();
    let acts = db.actions("w1").unwrap();
    db.set_action_check(
        acts[0].id,
        Some((CheckStatus::NotStarted, "Note publiée sur le wiki", Some("https://wiki.example.test/notes/42"))),
    )
    .unwrap();
    db.set_action_status(acts[1].id, "done").unwrap();
    let dec = db.decisions("w1").unwrap();
    meeting(&core, "w2", "Comité Orion", "done");
    db.set_replaced_decisions("w2", &[ReplacedDecision { id: dec[1].id, by: "Passer à SQLite".into() }]).unwrap();
    db.save_project_status(p, "## Où en est le projet\n- Export en recette", None).unwrap();

    let md = core.export_project_markdown(p).unwrap();
    assert!(md.starts_with("# Orion\n"), "{md}");
    for part in [
        "## Contexte de base\n\nRefonte de l'export.",
        "### Où en est le projet",
        "## Actions en attente\n\n- **Léa** — Publier la note — 2026-12-04 (2026-11-24)\n  - Vérification de l'agent : pas commencée — [Note publiée sur le wiki](https://wiki.example.test/notes/42)",
        "## Actions faites\n\n- Relire le contrat (2026-11-24)",
        "## Décisions\n\n- Livrer le 12 mars",
        "## Décisions remplacées\n\n- ~~Garder Postgres~~",
        "→ Passer à SQLite",
        "## Comptes rendus\n\n### Comité Orion — 2026-11-24\n\n#### En bref\nExport en recette.",
        "```\n# pas un titre\n```",
    ] {
        assert!(md.contains(part), "missing {part:?} in:\n{md}");
    }
    assert!(!md.contains("# Comité Orion — 24/11"), "the summary's own title is replaced");

    let mut s = core.settings();
    s.profile.language = "en".into();
    core.save_settings(s).unwrap();
    let md = core.export_project_markdown(p).unwrap();
    for part in [
        "_Exported from Sténo on ",
        "## Base context\n\nRefonte de l'export.",
        "## Project status (",
        "## Pending actions\n\n- **Léa** — Publier la note — 2026-12-04 (2026-11-24)\n  - Agent check: not started — [",
        "## Done actions\n\n- Relire le contrat (2026-11-24)",
        "## Decisions\n\n- Livrer le 12 mars",
        "## Replaced decisions\n\n- ~~Garder Postgres~~",
        "## Summaries\n\n### Comité Orion — 2026-11-24\n\n#### En bref\nExport en recette.",
    ] {
        assert!(md.contains(part), "missing {part:?} in:\n{md}");
    }
    assert!(core.export_project(p).unwrap().starts_with("# Sténo project template (no repositories"));
    assert_eq!(core.export_project_markdown(9999).unwrap_err().to_string(), "projet introuvable");

    // A confidential meeting (with a local summary, D-001) is left out of the export: its
    // summary, actions and decisions; a decision it replaced still stands.
    meeting(&core, "w3", "Entretien Orion", "done");
    core.set_meeting_project("w3", Some(p)).unwrap();
    db.save_report(
        "w3",
        "# Entretien Orion

## En bref
Budget confidentiel Brindille.
",
        None,
        None,
        false,
    )
    .unwrap();
    db.replace_decisions_actions(
        "w3",
        &["Geler le budget Brindille".into()],
        &[NewAction { text: "Préparer l'avenant secret".into(), ..Default::default() }],
    )
    .unwrap();
    let livrer = db.decisions("w1").unwrap()[0].id;
    db.set_replaced_decisions("w3", &[ReplacedDecision { id: livrer, by: "Livrer en avril".into() }]).unwrap();
    core.set_confidential("w3", true).unwrap();
    let md = core.export_project_markdown(p).unwrap();
    for secret in ["Entretien Orion", "Budget confidentiel", "Geler le budget", "avenant secret", "Livrer en avril"] {
        assert!(!md.contains(secret), "{secret:?} in:\n{md}");
    }
    assert!(md.contains("- Livrer le 12 mars"), "still standing: {md}");
}

#[test]
fn merge_two_projects() {
    let core = core();
    let db = core.db();
    let into = core.create_project("Orion").unwrap().project.id;
    let from = core.create_project("Orion bis").unwrap().project.id;
    core.update_project(into, "Orion", "Refonte de l'export.", Some("daily"), None).unwrap();
    core.update_project(from, "Orion bis", "Livraison le 12 mars.", None, None).unwrap();
    meeting(&core, "a", "Comité Orion", "done");
    meeting(&core, "b", "Point Orion", "done");
    core.set_meeting_project("a", Some(into)).unwrap();
    core.set_meeting_project("b", Some(from)).unwrap();
    db.replace_decisions_actions("b", &["Livrer le 12 mars".into()], &[NewAction { text: "Publier la note".into(), ..Default::default() }])
        .unwrap();
    db.save_project_status(from, "x", None).unwrap();
    let r = core.ask_history_in("export ?", "text", RequestScope::Project(from)).unwrap();

    assert_eq!(core.merge_projects(into, into).unwrap_err().to_string(), "un projet ne peut pas être fusionné avec lui-même");
    let d = core.merge_projects(from, into).unwrap();
    assert_eq!((d.project.name.as_str(), d.project.template.as_deref()), ("Orion", Some("daily")), "the target keeps its own settings");
    assert_eq!(d.project.context, "Refonte de l'export.\n\nLivraison le 12 mars.");
    assert_eq!(db.get_meeting("b").unwrap().unwrap().project_id, Some(into));
    assert_eq!(db.list_actions(&ActionFilter { project_id: Some(into), ..Default::default() }).unwrap().len(), 1);
    assert_eq!(db.list_decisions(None, Some(into)).unwrap().len(), 1);
    assert_eq!(db.get_request(&r.id).unwrap().unwrap().project_id, Some(into));
    assert!(db.get_project(from).unwrap().is_none());

    // Into a confidential project: the moved meetings become confidential.
    let secret = core.create_project("RH").unwrap().project.id;
    core.set_project_settings(secret, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    core.merge_projects(into, secret).unwrap();
    assert!(db.get_meeting("a").unwrap().unwrap().confidential && db.get_meeting("b").unwrap().unwrap().confidential);
    // Into an archived project: refused.
    let old = core.create_project("Ancien").unwrap().project.id;
    core.set_project_archived(old, true).unwrap();
    assert_eq!(core.merge_projects(secret, old).unwrap_err().to_string(), "ce projet est archivé");
}

#[test]
fn live_request_knows_the_project() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Orion").unwrap().project.id;
    meeting(&core, "w1", "Comité Orion", "done");
    meeting(&core, "now", "Comité Orion", "live");
    meeting(&core, "free", "Point libre", "live");
    core.set_meeting_project("w1", Some(p)).unwrap();
    core.set_meeting_project("now", Some(p)).unwrap();
    let live = |id: &str| crate::jobs::live_project_block(&core.inner, &db.get_meeting(id).unwrap().unwrap()).unwrap();
    assert_eq!(live("now"), None, "nothing to say yet");

    db.replace_decisions_actions(
        "w1",
        &["Garder le verrou de créneau".into()],
        &[NewAction { owner: Some("Marie".into()), text: "Corriger le verrou de créneau".into(), due: Some("vendredi".into()) }],
    )
    .unwrap();
    let a = db.actions("w1").unwrap()[0].id;
    db.set_action_check(a, Some((CheckStatus::InProgress, "Branche fix-verrou ouverte", None))).unwrap();
    let block = live("now").unwrap();
    assert!(block.contains("## Projet « Orion » de la réunion"), "{block}");
    assert!(block.contains("- action : Marie — Corriger le verrou de créneau (échéance vendredi) [vérifiée par l'agent : in_progress — Branche fix-verrou ouverte]"), "{block}");
    assert!(block.contains("décision du 2026-11-24 : Garder le verrou de créneau"), "{block}");
    assert_eq!(live("free"), None, "a meeting without a project");
    core.set_project_settings(p, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    assert_eq!(live("now"), None, "a confidential project");
}

#[test]
fn calendar_series_join_their_project() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Orion").unwrap().project.id;
    let ev = |day: u8, series: Option<&str>| steno_protocol::CalendarEvent {
        id: format!("daily-1-{day}"),
        title: "Daily ORION".into(),
        start: format!("2026-12-{day:02}T09:30:00+01:00"),
        end: format!("2026-12-{day:02}T09:45:00+01:00"),
        series: series.map(String::from),
        ..Default::default()
    };
    *core.inner.calendar_cache.lock().unwrap() = vec![ev(1, Some("daily-1")), ev(2, Some("daily-1")), ev(3, Some("daily-1")), ev(4, None)];
    let plan = |day: u8| core.plan_meeting("", &format!("2026-12-{day:02}T09:30:00+01:00"), Some(&format!("daily-1-{day}"))).unwrap().id;
    let d1 = plan(1);
    let d2 = plan(2);
    let one_off = plan(4);
    let err = |r: Result<usize>| r.unwrap_err().to_string();
    assert_eq!(err(core.link_calendar_series(&one_off, true)), "cette réunion ne vient pas d'un événement récurrent du calendrier");
    assert_eq!(err(core.link_calendar_series(&d1, true)), "choisissez d'abord le projet de la réunion");

    // The user puts one occurrence in the project and links its series: the others follow.
    core.set_meeting_project(&d1, Some(p)).unwrap();
    assert_eq!(core.link_calendar_series(&d1, true).unwrap(), 1);
    assert_eq!(db.get_meeting(&d2).unwrap().unwrap().project_id, Some(p));
    let ctx = core.meeting_context(&d2).unwrap();
    assert_eq!(
        (ctx.series.as_deref(), ctx.series_title.as_deref(), ctx.series_project_id),
        (Some("daily-1"), Some("Daily ORION"), Some(p))
    );
    assert_eq!(core.project_detail(p).unwrap().series, [ProjectSeries { series: "daily-1".into(), title: "Daily ORION".into() }]);
    // A later occurrence joins as soon as it is planned.
    let d3 = plan(3);
    assert_eq!(db.get_meeting(&d3).unwrap().unwrap().project_id, Some(p));

    // Unlinked: meetings stay, new occurrences no longer join.
    core.unlink_calendar_series("daily-1").unwrap();
    assert!(core.project_detail(p).unwrap().series.is_empty());
    assert_eq!(db.get_meeting(&d3).unwrap().unwrap().project_id, Some(p));
    assert_eq!(core.unlink_calendar_series("daily-1").unwrap_err().to_string(), "série introuvable");
    core.set_meeting_project(&d3, None).unwrap();
    assert_eq!(join_series_project(&core.inner, &d3).unwrap(), None);

    // Linked to a confidential project: an occurrence that joins becomes confidential.
    let rh = core.create_project("RH").unwrap().project.id;
    core.set_project_settings(rh, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    db.link_series("daily-1", rh, "Daily ORION").unwrap();
    assert_eq!(join_series_project(&core.inner, &d3).unwrap(), Some(rh));
    assert!(db.get_meeting(&d3).unwrap().unwrap().confidential);
    // Planned from the calendar: what is returned says so.
    core.inner.calendar_cache.lock().unwrap().push(ev(5, Some("daily-1")));
    let m = core.plan_meeting("", "2026-12-05T09:30:00+01:00", Some("daily-1-5")).unwrap();
    assert_eq!((m.project_id, m.confidential), (Some(rh), true));
    // Merging carries the series along, never out of a confidential project.
    let public = core.create_project("Orion ter").unwrap().project.id;
    assert!(core.merge_projects(rh, public).is_err());
    assert_eq!(db.series_project("daily-1").unwrap(), Some(rh));
    let other = core.create_project("Orion bis").unwrap().project.id;
    core.set_project_settings(other, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
    core.merge_projects(rh, other).unwrap();
    assert_eq!(db.series_project("daily-1").unwrap(), Some(other));
}

/// Writing a meeting's summary again keeps the user's progress on its actions (issue #188): a due
/// date a later meeting moved, an action noted by voice, the "done" mark of an action reworded.
#[test]
fn regenerating_a_summary_keeps_the_progress_of_its_actions() {
    let core = core();
    let db = core.db();
    let p = core.create_project("Atlas").unwrap().project.id;
    for (id, day) in [("s1", 16), ("s2", 23)] {
        db.insert_meeting(&Meeting {
            id: id.into(),
            title: Some("Revue de sprint Atlas".into()),
            title_source: Some("user".into()),
            started_at: format!("2026-11-{day:02}T09:30:00+01:00"),
            ended_at: None,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: Some(p),
        })
        .unwrap();
    }
    let action = |owner: Option<&str>, text: &str, due: Option<&str>| NewAction {
        owner: owner.map(Into::into),
        text: text.into(),
        due: due.map(Into::into),
    };
    db.replace_decisions_actions(
        "s1",
        &[],
        &[
            action(Some("Léa"), "Publier l'export CSV", Some("mardi")),
            action(Some("Noé"), "Relire la note de version", Some("lundi")),
            action(None, "Archiver l'ancien tableau", None),
            action(Some("Léa"), "Corriger APP-1234", None),
        ],
    )
    .unwrap();
    let before = db.actions("s1").unwrap();
    let (csv, note, bug) = (before[0].id, before[1].id, before[3].id);
    db.set_action_status(csv, "done").unwrap();
    db.set_action_status(bug, "done").unwrap();
    db.set_action_check(csv, Some((CheckStatus::Done, "Export publié sur le wiki", None))).unwrap();
    // Noted by voice while listening.
    let voice = db.add_action("s1", None, "Appeler le fournisseur", None).unwrap();
    // The next meeting restates the note's action with a later due date.
    let restated = crate::db::ContinuedAction { id: note, text: "Relire la note de version".into(), due: "vendredi".into() };
    db.save_summary(&crate::db::NewSummary {
        meeting_id: "s2",
        scope: &crate::core::RunScope::default(),
        markdown: "# Revue de sprint Atlas",
        provider: None,
        model: None,
        decisions: &[],
        actions: &[],
        continued: std::slice::from_ref(&restated),
        replaced: &[],
    })
    .unwrap();
    assert_eq!(db.actions("s1").unwrap()[1].due.as_deref(), Some("vendredi"));

    // s1's summary is written again: the CSV action reworded, the note's action with the due date
    // s1 gave it, the voice action and the archive left out, another bug, a new action.
    db.replace_decisions_actions(
        "s1",
        &[],
        &[
            action(Some("Léa"), "Publier export CSV", Some("mardi")),
            action(Some("Noé"), "Relire la note de version", Some("lundi")),
            action(Some("Léa"), "Corriger APP-1235", None),
            action(None, "Préparer la démo", Some("jeudi")),
        ],
    )
    .unwrap();
    let after = db.actions("s1").unwrap();
    let row = |text: &str| after.iter().find(|a| a.text == text).unwrap_or_else(|| panic!("{text}: {after:?}"));
    assert_eq!((row("Publier export CSV").id, row("Publier export CSV").status.as_str()), (csv, "done"), "reworded, still done");
    assert!(row("Publier export CSV").check.is_none(), "the agent's check goes, as with a new row");
    assert_eq!(
        (row("Relire la note de version").id, row("Relire la note de version").due.as_deref()),
        (note, Some("vendredi")),
        "the due date the later meeting set stays"
    );
    assert_eq!(row("Appeler le fournisseur").id, voice, "an action noted by the user stays");
    assert!(after.iter().all(|a| a.text != "Archiver l'ancien tableau"), "a summary action no longer listed goes");
    assert_eq!(row("Corriger APP-1235").status, "open", "another ticket is another action");
    assert_eq!(row("Préparer la démo").status, "open");
    assert_eq!(after.len(), 5, "{after:?}");

    // The voice action, written by the summary in turn, keeps its row and stays the user's.
    db.replace_decisions_actions("s1", &[], &[action(Some("Inès"), "Appeler le fournisseur.", Some("lundi"))]).unwrap();
    let after = db.actions("s1").unwrap();
    assert_eq!(
        after.iter().map(|a| (a.id, a.owner.as_deref(), a.due.as_deref())).collect::<Vec<_>>(),
        [(voice, Some("Inès"), Some("lundi"))]
    );
    db.replace_decisions_actions("s1", &[], &[]).unwrap();
    assert_eq!(db.actions("s1").unwrap().iter().map(|a| a.id).collect::<Vec<_>>(), [voice]);
}
