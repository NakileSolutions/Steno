//! JSON samples of what the API returns, checked on both sides: this test keeps
//! `fixtures/api/samples.json` equal to what the core serializes, and the interface's
//! `core-contract.test.ts` type-checks every sample against the type of the same name in
//! `app/ui/src/lib/types.ts`. A field renamed, added or made nullable in Rust fails one of them.
//!
//! Each type has two samples: `full` fills every `Option` and list, `bare` leaves every `Option`
//! at `None` and every list empty, so the interface is checked against both shapes.
//!
//! After a deliberate change: `STENO_UPDATE_FIXTURES=1 cargo test -p steno-core --test
//! api_samples`, then update `types.ts`.

#![cfg(test)]

use serde::Serialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use steno_core::context::{ContextFile, JobFailure, MeetingContext};
use steno_core::events::{CallState, Levels, LiveState};
use steno_core::model::*;
use steno_core::quota::QuotaWait;
use steno_core::settings::{CallApp, Settings, TierChoices};
use steno_core::updates::UpdateStatus;

const AT: &str = "2026-03-02T09:00:00+01:00";

fn some(text: &str) -> Option<String> {
    Some(text.into())
}

fn pair<T: Serialize>(full: T, bare: T) -> Value {
    json!([full, bare])
}

fn meeting(full: bool) -> Meeting {
    Meeting {
        id: "m1".into(),
        title: full.then(|| "Point Nova".into()),
        title_source: full.then(|| "calendar".into()),
        started_at: AT.into(),
        ended_at: full.then(|| AT.into()),
        status: "done".into(),
        confidential: false,
        agent_provider: full.then(|| "claude".into()),
        agent_session_id: full.then(|| "session-1".into()),
        correlation: full.then_some(CorrelationMode::OnDemand),
        call_app: full.then(|| "teams".into()),
        project_id: full.then_some(1),
    }
}

fn segment(full: bool) -> Segment {
    Segment {
        id: 1,
        meeting_id: "m1".into(),
        seq: 1,
        ts: AT.into(),
        t0: full.then_some(0.5),
        t1: full.then_some(2.5),
        channel: "me".into(),
        speaker: "Moi".into(),
        text: "On livre vendredi.".into(),
        private: false,
        is_echo: false,
        request_id: full.then(|| "r1".into()),
    }
}

fn request(full: bool) -> Request {
    Request {
        id: "r1".into(),
        meeting_id: full.then(|| "m1".into()),
        created_at: AT.into(),
        origin: "text".into(),
        intent: "search".into(),
        query: "Où en est la livraison ?".into(),
        context_seconds: full.then_some(120),
        tier: "search".into(),
        status: "done".into(),
        started_at: full.then(|| AT.into()),
        finished_at: full.then(|| AT.into()),
        error: full.then(|| "délai dépassé".into()),
        summary: full.then(|| "Livraison vendredi".into()),
        answer_md: full.then(|| "Vendredi.".into()),
        tools_used: if full { vec!["Read".into()] } else { Vec::new() },
        project_id: full.then_some(1),
    }
}

fn decision(full: bool) -> Decision {
    Decision {
        id: 1,
        meeting_id: "m1".into(),
        text: "Livrer vendredi".into(),
        created_at: AT.into(),
        replaced_in: full.then(|| "m2".into()),
        replaced_by: full.then(|| "Livrer lundi".into()),
        meeting_title: full.then(|| "Point Nova".into()),
    }
}

fn action(full: bool) -> Action {
    Action {
        id: 1,
        meeting_id: "m1".into(),
        owner: full.then(|| "Eux-2".into()),
        text: "Publier la note".into(),
        due: full.then(|| "2026-03-06".into()),
        status: "open".into(),
        meeting_title: full.then(|| "Point Nova".into()),
        meeting_started_at: full.then(|| AT.into()),
        owner_display_name: full.then(|| "Sacha".into()),
        check: full.then(|| ActionCheck {
            status: CheckStatus::InProgress,
            evidence: "Brouillon présent".into(),
            url: some("https://example.com/note"),
            checked_at: AT.into(),
        }),
    }
}

