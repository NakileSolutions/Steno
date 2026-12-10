//! JSON samples of what the API returns, sends as events and reads as arguments, checked on both
//! sides: this test keeps `fixtures/api/samples.json` equal to what the core serializes, and the
//! interface's `core-contract.test.ts` type-checks every sample against the type of
//! `app/ui/src/lib/types.ts` it is keyed by. A field renamed, added or made nullable in Rust fails
//! one of them, and so does an exported type of `types.ts` that has no sample.
//!
//! A type with an `Option` has two samples: `full` fills every `Option` and list, `bare` leaves
//! every `Option` at `None` and every list empty, so the interface is checked against both shapes.
//! An enum has a sample per variant. A type nested in another one is also sampled on its own: its
//! `bare` shape would otherwise never be written, the list holding it being empty.
//!
//! After a deliberate change: `STENO_UPDATE_FIXTURES=1 cargo test -p steno-core --test
//! api_samples`, then update `types.ts`.

#![cfg(test)]

use serde::Serialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use steno_core::agents::skill::{McpTarget, SkillStatus, SkillTarget};
use steno_core::agents::{AgentInfo, Capabilities, ModelInfo, Support};
use steno_core::context::{ContextFile, JobFailure, MeetingContext};
use steno_core::core::{AgentCapabilities, BulkOutcome, SkipReason, Skipped};
use steno_core::doctor::DoctorItem;
use steno_core::events::{CallState, CoreEvent, IslandState, Levels, LiveState, Navigate, Notch};
use steno_core::local_model::{CatalogModel, Download, LocalModelEntry, LocalModelStatus, Machine, Quality};
use steno_core::model::*;
use steno_core::permissions::Permissions;
use steno_core::planning::{CalendarAttendee, CalendarEvent, Participant, PrepAnswer, Upcoming, UpcomingEvent};
use steno_core::quota::QuotaWait;
use steno_core::recording_import::{RecordingImport, RecordingPreview};
use steno_core::report::{Template, TemplateDraft};
use steno_core::settings::{CallApp, CustomTemplate, Settings, TierChoice, TierChoices};
use steno_core::share::archive::{
    ArchiveFileOutcome, ArchiveFilePreview, ArchiveImportOutcome, ArchivePreview, EncodedSelectionArchive, SavedSelectionArchive,
    SelectedId, SelectionLeftOut, SelectionLeftOutReason, SelectionShare,
};
use steno_core::share::{
    EncodedProjectFile, ExistingMeeting, ExistingProject, ImportOutcome, ImportStatus, LeftOutMeeting, LeftOutReason, MergeCandidate,
    MergeOutcome, OpenedFile, ProjectFilePreview, ProjectImportOutcome, SharePreview, SharedMeetingPreview, SharedProjectPreview,
};
use steno_core::updates::UpdateStatus;
use steno_core::wake::check::WakeCheck;
use steno_core::wake::variants::{Rejected, VariantCheck};
use steno_protocol::{AudioDevice, AudioDevices, Channel, PERMISSION_KINDS, PermissionValue};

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

fn extract_sentence(full: bool) -> ExtractSentence {
    ExtractSentence {
        segment_id: 1,
        ts: AT.into(),
        t0: full.then_some(642.0),
        t1: full.then_some(646.5),
        speaker: "Eux-2".into(),
        display_name: full.then(|| "Inès".into()),
        text: "On livre vendredi.".into(),
    }
}

fn extract(full: bool) -> Extract {
    Extract {
        id: 3,
        meeting_id: "m1".into(),
        meeting_title: full.then(|| "Point Nova".into()),
        meeting_started_at: AT.into(),
        project_id: full.then_some(1),
        t0: full.then_some(642.0),
        t1: full.then_some(646.5),
        title: full.then(|| "Date de livraison".into()),
        created_at: AT.into(),
        updated_at: AT.into(),
        sentences: if full { vec![extract_sentence(true)] } else { vec![] },
    }
}

fn note(full: bool) -> Note {
    Note {
        id: 1,
        meeting_id: "m1".into(),
        ts: AT.into(),
        text: "## Budget".into(),
        source: "user".into(),
        at_s: full.then_some(754.5),
        kind: if full { NOTE_MARK.into() } else { NOTE_TEXT.into() },
        private: full,
    }
}

