import Foundation
import XCTest
@testable import StenoAudioKit

// The replies the core waits for: each command that expects an answer gets it, for the meeting it
// named, and after the end of the capture when it reads the recordings. Nothing here needs audio
// hardware: captures are in person with the microphone refused (no microphone, no process tap).
// `shutdown` is left out: it ends the process (`exit(0)`).

private final class PaddedRecognizer: SpeechRecognizer {
    let name = "fake"
    func transcribe(_ samples: [Float]) async throws -> String { "  Sténo, ouvre le tableau des tâches \n" }
}

private final class FixedFinalRecognizer: FinalRecognizer {
    let name = "fake-final"
    func transcribe(_ samples: [Float]) async throws -> String { "On livre le module vendredi." }
}

private final class TwoSpeakersDiarizer: SpeakerDiarizer {
    func diarize(fileURL: URL) async throws -> [RawSpeakerTurn] {
        [RawSpeakerTurn(speakerId: "spk_b", start: 0, end: 1.5),
         RawSpeakerTurn(speakerId: "spk_a", start: 1.6, end: 3)]
    }
}

private final class FakeBackend: SpeechBackend {
    let asrName = "fake"
    func loadRecognizer() async throws -> SpeechRecognizer { PaddedRecognizer() }
    func loadVADFactory() async throws -> () -> VoiceActivityDetector { throw SpeechModelError.unavailable("energy VAD in tests") }
    func loadDiarizer() async throws -> SpeakerDiarizer { TwoSpeakersDiarizer() }
    func loadFinalRecognizer(language: String) async throws -> FinalRecognizer { FixedFinalRecognizer() }
}

/// The messages a controller wrote, parsed, in order (periodic `level` messages left out).
private final class Replies {
    private let lock = NSLock()
    private var messages: [[String: Any]] = []

    lazy var output = Output(writer: { [weak self] data in
        self?.append(data)
        return true
    })

    private func append(_ data: Data) {
        guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              object["type"] as? String != "level" else { return }
        lock.lock(); messages.append(object); lock.unlock()
    }

    var all: [[String: Any]] {
        lock.lock(); defer { lock.unlock() }
        return messages
    }

    var types: [String] { all.compactMap { $0["type"] as? String } }

    func first(_ type: String) -> [String: Any]? {
        all.first { $0["type"] as? String == type }
    }

    /// Waits (at most 10 s) for a message of `type`.
    func wait(for type: String, file: StaticString = #filePath, line: UInt = #line) async -> [String: Any] {
        for _ in 0..<200 {
            if let m = first(type) { return m }
            try? await Task.sleep(nanoseconds: 50_000_000)
        }
        XCTFail("no \(type) message; got \(types)", file: file, line: line)
        return [:]
    }
}

final class ControllerRepliesTests: XCTestCase {
    private let startLine = #"{"cmd":"start","room":true,"keep_audio":false,"apps":[]}"#
    private var audioDir: URL!

    override func setUpWithError() throws {
        audioDir = FileManager.default.temporaryDirectory.appendingPathComponent("steno-replies-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: audioDir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: audioDir)
    }

    private func makeController(_ replies: Replies) -> Controller {
        let refused = MicrophoneAuthorization(status: { .denied }, request: { .denied })
        return Controller(output: replies.output, backend: FakeBackend(), microphone: refused)
    }

    /// A `stop` that finds no capture (already stopped, or a core that lost track) still gets its
    /// `stopped`: the core waits for it before going back to idle.
    func testStopWithoutACaptureStillAnswersStopped() async {
        let replies = Replies()
        let controller = makeController(replies)
        await controller.handle(line: #"{"cmd":"stop"}"#)
        let state = await replies.wait(for: "state")
        XCTAssertEqual(state["state"] as? String, "stopped")
    }

    /// The diarization of a meeting comes after its capture has stopped (the recording is complete
    /// only then) and names the meeting it was asked for.
    func testDiarizationAfterStopAnswersTheAskedMeeting() async throws {
        XCTAssertTrue(FileManager.default.createFile(atPath: audioDir.appendingPathComponent("them.wav").path, contents: Data()))
        let replies = Replies()
        let controller = makeController(replies)
        await controller.handle(line: startLine)
        await controller.handle(line: #"{"cmd":"stop"}"#)
        await controller.handle(.diarize(meetingId: "2026-11-26-daily", audioDir: audioDir.path, file: "them.wav"))

        let diarization = await replies.wait(for: "diarization")
        XCTAssertEqual(diarization["meeting_id"] as? String, "2026-11-26-daily")
        let turns = try XCTUnwrap(diarization["turns"] as? [[String: Any]])
        XCTAssertEqual(turns.compactMap { $0["speaker"] as? String }, ["S1", "S2"], "speakers named by first turn")
        let types = replies.types
        let stopped = try XCTUnwrap(types.lastIndex(of: "state"))
        let answered = try XCTUnwrap(types.firstIndex(of: "diarization"))
        XCTAssertLessThan(stopped, answered, "the diarization follows the end of the capture: \(types)")
        XCTAssertEqual(replies.all[stopped]["state"] as? String, "stopped")
    }

    /// The retranscription names the meeting it was asked for and gives the new text of each
    /// sentence by id.
    func testRetranscriptionAnswersTheAskedMeeting() async throws {
        let writer = try WavWriter(url: audioDir.appendingPathComponent("them.wav"))
        try writer.append([Float](repeating: 0.1, count: 3 * 16_000))
        try writer.close()
        let replies = Replies()
        let controller = makeController(replies)

        await controller.handle(.retranscribe(meetingId: "2026-11-26-daily", audioDir: audioDir.path, language: "fr",
                                              vocabulary: [], items: [RetranscribeItem(id: 7, file: "them.wav", t0: 0.5, t1: 2)]))

        let retranscription = await replies.wait(for: "retranscription")
        XCTAssertEqual(retranscription["meeting_id"] as? String, "2026-11-26-daily")
        let items = try XCTUnwrap(retranscription["items"] as? [[String: Any]])
        XCTAssertEqual(items.count, 1, "items: \(items)")
        XCTAssertEqual(items.first?["id"] as? Int, 7)
        XCTAssertEqual(items.first?["text"] as? String, "On livre le module vendredi.")
    }

    /// During a capture, the wake-word test answers with the raw text, trimmed.
    func testTheWakeTestAnswersWithTheTrimmedText() async {
        let replies = Replies()
        let controller = makeController(replies)
        await controller.handle(line: startLine)
        await controller.handle(.wakeTest(seconds: 0.2))
        let wake = await replies.wait(for: "wake_test")
        XCTAssertEqual(wake["text"] as? String, "Sténo, ouvre le tableau des tâches")
        await controller.handle(.stop)
    }

    /// `permissions` is answered with every permission the core shows.
    func testPermissionsAreReportedOnRequest() async {
        let replies = Replies()
        let controller = makeController(replies)
        await controller.handle(line: #"{"cmd":"permissions"}"#)
        let permissions = await replies.wait(for: "permissions")
        for key in ["microphone", "system_audio", "accessibility", "calendar"] {
            XCTAssertNotNil(permissions[key] as? String, "\(key) missing: \(permissions)")
        }
    }
}