fn detail(full: bool) -> MeetingDetail {
    let list = |n: usize| if full { n } else { 0 };
    MeetingDetail {
        meeting: meeting(full),
        speakers: vec![Speaker { label: "Eux-2".into(), display_name: full.then(|| "Sacha".into()) }; list(1)],
        notes: vec![Note { id: 1, meeting_id: "m1".into(), ts: AT.into(), text: "À revoir".into(), source: "user".into() }; list(1)],
        requests: vec![request(full); list(1)],
        report: full.then(|| Report {
            meeting_id: "m1".into(),
            markdown: "# Point Nova".into(),
            generated_at: AT.into(),
            provider: some("claude"),
            model: some("model-1"),
            correlated: true,
            version: 2,
        }),
        report_versions: vec![ReportVersion { version: 1, generated_at: AT.into(), correlated: false }; list(1)],
        refs: vec![
            ReportRef {
                id: 1,
                kind: "ticket".into(),
                reference: "NOVA-12".into(),
                title: some("Note de version"),
                url: some("https://example.com/NOVA-12"),
                verified: true,
                note: some("fermé"),
            };
            list(1)
        ],
        decisions: vec![decision(full); list(1)],
        actions: vec![action(full); list(1)],
        drafts: vec![
            Draft {
                id: 1,
                kind: "message".into(),
                target: full.then(|| "équipe".into()),
                body: "Bonjour".into(),
                created_at: AT.into()
            };
            list(1)
        ],
        import: full.then(|| MeetingImport { from: some("Sacha"), imported_at: AT.into(), exported_at: AT.into() }),
    }
}

fn project(full: bool) -> Project {
    Project {
        id: 1,
        name: "Nova".into(),
        context: "Refonte du site".into(),
        template: full.then(|| "standard".into()),
        archived: false,
        created_at: AT.into(),
        updated_at: full.then(|| AT.into()),
        language: full.then(|| "fr".into()),
        repo_ids: full.then(|| vec![1]),
        connectors: full.then(|| vec!["tracker".into()]),
        correlation: full.then_some(CorrelationMode::Auto),
        confidential: false,
        retention_days: full.then_some(30),
        agent: full.then(TierChoices::default),
    }
}

fn project_detail(full: bool) -> ProjectDetail {
    let job = || ProjectJob { state: "error".into(), error: some("quota"), finished_at: some(AT) };
    ProjectDetail {
        project: project(full),
        files: if full {
            vec![ProjectFile {
                id: 1,
                project_id: 1,
                name: "plan.pdf".into(),
                kind: "pdf".into(),
                size: 10,
                chars: 5,
                truncated: false,
                added_at: AT.into(),
            }]
        } else {
            Vec::new()
        },
        doc_chars: 5,
        doc_limit: 1000,
        status: full.then(|| ProjectStatus {
            markdown: "En cours".into(),
            updated_at: AT.into(),
            context_proposal: some("Refonte et migration"),
            stale: false,
        }),
        series: if full { vec![ProjectSeries { series: "s1".into(), title: "Point Nova".into() }] } else { Vec::new() },
        status_job: full.then(job),
        check_job: full.then(job),
    }
}

fn context(full: bool) -> MeetingContext {
    MeetingContext {
        meeting_id: "m1".into(),
        text: "Préparer la démo".into(),
        template: full.then(|| "standard".into()),
        files: if full {
            vec![ContextFile {
                id: 1,
                meeting_id: "m1".into(),
                name: "ordre-du-jour.md".into(),
                kind: "texte".into(),
                size: 10,
                chars: 5,
                truncated: false,
                added_at: AT.into(),
            }]
        } else {
            Vec::new()
        },
        report_at: full.then(|| AT.into()),
        inherited_template: full.then(|| "standard".into()),
        inherited_source: full.then(|| "project".into()),
        series: full.then(|| "s1".into()),
        series_title: full.then(|| "Point Nova".into()),
        series_project_id: full.then_some(1),
        quota: full.then(|| QuotaWait { kind: JobKind::Report, agent: "Claude Code".into(), until: AT.into() }),
        in_progress: if full { vec![JobKind::Correlate] } else { Vec::new() },
        failure: full.then(|| JobFailure { kind: JobKind::Report, error: "délai dépassé".into() }),
    }
}

fn settings(full: bool) -> Settings {
    let mut s = Settings::default();
    // The default list differs between macOS and Linux.
    s.audio.call_apps = vec![CallApp {
        id: "teams".into(),
        name: "Teams".into(),
        bundles: vec!["com.example.teams".into()],
        enabled: true,
        browser: false,
    }];
    if full {
        s.voice.feedback_device = some("device-1");
        s.audio.input_device = some("device-2");
        s.audio.input_device_name = some("Micro USB");
        s.privacy.transcript_retention_days = Some(90);
        s.privacy.auto_export_dir = some("/srv/nova/exports");
        s.profile.launch_at_login = Some(true);
    }
    s
}

