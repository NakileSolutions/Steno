import Foundation
import XCTest
@testable import StenoAudioKit

/// A diarizer that finds nobody speaking, as on a call where only the user spoke.
private final class SilentDiarizer: SpeakerDiarizer {
    func diarize(fileURL: URL) async throws -> [RawSpeakerTurn] {
        throw SpeakerDiarizerError.noSpeech
    }
}

/// Backend with only a diarizer: the live models are never asked for here.
private final class SilentDiarizerBackend: SpeechBackend {
    let asrName = "test"
    func loadRecognizer() async throws -> SpeechRecognizer { throw SpeechModelError.unavailable("not used in this test") }
    func loadVADFactory() async throws -> () -> VoiceActivityDetector { throw SpeechModelError.unavailable("not used in this test") }
    func loadDiarizer() async throws -> SpeakerDiarizer { SilentDiarizer() }
}

/// The messages a controller sent, parsed.
private final class SentMessages {
    private let lock = NSLock()
    private var messages: [[String: Any]] = []

    func write(_ data: Data) -> Bool {
        if let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] {
            lock.lock(); messages.append(object); lock.unlock()
        }
        return true
    }

    func all() -> [[String: Any]] {
        lock.lock(); defer { lock.unlock() }
        return messages
    }

    /// Waits (at most 10 s) until a message was sent.
    func waitForFirst(file: StaticString = #filePath, line: UInt = #line) async throws -> [String: Any] {
        for _ in 0..<200 {
            if let first = all().first { return first }
            try await Task.sleep(nanoseconds: 50_000_000)
        }
        XCTFail("no message sent", file: file, line: line)
        return [:]
    }
}

final class ControllerDiarizationTests: XCTestCase {
    func testADiarizationWithNoSpeechAnswersNoTurns() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("steno-diarize-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        XCTAssertTrue(FileManager.default.createFile(atPath: dir.appendingPathComponent("them.wav").path, contents: Data()))
        let sent = SentMessages()
        let controller = Controller(output: Output(writer: sent.write), backend: SilentDiarizerBackend())

        await controller.handle(.diarize(meetingId: "2026-11-26-daily", audioDir: dir.path, file: "them.wav"))
        let reply = try await sent.waitForFirst()

        XCTAssertEqual(reply["type"] as? String, "diarization", "no speech is an empty diarization, not an error: \(reply)")
        XCTAssertEqual(reply["meeting_id"] as? String, "2026-11-26-daily")
        XCTAssertEqual((reply["turns"] as? [Any])?.count, 0)
    }
}
