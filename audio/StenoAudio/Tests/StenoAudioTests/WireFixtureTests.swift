import Foundation
import XCTest
@testable import StenoAudioKit

/// The golden files shared with `steno-protocol` (`crates/steno-protocol/tests/wire_fixtures.rs`):
///
/// - `fixtures/protocol/commands.jsonl` is written from the core's own `SidecarCommand` type:
///   every line must parse here into the expected command.
/// - `fixtures/protocol/events.jsonl` is what this sidecar encodes: the encoder must write exactly
///   these objects, and the Rust test parses every line into the event the core expects.
final class WireFixtureTests: XCTestCase {
    private func fixtureLines(_ name: String, file: StaticString = #filePath, line: UInt = #line) throws -> [String] {
        // audio/StenoAudio/Tests/StenoAudioTests/WireFixtureTests.swift → repository root.
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let url = root.appendingPathComponent("fixtures/protocol").appendingPathComponent(name)
        let text = try String(contentsOf: url, encoding: .utf8)
        let lines = text.split(separator: "\n").map(String.init)
        XCTAssertFalse(lines.isEmpty, "\(url.path) is empty", file: file, line: line)
        return lines
    }

    // MARK: Core → sidecar

    /// Wire name of a command. No `default`: a new command does not compile until it is named here.
    private func commandName(_ command: Command) -> String {
        switch command {
        case .watch: return "watch"
        case .start: return "start"
        case .setInput: return "set_input"
        case .devices: return "devices"
        case .play: return "play"
        case .stop: return "stop"
        case .aside: return "aside"
        case .mute: return "mute"
        case .pause: return "pause"
        case .resume: return "resume"
        case .wakeTest: return "wake_test"
        case .diarize: return "diarize"
        case .retranscribe: return "retranscribe"
        case .transcribeFile: return "transcribe_file"
        case .cancelFile: return "cancel_file"
        case .permissions: return "permissions"
        case .calendarEvents: return "calendar_events"
        case .requestPermission: return "request_permission"
        case .shutdown: return "shutdown"
        }
    }

    /// The commands of `commands.jsonl`, in the same order.
    private func expectedCommands() -> [Command] {
        var daily = StartOptions()
        daily.vocabulary = ["Hublot", "Kubernetes"]
        daily.silenceMs = 1000
        daily.keepAudio = true
        daily.audioDir = "/tmp/steno/2026-11-26-daily"
        daily.apps = ["teams"]
        daily.inputDevice = .systemDefault
        daily.language = "fr"

        var workshop = StartOptions()
        workshop.silenceMs = 800
        workshop.audioDir = "/tmp/steno/2026-11-27-atelier"
        workshop.inputDevice = .uid("usb-casque-42")
        workshop.room = true
        workshop.language = "en"

        // No language: the field is left out, and the sidecar keeps its default.
        var noLanguage = StartOptions()
        noLanguage.silenceMs = 1200
        noLanguage.audioDir = "/tmp/steno/2026-11-28-point"
        noLanguage.inputDevice = .systemDefault

        let iso = ISO8601DateFormatter()
        return [
            .watch([
                WatchedApp(id: "teams", name: "Microsoft Teams", bundlePrefixes: ["com.microsoft.teams2", "com.microsoft.teams"]),
                WatchedApp(id: "meet", name: "Google Meet", bundlePrefixes: ["com.google.Chrome"]),
            ]),
            .start(daily),
            .start(workshop),
            .start(noLanguage),
            .setInput(.systemDefault),
            .setInput(.uid("usb-casque-42")),
            .devices,
            .play(sound: .detect, device: .systemDefault),
            .play(sound: .detect, device: .uid("BuiltInSpeakerDevice")),
            .stop,
            .aside(on: true),
            .mute(on: false),
            .pause,
            .resume,
            .wakeTest(seconds: 8),
            .diarize(meetingId: "2026-11-26-daily", audioDir: "/tmp/steno/2026-11-26-daily", file: "them.wav"),
            .diarize(meetingId: "2026-11-27-atelier", audioDir: "/tmp/steno/2026-11-27-atelier", file: "me.wav"),
            .retranscribe(meetingId: "2026-11-26-daily", audioDir: "/tmp/steno/2026-11-26-daily", language: "fr",
                          vocabulary: ["Hublot"],
                          items: [RetranscribeItem(id: 12, file: "them.wav", t0: 3.5, t1: 7.25),
                                  RetranscribeItem(id: 13, file: "me.wav", t0: 8, t1: 11)]),
            .transcribeFile(FileTranscriptionRequest(requestId: "import-7f3a", file: "/tmp/enregistrements/atelier nova.m4a",
                                                     audioDir: "/tmp/steno/import-7f3a", language: "fr",
                                                     vocabulary: ["Hublot"], diarize: true)),
            .transcribeFile(FileTranscriptionRequest(requestId: "import-8b21", file: "/tmp/enregistrements/memo.ogg",
                                                     audioDir: "/tmp/steno/import-8b21", language: "en")),
            .cancelFile(requestId: "import-7f3a"),
            .permissions,
            .requestPermission(.systemAudio),
            .calendarEvents(from: iso.date(from: "2026-11-26T00:00:00+01:00"), to: iso.date(from: "2026-12-03T00:00:00+01:00")),
            .calendarEvents(from: nil, to: nil),
            .shutdown,
        ]
    }

