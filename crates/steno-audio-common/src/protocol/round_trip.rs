//! Round trips with the core's typed view of the protocol (`steno_protocol::SidecarCommand` and
//! `SidecarEvent`): every command the core can send parses here into the expected [`Command`],
//! and every message this sidecar sends deserializes on the core's side into the expected event.

use super::*;
use steno_protocol::{AudioDevice, CalendarAttendee, SidecarCommand, SidecarEvent, WatchApp};

/// Number of `SidecarCommand` variants: `command_index` stops compiling when one is added.
const COMMAND_VARIANTS: usize = 19;

fn command_index(c: &SidecarCommand) -> usize {
    match c {
        SidecarCommand::Watch { .. } => 0,
        SidecarCommand::Start { .. } => 1,
        SidecarCommand::SetInput { .. } => 2,
        SidecarCommand::Devices => 3,
        SidecarCommand::Play { .. } => 4,
        SidecarCommand::Stop => 5,
        SidecarCommand::Aside { .. } => 6,
        SidecarCommand::Mute { .. } => 7,
        SidecarCommand::Pause => 8,
        SidecarCommand::Resume => 9,
        SidecarCommand::WakeTest { .. } => 10,
        SidecarCommand::Diarize { .. } => 11,
        SidecarCommand::Retranscribe { .. } => 12,
        SidecarCommand::Permissions => 13,
        SidecarCommand::RequestPermission { .. } => 14,
        SidecarCommand::CalendarEvents { .. } => 15,
        SidecarCommand::Shutdown => 16,
        SidecarCommand::TranscribeFile { .. } => 17,
        SidecarCommand::CancelFile { .. } => 18,
    }
}

/// Number of `Outgoing` variants: `outgoing_index` stops compiling when one is added.
const OUTGOING_VARIANTS: usize = 15;

