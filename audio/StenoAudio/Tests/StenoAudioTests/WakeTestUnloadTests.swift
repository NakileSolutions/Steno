import Foundation
import XCTest
@testable import StenoAudioKit

private final class WakeWordRecognizer: SpeechRecognizer {
    let name = "fake"
    func transcribe(_ samples: [Float]) async throws -> String { "Sténo, ouvre le tableau des tâches" }
}

/// Keeps a weak reference to the last recognizer it loaded, to see when it is freed.
private final class WeakTrackingBackend: SpeechBackend {
    let asrName = "fake"
    private let lock = NSLock()
    private weak var last: WakeWordRecognizer?

    var recognizerAlive: Bool {
        lock.lock(); defer { lock.unlock() }
        return last != nil
    }

    func loadRecognizer() async throws -> SpeechRecognizer {
        let r = WakeWordRecognizer()
        lock.lock(); last = r; lock.unlock()
        return r
    }

    func loadVADFactory() async throws -> () -> VoiceActivityDetector { throw SpeechModelError.unavailable("not used in this test") }
    func loadDiarizer() async throws -> SpeakerDiarizer { throw SpeechModelError.unavailable("not used in this test") }
}

/// The `wake_test` texts a controller sent.
private final class WakeTestAnswers {
    private let lock = NSLock()
    private var texts: [String] = []

    func write(_ data: Data) -> Bool {
        if let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
           object["type"] as? String == "wake_test", let text = object["text"] as? String {
            lock.lock(); texts.append(text); lock.unlock()
        }
        return true
    }

    func all() -> [String] {
        lock.lock(); defer { lock.unlock() }
        return texts
    }
}

/// Polls until `condition` holds, for at most 10 s.
private func eventually(_ condition: () -> Bool) async -> Bool {
    for _ in 0..<200 {
        if condition() { return true }
        try? await Task.sleep(nanoseconds: 50_000_000)
    }
    return condition()
}

final class WakeTestUnloadTests: XCTestCase {
    /// The "test the wake word" button in Settings, outside any meeting: once the test answered,
    /// the transcription model leaves memory, as at the end of a capture.
    func testAWakeTestOutsideACaptureFreesTheModel() async {
        let backend = WeakTrackingBackend()
        let answers = WakeTestAnswers()
        let granted = MicrophoneAuthorization(status: { .granted }, request: { .granted })
        let controller = Controller(output: Output(writer: answers.write), backend: backend, microphone: granted,
                                    recordMic: { seconds, _ in [Float](repeating: 0, count: Int(seconds * 16000)) })

        await controller.handle(.wakeTest(seconds: 0.2))
        let answered = await eventually { answers.all().count == 1 }
        XCTAssertTrue(answered, "the wake-word test must answer")
        XCTAssertEqual(answers.all(), ["Sténo, ouvre le tableau des tâches"])

        // A finished `Task` may keep the model a moment after it was released (AGENTS.md).
        let freed = await eventually { !backend.recognizerAlive }
        XCTAssertTrue(freed, "the transcription model must not stay in memory after a test outside a capture")
    }
}