    func testEveryCommandOfTheCoreParses() throws {
        let lines = try fixtureLines("commands.jsonl")
        let expected = expectedCommands()
        XCTAssertEqual(lines.count, expected.count, "one expected command per line of commands.jsonl")
        for (line, want) in zip(lines, expected) {
            XCTAssertEqual(CommandParser.parse(line), .success(want), line)
        }
        let all: Set<String> = [
            "watch", "start", "set_input", "devices", "play", "stop", "aside", "mute", "pause", "resume",
            "wake_test", "diarize", "retranscribe", "transcribe_file", "cancel_file", "permissions", "calendar_events", "request_permission", "shutdown",
        ]
        XCTAssertEqual(Set(expected.map(commandName)), all, "every command is in commands.jsonl")
    }

    // MARK: Sidecar → core

    /// Wire type of a message. No `default`: a new message does not compile until it is named here.
    private func messageType(_ message: OutgoingMessage) -> String {
        switch message {
        case .ready: return "ready"
        case .permissions: return "permissions"
        case .call: return "call"
        case .segment: return "segment"
        case .level: return "level"
        case .devices: return "devices"
        case .state: return "state"
        case .wakeTest: return "wake_test"
        case .diarization: return "diarization"
        case .calendar: return "calendar"
        case .retranscription: return "retranscription"
        case .fileProgress: return "file_progress"
        case .fileSegment: return "file_segment"
        case .fileDone: return "file_done"
        case .error: return "error"
        }
    }

    /// Wire name of a code. No `default`: a new code does not compile until it is named here.
    private func codeName(_ code: ErrorCode) -> String {
        switch code {
        case .micDenied: return "mic_denied"
        case .systemAudioDenied: return "system_audio_denied"
        case .tapFailed: return "tap_failed"
        case .deviceChanged: return "device_changed"
        case .deviceMissing: return "device_missing"
        case .recordingFailed: return "recording_failed"
        case .asrFailed: return "asr_failed"
        case .modelMissing: return "model_missing"
        case .badCommand: return "bad_command"
        case .diarizeFailed: return "diarize_failed"
        case .retranscribeFailed: return "retranscribe_failed"
        case .wakeTestFailed: return "wake_test_failed"
        case .fileUnsupported: return "file_unsupported"
        case .fileDamaged: return "file_damaged"
        case .fileProtected: return "file_protected"
        case .fileEmpty: return "file_empty"
        case .fileFailed: return "file_failed"
        case .fileCancelled: return "file_cancelled"
        }
    }