fn detail(full: bool) -> MeetingDetail {
    let list = |n: usize| if full { n } else { 0 };
    MeetingDetail {
        meeting: meeting(full),
        speakers: vec![Speaker { label: "Eux-2".into(), display_name: full.then(|| "Sacha".into()) }; list(1)],
        notes: vec![note(true); list(1)],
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
        resumable_until: full.then(|| "2026-11-16T10:30:00Z".to_string()),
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

/// Every variant of an enum. The `match` stops compiling when one is added and not listed.
macro_rules! variants {
    ($type:ident: $($variant:ident),+) => {{
        let _listed = |v: $type| match v {
            $($type::$variant)|+ => (),
        };
        [$($type::$variant),+]
    }};
}

fn list<T: Clone>(full: bool, item: T) -> Vec<T> {
    if full { vec![item] } else { Vec::new() }
}

fn left_out_meeting(full: bool, reason: LeftOutReason) -> LeftOutMeeting {
    LeftOutMeeting { meeting_id: "m1".into(), title: full.then(|| "Point Nova".into()), started_at: AT.into(), reason }
}

fn existing_meeting(full: bool) -> ExistingMeeting {
    ExistingMeeting { meeting_id: "m1".into(), newer: full, from: full.then(|| "Sacha".into()), merged: full }
}

fn merge_candidate(full: bool) -> MergeCandidate {
    MergeCandidate {
        meeting_id: "m1".into(),
        title: full.then(|| "Point Nova".into()),
        started_at: AT.into(),
        ended_at: full.then(|| AT.into()),
        overlap_seconds: 600,
        confidential: false,
    }
}

fn shared_meeting(full: bool) -> SharedMeetingPreview {
    SharedMeetingPreview {
        share_id: "share-m1".into(),
        title: "Point Nova".into(),
        started_at: AT.into(),
        ended_at: full.then(|| AT.into()),
        segments: 12,
        decisions: 1,
        actions: 2,
        refs: 0,
        existing: full.then(|| existing_meeting(true)),
    }
}

fn shared_project(full: bool) -> SharedProjectPreview {
    SharedProjectPreview {
        share_id: "share-p1".into(),
        name: "Nova".into(),
        existing: full.then(|| ExistingProject { project_id: 1, name: "Nova".into(), archived: false }),
    }
}

fn share_preview(full: bool) -> SharePreview {
    SharePreview {
        kind: if full { "project".into() } else { "meeting".into() },
        sender: full.then(|| "Sacha".into()),
        exported_at: AT.into(),
        transcript: full,
        meetings: list(full, shared_meeting(true)),
        existing: full.then(|| existing_meeting(true)),
        project: full.then(|| shared_project(true)),
        merge_candidates: list(full, merge_candidate(true)),
    }
}

fn import_outcomes() -> Vec<ImportOutcome> {
    variants!(ImportStatus: Created, Existing, Updated)
        .into_iter()
        .map(|status| ImportOutcome { meeting_id: "m1".into(), status })
        .collect()
}

fn project_import(full: bool) -> ProjectImportOutcome {
    ProjectImportOutcome { project_id: 1, project_created: full, meetings: if full { import_outcomes() } else { Vec::new() } }
}

fn selection_share(full: bool) -> SelectionShare {
    SelectionShare {
        files: 1,
        left_out: list(full, selection_left_out(true, SelectedId::Meeting("m2".into()), SelectionLeftOutReason::Confidential)),
        meetings_left_out: list(full, left_out_meeting(true, LeftOutReason::Live)),
    }
}

fn selection_left_out(full: bool, id: SelectedId, reason: SelectionLeftOutReason) -> SelectionLeftOut {
    SelectionLeftOut { id, title: full.then(|| "Point Nova".into()), reason }
}

fn archive_preview_file(full: bool) -> ArchiveFilePreview {
    ArchiveFilePreview {
        name: "point-nova.steno".into(),
        preview: full.then(|| share_preview(true)),
        error: full.then(|| "fichier illisible".into()),
    }
}

fn archive_outcome_file(full: bool) -> ArchiveFileOutcome {
    ArchiveFileOutcome {
        name: "point-nova.steno".into(),
        meeting: full.then(|| import_outcomes().remove(0)),
        project: full.then(|| project_import(true)),
        error: full.then(|| "fichier illisible".into()),
    }
}

fn bulk<Id: Clone>(full: bool, id: Id) -> BulkOutcome<Id> {
    BulkOutcome {
        deleted: list(full, id.clone()),
        skipped: list(full, Skipped { id, title: full.then(|| "Point Nova".into()), reason: SkipReason::Live }),
        meetings: full.then_some(2),
    }
}

fn agent_tier(full: bool) -> TierChoice {
    let text = |t: &str| if full { t.into() } else { String::new() };
    TierChoice { agent: text("claude"), model: text("model-1"), effort: text("low") }
}

fn agent_info(full: bool, support: Support) -> AgentInfo {
    AgentInfo {
        id: "claude".into(),
        name: "Claude Code".into(),
        support,
        installed: full,
        version: full.then(|| "1.0.0".into()),
        error: full.then(|| "introuvable".into()),
        capabilities: Capabilities::default(),
        efforts: list(full, "low".into()),
        lists_models: full,
    }
}

fn audio_device(transport: &str) -> AudioDevice {
    AudioDevice { id: "device-1".into(), name: "Micro USB".into(), default: true, transport: transport.into() }
}

fn permissions(full: bool) -> Permissions {
    Permissions {
        microphone: "granted".into(),
        system_audio: "denied".into(),
        accessibility: "unknown".into(),
        calendar: "unknown".into(),
        available: full,
        // The default depends on the system the test runs on.
        platform: "linux".into(),
        sound_server: full.then(|| "PulseAudio".into()),
        session: full.then(|| "wayland".into()),
        global_shortcuts: full.then_some(false),
        app_command: full.then(|| "steno-app".into()),
    }
}

fn skill_status(full: bool) -> SkillStatus {
    SkillStatus {
        targets: list(full, SkillTarget { agents: "Claude Code".into(), path: "/srv/nova/skill".into(), state: "outdated".into() }),
        mcp: list(full, McpTarget { agent: "claude".into(), registered: false, error: some("refusé"), stale: some("/srv/old/steno mcp") })
            .into_iter()
            .chain([McpTarget { agent: "codex".into(), registered: true, error: None, stale: None }])
            .collect(),
        manual: list(full, "opencode".into()),
        cli: full.then(|| "/srv/nova/bin/steno".into()),
    }
}

fn attendee(full: bool) -> CalendarAttendee {
    CalendarAttendee {
        name: full.then(|| "Sacha".into()),
        email: full.then(|| "sacha@example.com".into()),
        status: "accepted".into(),
        organizer: false,
        me: false,
    }
}

fn upcoming_event(full: bool) -> UpcomingEvent {
    UpcomingEvent {
        event: CalendarEvent {
            id: "e1".into(),
            title: "Point Nova".into(),
            start: AT.into(),
            end: AT.into(),
            all_day: false,
            location: full.then(|| "Salle 2".into()),
            url: full.then(|| "https://example.com/call".into()),
            notes: full.then(|| "Ordre du jour".into()),
            calendar: full.then(|| "Travail".into()),
            attendees: list(full, attendee(true)),
            series: full.then(|| "s1".into()),
        },
        meeting_id: full.then(|| "m1".into()),
    }
}

fn quality(full: bool) -> Quality {
    Quality { score: 0.5, passed: true, minutes: full.then_some(3.5), measured_on: "2026-03-02".into() }
}

fn local_entry(full: bool) -> LocalModelEntry {
    LocalModelEntry {
        model: CatalogModel {
            id: "small".into(),
            name: "Small".into(),
            family: "Example".into(),
            size_class: "fast".into(),
            file: "small.gguf".into(),
            url: "https://example.com/small.gguf".into(),
            sha256: "0".repeat(64),
            size: 1024,
            license: "Apache-2.0".into(),
            author: "Example".into(),
            languages: vec!["fr".into()],
            params_b: 1.5,
            min_ram_gb: 8,
            n_ctx: 8192,
            quality: full.then(|| quality(true)),
        },
        installed: full,
        verdict: "ok".into(),
        minutes_per_meeting: full.then_some(4),
    }
}

fn download(full: bool) -> Download {
    Download { model: "small".into(), received: 10, total: 100, state: "failed".into(), error: full.then(|| "réseau".into()) }
}

fn recording_import(full: bool) -> RecordingImport {
    RecordingImport {
        id: "import-1".into(),
        file_name: "Atelier_Hublot.m4a".into(),
        title: "Atelier Hublot".into(),
        state: if full { "done" } else { "running" }.into(),
        stage: if full { "saving" } else { "transcribe" }.into(),
        done: 300.5,
        total: 612.5,
        sentences: 42,
        confidential: full,
        meeting_id: full.then(|| "m1".into()),
        error: full.then(|| "Ce fichier est endommagé ou incomplet.".into()),
        cancelled_by: full.then(|| "listening".into()),
    }
}

fn local_status(full: bool) -> LocalModelStatus {
    LocalModelStatus {
        active: "small".into(),
        models: list(full, local_entry(true)),
        helper: full,
        machine: Machine { ram_gb: full.then_some(16), cores: 8, apple_silicon: false, cpu_supported: true },
        download: full.then(|| download(true)),
        catalog_overridden: false,
    }
}

/// `.steno` sharing and bulk deletion.
fn sharing_samples() -> Value {
    let existing_project = ExistingProject { project_id: 1, name: "Nova".into(), archived: true };
    let merge = MergeOutcome {
        meeting_id: "m1".into(),
        sentences_added: 3,
        sentences_skipped_as_duplicates: 1,
        actions_added: 1,
        decisions_added: 0,
        refs_added: 0,
        summary_queued: true,
    };
    let left_out = |full: bool| list(full, left_out_meeting(true, LeftOutReason::Confidential));
    let preview = |full: bool| ProjectFilePreview { meetings: 2, left_out: left_out(full) };
    let exported = |full: bool| EncodedProjectFile { data: "UEsDBA==".into(), left_out: left_out(full) };
    let opened = |full: bool| OpenedFile { data: "UEsDBA==".into(), preview: share_preview(full) };
    let archive =
        |full: bool| EncodedSelectionArchive { data: "UEsDBA==".into(), name: "steno-reunions.zip".into(), share: selection_share(full) };
    let saved = |full: bool| SavedSelectionArchive { path: "/srv/nova/steno-reunions.zip".into(), share: selection_share(full) };
    let reasons = variants!(SelectionLeftOutReason: Confidential, Planned, Live, NotFound);
    let selection_left_outs: Vec<_> = reasons
        .into_iter()
        .map(|reason| selection_left_out(true, SelectedId::Meeting("m1".into()), reason))
        .chain([selection_left_out(false, SelectedId::Project(1), SelectionLeftOutReason::NotFound)])
        .collect();
    let left_out_meetings: Vec<_> = variants!(LeftOutReason: Confidential, Live)
        .into_iter()
        .map(|reason| left_out_meeting(true, reason))
        .chain([left_out_meeting(false, LeftOutReason::Live)])
        .collect();
    let skip_reasons = variants!(SkipReason: Live, Planned, NotFound, Failed);
    json!({
        "SharePreview": pair(share_preview(true), share_preview(false)),
        "SharedMeetingPreview": pair(shared_meeting(true), shared_meeting(false)),
        "SharedProjectPreview": pair(shared_project(true), shared_project(false)),
        "ExistingMeeting": pair(existing_meeting(true), existing_meeting(false)),
        "SharedProjectPreview['existing']": json!([existing_project]),
        "MergeCandidate": pair(merge_candidate(true), merge_candidate(false)),
        "MergeOutcome": json!([merge]),
        "ImportOutcome": import_outcomes(),
        "LeftOutMeeting": left_out_meetings,
        "ProjectFilePreview": pair(preview(true), preview(false)),
        "ProjectFileExport": pair(exported(true), exported(false)),
        "ProjectImportOutcome": pair(project_import(true), project_import(false)),
        "OpenedMeetingFile": pair(opened(true), opened(false)),
        // Arguments, read by hand in the API (`api::tests` has the core accept them).
        "ShareSelection": json!([{ "meetingIds": ["m1"] }, { "projectIds": [1] }]),
        "SelectionLeftOut": selection_left_outs,
        "SelectionShare": pair(selection_share(true), selection_share(false)),
        "SelectionArchive": pair(archive(true), archive(false)),
        "SavedSelectionArchive": pair(saved(true), saved(false)),
        "ArchiveFilePreview": pair(archive_preview_file(true), archive_preview_file(false)),
        "ArchivePreview": pair(
            ArchivePreview { files: vec![archive_preview_file(true)] },
            ArchivePreview { files: Vec::new() },
        ),
        "ArchiveFileOutcome": pair(archive_outcome_file(true), archive_outcome_file(false)),
        "ArchiveImportOutcome": pair(
            ArchiveImportOutcome { files: vec![archive_outcome_file(true)] },
            ArchiveImportOutcome { files: Vec::new() },
        ),
        "BulkSkipReason": skip_reasons,
        "BulkSkipped<string>": skip_reasons.map(|reason| Skipped { id: "m1".to_string(), title: None, reason }),
        "BulkOutcome<string>": pair(bulk(true, "m1".to_string()), bulk(false, "m1".to_string())),
        "BulkOutcome<number>": pair(bulk(true, 1_i64), bulk(false, 1_i64)),
    })
}

/// Agents, audio, wake word, permissions, doctor, local model, calendar, templates and skill.
fn system_samples() -> Value {
    let agents: Vec<_> = variants!(Support: Supported, Experimental, Generic)
        .into_iter()
        .map(|support| agent_info(true, support))
        .chain([agent_info(false, Support::Generic)])
        .collect();
    let model = |full: bool| ModelInfo { id: "model-1".into(), name: "Model 1".into(), note: full.then(|| "rapide".into()) };
    let devices: Vec<_> = ["builtin", "usb", "bluetooth", "virtual", "aggregate", "other"].map(audio_device).into();
    let wake_check =
        WakeCheck { warnings: vec!["mot court".into()], errors: Vec::new(), syllables: 2, history_count: 0, meetings_scanned: 3 };
    let variant_check = VariantCheck {
        accepted: vec!["stenno".into()],
        rejected: vec![Rejected { variant: "été".into(), reason: "mot courant".into() }],
    };
    let wake = |full: bool| WakeDetect::new(full.then(|| (Intent::Search, "la livraison".into())));
    let doctor = |full: bool, status: &str| DoctorItem {
        name: "Micro".into(),
        status: status.into(),
        message: "prêt".into(),
        fix: full.then(|| "brancher un micro".into()),
    };
    let custom = CustomTemplate { id: "demo".into(), name: "Démo".into(), instructions: "Trois points".into() };
    let template = Template {
        id: "demo".into(),
        name: "Démo".into(),
        description: "Compte rendu court".into(),
        instructions: "Trois points".into(),
        builtin: false,
    };
    let draft = TemplateDraft { name: "Démo".into(), instructions: "Trois points".into() };
    let participant =
        |full: bool| Participant { name: "Sacha".into(), email: full.then(|| "sacha@example.com".into()), source: "manual".into() };
    let upcoming =
        |full: bool| Upcoming { planned: list(full, meeting(true)), events: list(full, upcoming_event(true)), calendar: "granted".into() };
    let capabilities = AgentCapabilities { local_only: false, agent_features: true, local_summary: false, confidential_summary: true };
    json!({
        "AgentInfo": agents,
        "ModelInfo": pair(model(true), model(false)),
        "TestAgentResult": json!([TestAgentResult { ok: true, message: "OK".into(), duration_ms: 1200 }]),
        "AgentCapabilities": json!([capabilities]),
        "AgentTier": pair(agent_tier(true), agent_tier(false)),
        "AgentTiers": json!([TierChoices { search: agent_tier(true), summary: agent_tier(false), quick: agent_tier(false) }]),
        "AudioDevice": devices,
        "AudioDevices": pair(
            AudioDevices { inputs: vec![audio_device("usb")], outputs: vec![audio_device("builtin")] },
            AudioDevices::default(),
        ),
        "WakeCheck": json!([wake_check]),
        "VariantCheck": pair(variant_check, VariantCheck::default()),
        "WakeDetect": pair(wake(true), wake(false)),
        "WakeText": json!([WakeText { text: "Sténo".into() }]),
        "PermissionKind": PERMISSION_KINDS,
        "PermissionValue": variants!(PermissionValue: Granted, Denied, Unknown),
        "Permissions": pair(permissions(true), permissions(false)),
        "DoctorItem": json!([doctor(true, "error"), doctor(true, "warn"), doctor(false, "ok")]),
        "VoiceVerbs": json!([Settings::default().voice.verbs]),
        "CallApp": json!(settings(false).audio.call_apps),
        "CustomTemplate": json!([custom]),
        "ReportSettings": json!([Settings::default().report]),
        "ReportTemplate": json!([template]),
        "TemplateDraft": json!([draft]),
        "SkillStatus": pair(skill_status(true), skill_status(false)),
        "Participant": pair(participant(true), participant(false)),
        "PrepAnswer": json!([PrepAnswer { question: "Qui présente ?".into(), answer: "Sacha".into() }]),
        "CalendarAttendee": pair(attendee(true), attendee(false)),
        "UpcomingEvent": pair(upcoming_event(true), upcoming_event(false)),
        "Upcoming": pair(upcoming(true), upcoming(false)),
        "LocalModelQuality": pair(quality(true), quality(false)),
        "LocalModelEntry": pair(local_entry(true), local_entry(false)),
        "LocalDownload": pair(download(true), download(false)),
        "LocalModelStatus": pair(local_status(true), local_status(false)),
        "RecordingPreview": pair(
            RecordingPreview {
                path: "/home/demo/Atelier_Hublot.m4a".into(),
                file_name: "Atelier_Hublot.m4a".into(),
                size: 18_400_000,
                title: "Atelier Hublot".into(),
                started_at: some(AT),
            },
            RecordingPreview { path: "/home/demo/memo.ogg".into(), file_name: "memo.ogg".into(), size: 1_200, title: "memo".into(), started_at: None },
        ),
        "RecordingImport": pair(recording_import(true), recording_import(false)),
    })
}

/// Types nested in the meeting and project samples, enums, and the arguments the core reads.
fn nested_samples() -> Value {
    let detail = detail(true);
    let bare_speaker = Speaker { label: "Eux-2".into(), display_name: None };
    let bare_report = Report { provider: None, model: None, ..detail.report.clone().unwrap() };
    let bare_ref = ReportRef { title: None, url: None, note: None, ..detail.refs[0].clone() };
    let bare_draft = Draft { target: None, ..detail.drafts[0].clone() };
    let bare_import = MeetingImport { from: None, ..detail.import.clone().unwrap() };
    let check = |status| ActionCheck { status, evidence: "Brouillon présent".into(), url: None, checked_at: AT.into() };
    let mut checks: Vec<_> = variants!(CheckStatus: Done, InProgress, NotStarted, Unknown).into_iter().map(check).collect();
    checks.extend(action(true).check);
    let context = context(true);
    let project_detail = project_detail(true);
    let bare_status = ProjectStatus { context_proposal: None, ..project_detail.status.clone().unwrap() };
    let bare_job = ProjectJob { state: "pending".into(), error: None, finished_at: None };
    let settings = |full: bool| ProjectSettings {
        repo_ids: full.then(|| vec![1]),
        connectors: full.then(|| vec!["tracker".into()]),
        correlation: full.then_some(CorrelationMode::Off),
        confidential: full,
        retention_days: full.then_some(30),
        agent: full.then(TierChoices::default),
    };
    // Filters are arguments, left out of the request rather than `null`: only the full shape.
    let meeting_filter = MeetingFilter {
        query: some("vendredi"),
        from: some(AT),
        to: some(AT),
        correlated: Some(true),
        open_actions: Some(true),
        planned: Some(false),
        project_id: Some(1),
        no_project: Some(false),
        limit: Some(20),
        offset: Some(0),
    };
    let action_filter = ActionFilter { status: some("open"), owner: some("Eux-2"), from: some(AT), to: some(AT), project_id: Some(1) };
    json!({
        "Channel": variants!(Channel: Me, Them).map(Channel::as_str),
        "Intent": variants!(Intent: Search, Check, Note, Recap, Cancel, Stop, History),
        "Tier": variants!(Tier: Quick, Search, Summary),
        "Speaker": pair(detail.speakers[0].clone(), bare_speaker),
        "Note": pair(note(true), note(false)),
        "Extract": pair(extract(true), extract(false)),
        "ExtractSentence": pair(extract_sentence(true), extract_sentence(false)),
        "Report": pair(detail.report.clone().unwrap(), bare_report),
        "ReportVersion": detail.report_versions,
        "ReportRef": pair(detail.refs[0].clone(), bare_ref),
        "Draft": pair(detail.drafts[0].clone(), bare_draft),
        "MeetingImport": pair(detail.import.clone().unwrap(), bare_import),
        "ActionCheck": checks,
        "LiveCall": pair(
            CallState { active: true, app: some("teams"), app_name: some("Teams"), title: some("Point Nova") },
            CallState::default(),
        ),
        "ProjectBrief['last_meeting']": json!([BriefMeeting { id: "m1".into(), title: None, started_at: AT.into() }]),
        "ContextFile": context.files,
        "QuotaWait": json!([context.quota]),
        "JobFailure": json!([context.failure]),
        "Project": pair(project(true), project(false)),
        "ProjectFile": project_detail.files,
        "ProjectStatus": pair(project_detail.status.clone().unwrap(), bare_status),
        "ProjectJob": pair(project_detail.status_job.clone().unwrap(), bare_job),
        "ProjectSettings": pair(settings(true), settings(false)),
        "MeetingFilter": json!([meeting_filter]),
        "ActionFilter": json!([action_filter]),
    })
}

/// Each event as it is sent: those of the core through `to_wire`, those of the desktop app from
/// the payload types it emits.
fn event_samples() -> serde_json::Map<String, Value> {
    let core = [
        CoreEvent::Live(LiveState::default()),
        CoreEvent::Segment(segment(true)),
        CoreEvent::SegmentDeleted { meeting_id: "m1".into(), id: 1 },
        CoreEvent::Request(request(true)),
        CoreEvent::Report { meeting_id: "m1".into(), version: 2 },
        CoreEvent::MeetingsChanged,
        CoreEvent::StopPrompt,
        CoreEvent::Update(UpdateStatus { state: "checking".into(), ..update(false) }),
        CoreEvent::SettingsChanged(Box::new(settings(true))),
        CoreEvent::LocalModel(download(true)),
        CoreEvent::RecordingImport(recording_import(true)),
        CoreEvent::Notes { meeting_id: "m1".into() },
    ];
    let mut events: Vec<(&str, Value)> = core.iter().map(|e| e.to_wire().unwrap()).map(|(name, p)| (name, json!([p]))).collect();
    let island = |notch| IslandState { expanded: true, notch };
    events.extend([
        ("steno://navigate", json!([Navigate { route: "/meetings".into() }])),
        ("steno://island", pair(island(Some(Notch { width: 180.0, height: 32.0 })), island(None))),
        // The app emits `()`.
        ("steno://opened-files", json!([null])),
    ]);
    events.into_iter().map(|(name, payloads)| (format!("EventMap['{name}']"), payloads)).collect()
}

fn update(full: bool) -> UpdateStatus {
    UpdateStatus {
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
    }
}

/// Every sample, keyed by its type in `types.ts`.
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
        extract_id: full.then_some(3),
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
        keep_audio: full,
        ..LiveState::default()
    };
    let audio = MeetingAudio {
        meeting_id: "m1".into(),
        state: "kept".into(),
        bytes: 11_520_000,
        duration_s: 3_587.4,
        mime: Some("audio/mp4".into()),
        cuts: vec![[612.5, 640.2]],
        error: None,
        no_audio: vec![42],
    };
    let audio_failed = MeetingAudio {
        state: "failed".into(),
        error: Some("aucun encodeur audio trouvé (installez gstreamer1.0-tools, ffmpeg ou opus-tools)".into()),
        ..MeetingAudio::off("m1")
    };
    let meetings = json!({
        "MeetingAudio": pair(audio, audio_failed),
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
    });
    let mut all = event_samples();
    for group in [meetings, nested_samples(), sharing_samples(), system_samples()] {
        for (name, values) in group.as_object().unwrap() {
            assert!(all.insert(name.clone(), values.clone()).is_none(), "{name} is sampled twice");
        }
    }
    Value::Object(all)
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