/// Every sample, keyed by the name of its type in `types.ts`.
fn samples() -> Value {
    let summary = |full: bool| MeetingSummary {
        meeting: meeting(full),
        correlated: false,
        open_actions: 1,
        segment_count: 2,
        snippet: full.then(|| "vendredi".into()),
    };
    let hit = |full: bool| SearchHit {
        meeting_id: "m1".into(),
        title: full.then(|| "Point Nova".into()),
        started_at: AT.into(),
        kind: "segment".into(),
        snippet: "vendredi".into(),
        ts: full.then(|| AT.into()),
        segment_id: full.then_some(1),
    };
    let connector = Connector {
        id: 1,
        provider: "claude".into(),
        name: "tracker".into(),
        status: "connected".into(),
        detected_at: AT.into(),
        use_live: false,
        use_correlation: true,
        write_blockable: true,
    };
    let repo = Repo {
        id: 1,
        label: "web".into(),
        path: "/srv/nova/web".into(),
        use_live: true,
        use_correlation: true,
        exclude_globs: String::new(),
    };
    let project_summary = |full: bool| ProjectSummary {
        project: project(full),
        meeting_count: 1,
        open_actions: 1,
        last_meeting_at: full.then(|| AT.into()),
        next_meeting_at: full.then(|| AT.into()),
    };
    let brief = |full: bool| ProjectBrief {
        last_meeting: full.then(|| BriefMeeting { id: "m1".into(), title: some("Point Nova"), started_at: AT.into() }),
        decisions: if full { vec![decision(true)] } else { Vec::new() },
        questions: String::new(),
        actions: if full { vec![action(true)] } else { Vec::new() },
    };
    let project_report = |full: bool| ProjectReport {
        meeting_id: "m1".into(),
        title: full.then(|| "Point Nova".into()),
        started_at: AT.into(),
        version: 1,
        generated_at: AT.into(),
        markdown: "# Point Nova".into(),
    };
    let suggestion = |full: bool| ProjectSuggestion {
        key: "point nova".into(),
        name: "Point Nova".into(),
        project_id: full.then_some(1),
        meetings: vec![SuggestedMeeting { id: "m1".into(), title: full.then(|| "Point Nova".into()), started_at: AT.into() }],
    };
    let live = |full: bool| LiveState {
        meeting: full.then(|| meeting(true)),
        levels: Levels { me: -20.0, them: -30.0 },
        last_error: full.then(|| "micro débranché".into()),
        call: CallState {
            active: full,
            app: full.then(|| "teams".into()),
            app_name: full.then(|| "Teams".into()),
            title: full.then(|| "Point Nova".into()),
        },
        ..LiveState::default()
    };
    let update = |full: bool| UpdateStatus {
        current: "1.0.0".into(),
        latest: full.then(|| "1.1.0".into()),
        available: full,
        url: full.then(|| "https://example.com/release".into()),
        notes: full.then(|| "Correctifs".into()),
        published_at: full.then(|| AT.into()),
        checked_at: full.then(|| AT.into()),
        state: "idle".into(),
        message: full.then(|| "installation impossible".into()),
        source_dir: full.then(|| "/srv/steno".into()),
        can_install: full,
        prebuilt_fallback: false,
        log_path: full.then(|| "/srv/steno/update.log".into()),
    };
    json!({
        "Meeting": pair(meeting(true), meeting(false)),
        "MeetingSummary": pair(summary(true), summary(false)),
        "Segment": pair(segment(true), segment(false)),
        "Request": pair(request(true), request(false)),
        "MeetingDetail": pair(detail(true), detail(false)),
        "MeetingContext": pair(context(true), context(false)),
        "SearchHit": pair(hit(true), hit(false)),
        "Action": pair(action(true), action(false)),
        "Decision": pair(decision(true), decision(false)),
        "Connector": json!([connector]),
        "Repo": json!([repo]),
        "ProjectSummary": pair(project_summary(true), project_summary(false)),
        "ProjectDetail": pair(project_detail(true), project_detail(false)),
        "ProjectBrief": pair(brief(true), brief(false)),
        "ProjectReport": pair(project_report(true), project_report(false)),
        "ProjectSuggestion": pair(suggestion(true), suggestion(false)),
        "LiveState": pair(live(true), live(false)),
        "UpdateStatus": pair(update(true), update(false)),
        "Settings": pair(settings(true), settings(false)),
    })
}

#[test]
fn the_api_samples_are_what_the_core_serializes() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/api/samples.json");
    let current = format!("{}\n", serde_json::to_string_pretty(&samples()).unwrap());
    if std::env::var_os("STENO_UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, &current).unwrap();
    }
    // Git may check the file out with CRLF.
    let committed = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(
        committed == current,
        "{} is stale: run `STENO_UPDATE_FIXTURES=1 cargo test -p steno-core --test api_samples`, then update app/ui/src/lib/types.ts",
        path.display()
    );
}