    /// The messages of `events.jsonl`, in the same order.
    private func messages() -> [OutgoingMessage] {
        [
            .ready(version: "0.9.1", asr: "parakeet-tdt-v3"),
            .permissions(PermissionsSnapshot(microphone: .granted, systemAudio: .denied, accessibility: .unknown, calendar: .granted)),
            .call(active: true, app: "teams", title: "Daily flotte"),
            .call(active: false, app: "zoom", title: nil),
            .segment(SegmentPayload(ts: "2026-11-26T10:41:12+01:00", t0: 668.2, t1: 672.91, channel: .me,
                                    text: "Sténo, cherche les erreurs du service de réservation", isPrivate: false)),
            .segment(SegmentPayload(ts: "2026-11-26T10:41:20+01:00", t0: 673.5, t1: 675.25, channel: .them,
                                    text: "On regarde ça demain.", isPrivate: true, speaker: "S2")),
            .level(me: -32.5, them: -24.1),
            .devices(AudioDeviceList(
                inputs: [
                    AudioDeviceInfo(id: "BuiltInMicrophoneDevice", name: "Micro MacBook", isDefault: true, transport: .builtin),
                    AudioDeviceInfo(id: "usb-casque-42", name: "Casque USB", isDefault: false, transport: .usb),
                ],
                outputs: [
                    AudioDeviceInfo(id: "BuiltInSpeakerDevice", name: "Haut-parleurs MacBook", isDefault: true, transport: .builtin),
                ])),
            .state(.listening),
            .state(.paused),
            .state(.stopped),
            .wakeTest(text: "Sténo, ouvre le tableau des tâches"),
            .diarization(meetingId: "2026-11-26-daily", turns: [
                DiarizationTurn(t0: 0, t1: 12.5, speaker: "S1"),
                DiarizationTurn(t0: 12.5, t1: 30.25, speaker: "S2"),
            ]),
            .calendar(events: [
                CalendarEvent(id: "evt-1", title: "Point d'équipe", start: "2026-11-27T09:30:00+01:00",
                              end: "2026-11-27T10:00:00+01:00", allDay: false, location: "Salle Hublot",
                              url: "https://visio.exemple.org/point", notes: "Ordre du jour : livraison du module de cartes.",
                              calendar: "Travail",
                              attendees: [
                                  CalendarAttendee(name: "Alex Martin", email: "alex.martin@exemple.org", status: "accepted",
                                                   organizer: true, me: false),
                                  CalendarAttendee(name: nil, email: "moi@exemple.org", status: "pending", organizer: false, me: true),
                              ],
                              series: "serie-point-hebdo"),
                CalendarEvent(id: "evt-2", title: "Congé", start: "2026-11-30T00:00:00+01:00", end: "2026-12-01T00:00:00+01:00",
                              allDay: true, location: nil, url: nil, notes: nil, calendar: nil, attendees: []),
            ]),
            .retranscription(meetingId: "2026-11-26-daily", items: [
                RetranscribedItem(id: 12, text: "On livre le module vendredi."),
                RetranscribedItem(id: 13, text: ""),
            ]),
            .fileProgress(requestId: "import-7f3a", stage: .decode, done: 0, total: 612.5),
            .fileProgress(requestId: "import-7f3a", stage: .transcribe, done: 301.25, total: 612.5),
            .fileProgress(requestId: "import-7f3a", stage: .diarize, done: 612.5, total: 612.5),
            .fileSegment(requestId: "import-7f3a", t0: 1.25, t1: 4.5, text: "On commence par le point sur Hublot."),
            .fileDone(requestId: "import-7f3a", duration: 612.5, turns: [
                DiarizationTurn(t0: 1, t1: 4.75, speaker: "S1"),
                DiarizationTurn(t0: 5, t1: 9.5, speaker: "S2"),
            ]),
            .fileDone(requestId: "import-8b21", duration: 31, turns: []),
            .error(code: .micDenied, message: "Accès au micro refusé.", recoverable: false),
            .error(code: .systemAudioDenied, message: "Accès à l'audio du système refusé.", recoverable: false),
            .error(code: .tapFailed, message: "Capture de l'app impossible.", recoverable: true),
            .error(code: .deviceChanged, message: "Le micro a changé.", recoverable: true),
            .error(code: .deviceMissing, message: DeviceMessages.inputMissing("usb-casque-42"), recoverable: true),
            .error(code: .recordingFailed, message: "Enregistrement de la réunion impossible.", recoverable: true),
            .error(code: .asrFailed, message: "Transcription impossible.", recoverable: true),
            .error(code: .modelMissing, message: "Modèle de transcription indisponible.", recoverable: false),
            .error(code: .badCommand, message: CommandParseError.unknownCommand("danse").message, recoverable: true),
            .error(code: .diarizeFailed, message: "Diarisation impossible.", recoverable: true),
            .error(code: .retranscribeFailed, message: "Retranscription impossible.", recoverable: true),
            .error(code: .wakeTestFailed, message: "Transcription du test impossible.", recoverable: true),
            .error(code: .fileUnsupported, message: "Format de fichier non pris en charge.", recoverable: true),
            .error(code: .fileDamaged, message: "Fichier endommagé ou incomplet.", recoverable: true),
            .error(code: .fileProtected, message: "Fichier protégé (DRM).", recoverable: true),
            .error(code: .fileEmpty, message: "Aucune piste audio dans ce fichier.", recoverable: true),
            .error(code: .fileFailed, message: "Transcription du fichier impossible.", recoverable: true),
            .error(code: .fileCancelled, message: "Transcription du fichier annulée.", recoverable: true),
        ]
    }

    func testEveryMessageIsEncodedAsTheCoreReadsIt() throws {
        let lines = try fixtureLines("events.jsonl")
        let sent = messages()
        XCTAssertEqual(lines.count, sent.count, "one message per line of events.jsonl")
        for (line, message) in zip(lines, sent) {
            let encoded = try Output.encodeLine(message)
            let got = try XCTUnwrap(try JSONSerialization.jsonObject(with: encoded) as? [String: Any])
            let want = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
            // Same object, key order aside.
            XCTAssertEqual(NSDictionary(dictionary: got), NSDictionary(dictionary: want),
                           "encoded: \(String(decoding: encoded, as: UTF8.self))expected: \(line)")
        }

        let types: Set<String> = [
            "ready", "permissions", "call", "segment", "level", "devices", "state", "wake_test",
            "diarization", "calendar", "retranscription", "file_progress", "file_segment", "file_done", "error",
        ]
        XCTAssertEqual(Set(sent.map(messageType)), types, "every message type is in events.jsonl")
        let codes: [String] = sent.compactMap {
            if case let .error(code, _, _) = $0 { return codeName(code) }
            return nil
        }
        XCTAssertEqual(Set(codes), [
            "mic_denied", "system_audio_denied", "tap_failed", "device_changed", "device_missing", "recording_failed",
            "asr_failed", "model_missing", "bad_command", "diarize_failed", "retranscribe_failed", "wake_test_failed",
            "file_unsupported", "file_damaged", "file_protected", "file_empty", "file_failed", "file_cancelled",
        ], "every error code is in events.jsonl")
    }
}
