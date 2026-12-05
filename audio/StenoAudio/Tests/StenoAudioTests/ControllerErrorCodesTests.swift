import Foundation
import XCTest
@testable import StenoAudioKit

/// Backend without any model: every load fails, as when the models were never downloaded.
private final class MissingModelsBackend: SpeechBackend {
    let asrName = "test"
    func loadRecognizer() async throws -> SpeechRecognizer { throw SpeechModelError.unavailable("no model") }
    func loadVADFactory() async throws -> () -> VoiceActivityDetector { throw SpeechModelError.unavailable("no model") }
    func loadDiarizer() async throws -> SpeakerDiarizer { throw SpeechModelError.unavailable("no model") }
}

/// Codes of the `error` messages a controller sent, in order.
private final class SentErrors {
    private let lock = NSLock()
    private var codes: [String] = []

    func write(_ data: Data) -> Bool {
        if let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
           object["type"] as? String == "error", let code = object["code"] as? String {
            lock.lock(); codes.append(code); lock.unlock()
        }
        return true
    }

    func all() -> [String] {
        lock.lock(); defer { lock.unlock() }
        return codes
    }

    /// Waits (at most 10 s) until `count` errors were sent.
    func wait(for count: Int, file: StaticString = #filePath, line: UInt = #line) async throws {
        for _ in 0..<200 {
            if all().count >= count { return }
            try await Task.sleep(nanoseconds: 50_000_000)
        }
        XCTFail("\(count) error(s) expected, got \(all())", file: file, line: line)
    }
}

final class ControllerErrorCodesTests: XCTestCase {
    /// The core recognises a failed diarization or retranscription by its code, whatever the
    /// message says (the `error` event does not name the command it answers).
    @available(macOS 14.2, *)
    func testFailedDiarizationAndRetranscriptionCarryTheirOwnCode() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("steno-controller-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let sent = SentErrors()
        let controller = Controller(output: Output(writer: sent.write), backend: MissingModelsBackend())

        // Audio file missing.
        await controller.handle(.diarize(meetingId: "m1", audioDir: dir.path, file: "them.wav"))
        try await sent.wait(for: 1)
        // Diarization models unavailable.
        XCTAssertTrue(FileManager.default.createFile(atPath: dir.appendingPathComponent("them.wav").path, contents: Data()))
        await controller.handle(.diarize(meetingId: "m1", audioDir: dir.path, file: "them.wav"))
        try await sent.wait(for: 2)
        // Retranscription model unavailable.
        await controller.handle(.retranscribe(meetingId: "m1", audioDir: dir.path, language: "fr", vocabulary: [], items: []))
        try await sent.wait(for: 3)

        XCTAssertEqual(sent.all(), ["diarize_failed", "diarize_failed", "retranscribe_failed"])
    }
}