fn outgoing_index(o: &Outgoing) -> usize {
    match o {
        Outgoing::Ready { .. } => 0,
        Outgoing::Permissions(_) => 1,
        Outgoing::Call { .. } => 2,
        Outgoing::Segment(_) => 3,
        Outgoing::Level { .. } => 4,
        Outgoing::Devices(_) => 5,
        Outgoing::State(_) => 6,
        Outgoing::WakeTest { .. } => 7,
        Outgoing::Diarization { .. } => 8,
        Outgoing::Calendar { .. } => 9,
        Outgoing::Retranscription { .. } => 10,
        Outgoing::Error { .. } => 11,
        Outgoing::FileProgress { .. } => 12,
        Outgoing::FileSegment { .. } => 13,
        Outgoing::FileDone { .. } => 14,
    }
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn date(s: &str) -> Option<jiff::Timestamp> {
    Some(s.parse().unwrap())
}

fn commands() -> Vec<(SidecarCommand, Command)> {
    let item = RetranscribeItem { id: 42, file: "them.wav".into(), t0: 12.0, t1: 18.5 };
    let mut v = vec![
        (
            SidecarCommand::Watch {
                apps: vec![
                    WatchApp {
                        id: "teams".into(),
                        name: "Microsoft Teams".into(),
                        bundles: strings(&["teams-for-linux", "com.microsoft.teams2"]),
                    },
                    WatchApp { id: "slack".into(), name: "Slack".into(), bundles: strings(&["slack"]) },
                ],
            },
            Command::Watch(vec![
                WatchedApp::new("teams", "Microsoft Teams", &["teams-for-linux", "com.microsoft.teams2"]),
                WatchedApp::new("slack", "Slack", &["slack"]),
            ]),
        ),
        (
            SidecarCommand::Start {
                vocabulary: strings(&["Sténo", "Nova"]),
                silence_ms: 1200,
                keep_audio: true,
                audio_dir: "/tmp/steno/m1".into(),
                apps: strings(&["teams"]),
                input_device: Some("alsa_input.usb".into()),
                room: false,
                language: "fr".into(),
            },
            Command::Start(StartOptions {
                vocabulary: strings(&["Sténo", "Nova"]),
                silence_ms: 1200,
                keep_audio: true,
                audio_dir: Some("/tmp/steno/m1".into()),
                apps: strings(&["teams"]),
                input_device: Some(Some("alsa_input.usb".into())),
                room: false,
                language: Some("fr".into()),
            }),
        ),
        (
            SidecarCommand::Start {
                vocabulary: vec![],
                silence_ms: SILENCE_RANGE.1,
                keep_audio: false,
                audio_dir: "/tmp/steno/m2".into(),
                apps: vec![],
                input_device: None,
                room: true,
                language: String::new(),
            },
            Command::Start(StartOptions {
                silence_ms: SILENCE_RANGE.1,
                audio_dir: Some("/tmp/steno/m2".into()),
                input_device: Some(None),
                room: true,
                ..StartOptions::default()
            }),
        ),
        (SidecarCommand::SetInput { device: Some("alsa_input.usb".into()) }, Command::SetInput(Some("alsa_input.usb".into()))),
        (SidecarCommand::SetInput { device: None }, Command::SetInput(None)),
        (SidecarCommand::Devices, Command::Devices),
        (
            SidecarCommand::Play { sound: SOUNDS[0].into(), device: Some("bluez_output.headset".into()) },
            Command::Play { sound: SOUNDS[0].into(), device: Some("bluez_output.headset".into()) },
        ),
        (SidecarCommand::Play { sound: SOUNDS[0].into(), device: None }, Command::Play { sound: SOUNDS[0].into(), device: None }),
        (SidecarCommand::Stop, Command::Stop),
        (SidecarCommand::Aside { on: true }, Command::Aside(true)),
        (SidecarCommand::Mute { on: false }, Command::Mute(false)),
        (SidecarCommand::Pause, Command::Pause),
        (SidecarCommand::Resume, Command::Resume),
        (
            SidecarCommand::Diarize { meeting_id: "m1".into(), audio_dir: "/tmp/steno/m1".into(), file: None },
            Command::Diarize { meeting_id: "m1".into(), audio_dir: "/tmp/steno/m1".into(), file: "them.wav".into() },
        ),
        (
            SidecarCommand::Diarize { meeting_id: "m1".into(), audio_dir: "/tmp/steno/m1".into(), file: Some("me.wav".into()) },
            Command::Diarize { meeting_id: "m1".into(), audio_dir: "/tmp/steno/m1".into(), file: "me.wav".into() },
        ),
        (
            SidecarCommand::Retranscribe {
                meeting_id: "m1".into(),
                audio_dir: "/tmp/steno/m1".into(),
                language: "fr".into(),
                vocabulary: strings(&["Nova"]),
                items: vec![item.clone()],
            },
            Command::Retranscribe {
                meeting_id: "m1".into(),
                audio_dir: "/tmp/steno/m1".into(),
                language: "fr".into(),
                vocabulary: strings(&["Nova"]),
                items: vec![item],
            },
        ),
        (SidecarCommand::Permissions, Command::Permissions),
        (
            SidecarCommand::CalendarEvents { from: Some("2026-11-27T08:00:00+01:00".into()), to: Some("2026-11-28T08:00:00+01:00".into()) },
            Command::CalendarEvents { from: date("2026-11-27T08:00:00+01:00"), to: date("2026-11-28T08:00:00+01:00") },
        ),
        (SidecarCommand::CalendarEvents { from: None, to: None }, Command::CalendarEvents { from: None, to: None }),
        (SidecarCommand::Shutdown, Command::Shutdown),
        (
            SidecarCommand::TranscribeFile {
                request_id: "import-1".into(),
                file: "/tmp/enregistrements/atelier nova.m4a".into(),
                audio_dir: "/tmp/steno/import-1".into(),
                language: "fr".into(),
                vocabulary: strings(&["Nova", " Nova "]),
                diarize: true,
            },
            Command::TranscribeFile(FileRequest {
                request_id: "import-1".into(),
                file: "/tmp/enregistrements/atelier nova.m4a".into(),
                audio_dir: "/tmp/steno/import-1".into(),
                language: "fr".into(),
                vocabulary: strings(&["Nova"]),
                diarize: true,
            }),
        ),
        (SidecarCommand::CancelFile { request_id: "import-1".into() }, Command::CancelFile { request_id: "import-1".into() }),
    ];
    // Every duration the core may ask for is recorded as is: the core clamps to the same bounds.
    for seconds in [WAKE_TEST_SECONDS.0, 8, WAKE_TEST_SECONDS.1] {
        v.push((SidecarCommand::WakeTest { seconds, language: String::new() }, Command::WakeTest { seconds: f64::from(seconds) }));
        // The language hint is for the macOS recognizer: Parakeet on Linux takes none.
        v.push((SidecarCommand::WakeTest { seconds, language: "en".into() }, Command::WakeTest { seconds: f64::from(seconds) }));
    }
    for kind in PERMISSION_KINDS {
        v.push((SidecarCommand::RequestPermission { kind: kind.into() }, Command::RequestPermission(kind.into())));
    }
    v
}

#[test]
fn every_core_command_parses_into_the_expected_command() {
    let mut seen = [false; COMMAND_VARIANTS];
    for (command, expected) in commands() {
        seen[command_index(&command)] = true;
        // The core writes `serde_json::to_string(&command)` followed by "\n".
        let line = serde_json::to_string(&command).unwrap();
        assert_eq!(parse(&line), Ok(expected), "{line}");
    }
    let missing: Vec<usize> = (0..COMMAND_VARIANTS).filter(|i| !seen[*i]).collect();
    assert!(missing.is_empty(), "commands without a round trip: {missing:?}");
}

fn events() -> Vec<(Outgoing, SidecarEvent)> {
    let device = AudioDevice { id: "alsa_input.usb".into(), name: "Micro USB".into(), default: true, transport: "usb".into() };
    let output = AudioDevice { id: "bluez_output.headset".into(), name: "Casque".into(), default: false, transport: "bluetooth".into() };
    let turns = vec![Turn { t0: 1.0, t1: 2.5, speaker: "S1".into() }, Turn { t0: 3.0, t1: 4.25, speaker: "S2".into() }];
    let event = CalendarEvent {
        id: "evt-1".into(),
        title: "Point Nova".into(),
        start: "2026-11-27T09:30:00+01:00".into(),
        end: "2026-11-27T10:00:00+01:00".into(),
        all_day: false,
        location: None,
        url: Some("https://meet.example.org/nova".into()),
        notes: None,
        calendar: Some("Travail".into()),
        attendees: vec![CalendarAttendee {
            name: Some("Alex Martin".into()),
            email: Some("alex@example.org".into()),
            status: "accepted".into(),
            organizer: true,
            me: false,
        }],
        series: Some("evt-series".into()),
    };
    let items = vec![RetranscribedItem { id: 42, text: "Bonjour à tous.".into() }];
    let mut v = vec![
        (
            Outgoing::Ready { version: VERSION.into(), asr: "parakeet".into() },
            SidecarEvent::Ready { version: VERSION.into(), asr: "parakeet".into() },
        ),
        (
            Outgoing::Permissions(PermissionsSnapshot {
                microphone: PermissionValue::Granted,
                system_audio: PermissionValue::Granted,
                accessibility: PermissionValue::Unknown,
                calendar: PermissionValue::Denied,
            }),
            SidecarEvent::Permissions {
                microphone: "granted".into(),
                system_audio: "granted".into(),
                accessibility: "unknown".into(),
                calendar: "denied".into(),
            },
        ),
        (
            Outgoing::Call { active: true, app: "teams".into(), title: Some("Daily".into()) },
            SidecarEvent::Call { active: true, app: "teams".into(), title: Some("Daily".into()) },
        ),
        (
            Outgoing::Call { active: false, app: "slack".into(), title: None },
            SidecarEvent::Call { active: false, app: "slack".into(), title: None },
        ),
        (
            Outgoing::Segment(SegmentPayload {
                ts: "2026-11-26T10:41:12+01:00".into(),
                t0: 668.234,
                t1: 672.9,
                channel: Channel::Them,
                text: "On valide la date.".into(),
                private: true,
            }),
            SidecarEvent::Segment {
                ts: "2026-11-26T10:41:12+01:00".into(),
                t0: Some(668.23),
                t1: Some(672.9),
                channel: "them".into(),
                text: "On valide la date.".into(),
                private: true,
                speaker: None,
            },
        ),
        (Outgoing::Level { me: -12.34, them: f64::NEG_INFINITY }, SidecarEvent::Level { me: -12.3, them: 0.0 }),
        (
            Outgoing::Devices(AudioDevices { inputs: vec![device.clone()], outputs: vec![output.clone()] }),
            SidecarEvent::Devices { inputs: vec![device], outputs: vec![output] },
        ),
        (Outgoing::WakeTest { text: "steno cherche".into() }, SidecarEvent::WakeTest { text: "steno cherche".into() }),
        (
            Outgoing::Diarization { meeting_id: "m1".into(), turns: turns.clone() },
            SidecarEvent::Diarization { meeting_id: "m1".into(), turns },
        ),
        (Outgoing::Calendar { events: vec![event.clone()] }, SidecarEvent::Calendar { events: vec![event] }),
        (
            Outgoing::Retranscription { meeting_id: "m1".into(), items: items.clone() },
            SidecarEvent::Retranscription { meeting_id: "m1".into(), items },
        ),
    ];
    for (stage, done) in steno_protocol::FILE_STAGES.iter().zip([0.0, 301.256, 612.5]) {
        v.push((
            Outgoing::FileProgress { request_id: "import-1".into(), stage, done, total: 612.5 },
            SidecarEvent::FileProgress {
                request_id: "import-1".into(),
                stage: (*stage).into(),
                done: (done * 100.0f64).round() / 100.0,
                total: 612.5,
            },
        ));
    }
    v.push((
        Outgoing::FileSegment { request_id: "import-1".into(), t0: 1.254, t1: 4.5, text: "On valide la date.".into() },
        SidecarEvent::FileSegment { request_id: "import-1".into(), t0: 1.25, t1: 4.5, text: "On valide la date.".into() },
    ));
    v.push((
        Outgoing::FileDone { request_id: "import-1".into(), duration: 612.5, turns: turns_for_file() },
        SidecarEvent::FileDone { request_id: "import-1".into(), duration: 612.5, turns: turns_for_file() },
    ));
    for (state, name) in [(CaptureState::Listening, "listening"), (CaptureState::Paused, "paused"), (CaptureState::Stopped, "stopped")] {
        v.push((Outgoing::State(state), SidecarEvent::State { state: name.into() }));
    }
    for code in [
        ErrorCode::MicDenied,
        ErrorCode::SystemAudioDenied,
        ErrorCode::TapFailed,
        ErrorCode::DeviceChanged,
        ErrorCode::DeviceMissing,
        ErrorCode::RecordingFailed,
        ErrorCode::AsrFailed,
        ErrorCode::ModelMissing,
        ErrorCode::BadCommand,
        ErrorCode::DiarizeFailed,
        ErrorCode::RetranscribeFailed,
        ErrorCode::WakeTestFailed,
        ErrorCode::FileUnsupported,
        ErrorCode::FileDamaged,
        ErrorCode::FileProtected,
        ErrorCode::FileEmpty,
        ErrorCode::FileFailed,
        ErrorCode::FileCancelled,
    ] {
        v.push((
            Outgoing::Error { code, message: "Micro débranché.".into(), recoverable: true },
            SidecarEvent::Error { code: code.as_str().into(), message: "Micro débranché.".into(), recoverable: true },
        ));
    }
    v
}

fn turns_for_file() -> Vec<Turn> {
    vec![Turn { t0: 1.0, t1: 4.75, speaker: "S1".into() }, Turn { t0: 5.0, t1: 9.5, speaker: "S2".into() }]
}

#[test]
fn every_sidecar_message_reads_as_the_expected_core_event() {
    let mut seen = [false; OUTGOING_VARIANTS];
    for (message, expected) in events() {
        seen[outgoing_index(&message)] = true;
        let line = message.to_line();
        // The core reads one line at a time and parses it after trimming (`sidecar::parse_line`).
        let event: SidecarEvent = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(event, expected, "{line}");
    }
    let missing: Vec<usize> = (0..OUTGOING_VARIANTS).filter(|i| !seen[*i]).collect();
    assert!(missing.is_empty(), "messages without a round trip: {missing:?}");
}
