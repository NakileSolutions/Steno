import Foundation
import XCTest
@testable import StenoAudioKit

/// Records the language hint of every transcription.
private final class LanguageRecordingRecognizer: SpeechRecognizer {
    let name = "fake"
    private let lock = NSLock()
    private var hints: [String?] = []

    var languages: [String?] {
        lock.lock(); defer { lock.unlock() }
        return hints
    }

    func transcribe(_ samples: [Float]) async throws -> String {
        try await transcribeDetailed(samples, language: nil).text
    }

    func transcribeDetailed(_ samples: [Float], language: String?) async throws -> (text: String, confidence: Float?) {
        lock.lock(); hints.append(language); lock.unlock()
        return ("Steno, find the budget slides", nil)
    }
}

private final class LanguageRecordingBackend: SpeechBackend {
    let asrName = "fake"
    let recognizer = LanguageRecordingRecognizer()
    func loadRecognizer() async throws -> SpeechRecognizer { recognizer }
    func loadVADFactory() async throws -> () -> VoiceActivityDetector { throw SpeechModelError.unavailable("not used in this test") }
    func loadDiarizer() async throws -> SpeakerDiarizer { throw SpeechModelError.unavailable("not used in this test") }
}

/// The `wake_test` texts a controller sent.
private final class WakeTestTexts {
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

final class WakeTestLanguageTests: XCTestCase {
    /// During an English meeting, the wake-word test transcribes with the meeting's language, as
    /// live transcription does, not with the French filter that no hint stands for.
    func testTheWakeTestTranscribesInTheLanguageOfTheCapture() async {
        let backend = LanguageRecordingBackend()
        let texts = WakeTestTexts()
        // Microphone refused: the in-person capture opens neither a microphone nor a tap.
        let refused = MicrophoneAuthorization(status: { .denied }, request: { .denied })
        let controller = Controller(output: Output(writer: texts.write), backend: backend, microphone: refused)
        await controller.handle(line: #"{"cmd":"start","room":true,"keep_audio":false,"apps":[],"language":"en"}"#)

        await controller.handle(.wakeTest(seconds: 0.2))
        var answered = false
        for _ in 0..<200 where !answered {
            answered = !texts.all().isEmpty
            if !answered { try? await Task.sleep(nanoseconds: 50_000_000) }
        }
        XCTAssertEqual(texts.all(), ["Steno, find the budget slides"])
        XCTAssertEqual(backend.recognizer.languages.last, "en", "hints: \(backend.recognizer.languages)")

        await controller.handle(.stop)
    }
}
