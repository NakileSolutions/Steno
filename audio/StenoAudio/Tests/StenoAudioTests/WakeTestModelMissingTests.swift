import Foundation
import XCTest
@testable import StenoAudioKit

/// The transcription model was never downloaded: every load fails.
private final class NoRecognizerBackend: SpeechBackend {
    let asrName = "test"
    func loadRecognizer() async throws -> SpeechRecognizer { throw SpeechModelError.unavailable("no model") }
    func loadVADFactory() async throws -> () -> VoiceActivityDetector { throw SpeechModelError.unavailable("no model") }
    func loadDiarizer() async throws -> SpeakerDiarizer { throw SpeechModelError.unavailable("no model") }
}

/// Codes of the `error` messages and the `state` values a controller sent, in order.
private final class SentLines {
    private let lock = NSLock()
    private var errors: [String] = []
    private var states: [String] = []

    func write(_ data: Data) -> Bool {
        guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return true }
        lock.lock()
        defer { lock.unlock() }
        if object["type"] as? String == "error", let code = object["code"] as? String { errors.append(code) }
        if object["type"] as? String == "state", let state = object["state"] as? String { states.append(state) }
        return true
    }

    func errorCodes() -> [String] {
        lock.lock(); defer { lock.unlock() }
        return errors
    }

    func stateValues() -> [String] {
        lock.lock(); defer { lock.unlock() }
        return states
    }

    /// Polls until `condition` holds, for at most 10 s.
    func wait(until condition: () -> Bool) async -> Bool {
        for _ in 0..<200 {
            if condition() { return true }
            try? await Task.sleep(nanoseconds: 50_000_000)
        }
        return condition()
    }
}

final class WakeTestModelMissingTests: XCTestCase {
    /// `model_missing` is reported once per failed load, but every wake-word test needs its own
    /// answer: the core would otherwise wait for it until its own timeout and blame the microphone.
    func testEveryWakeTestAnswersWhenTheModelIsMissing() async {
        let sent = SentLines()
        // Microphone refused: the in-person capture opens neither a microphone nor a tap, so
        // nothing here needs audio hardware. The test records the (silent) session microphone.
        let refused = MicrophoneAuthorization(status: { .denied }, request: { .denied })
        let controller = Controller(output: Output(writer: sent.write), backend: NoRecognizerBackend(),
                                    microphone: refused)
        await controller.handle(line: #"{"cmd":"start","room":true,"keep_audio":false,"apps":[]}"#)

        for expected in 1...2 {
            await controller.handle(.wakeTest(seconds: 0.2))
            let answered = await sent.wait { sent.errorCodes().filter { $0 == "wake_test_failed" }.count >= expected }
            XCTAssertTrue(answered, "wake-word test \(expected) got no answer; errors: \(sent.errorCodes())")
        }

        await controller.handle(.stop)
        let stopped = await sent.wait { sent.stateValues().last == "stopped" }
        XCTAssertTrue(stopped, "states: \(sent.stateValues())")
    }
}
