@testable import StenoAudioKit
import XCTest

/// No model is available: the pipelines fall back to the energy VAD and nothing is transcribed.
private final class NoModelBackend: SpeechBackend {
    let asrName = "fake"

    func loadRecognizer() async throws -> SpeechRecognizer {
        throw SpeechModelError.unavailable("not used in this test")
    }

    func loadVADFactory() async throws -> () -> VoiceActivityDetector {
        throw SpeechModelError.unavailable("not used in this test")
    }

    func loadDiarizer() async throws -> SpeakerDiarizer {
        throw SpeechModelError.unavailable("not used in this test")
    }
}

/// The macOS microphone prompt, left open until the test answers it.
private final class HeldMicrophonePrompt {
    private let lock = NSLock()
    private var waiting: [CheckedContinuation<PermissionValue, Never>] = []
    private var answered: PermissionValue?

    var authorization: MicrophoneAuthorization {
        MicrophoneAuthorization(status: { [self] in currentAnswer ?? .unknown },
                                request: { [self] in await ask() })
    }

    private var currentAnswer: PermissionValue? {
        lock.lock()
        defer { lock.unlock() }
        return answered
    }

    private func ask() async -> PermissionValue {
        await withCheckedContinuation { continuation in
            lock.lock()
            if let answered {
                lock.unlock()
                continuation.resume(returning: answered)
                return
            }
            waiting.append(continuation)
            lock.unlock()
        }
    }

    func answer(_ value: PermissionValue) {
        lock.lock()
        answered = value
        let resumed = waiting
        waiting = []
        lock.unlock()
        for continuation in resumed { continuation.resume(returning: value) }
    }
}

/// The JSON lines the controller wrote on its "stdout".
private final class CapturedOutput {
    private let lock = NSLock()
    private var messages: [[String: Any]] = []

    lazy var output = Output(writer: { [weak self] data in
        self?.append(data)
        return true
    })

    private func append(_ data: Data) {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }
        lock.lock()
        messages.append(object)
        lock.unlock()
    }

    /// Messages other than the periodic `level` ones.
    var protocolMessages: [[String: Any]] {
        lock.lock()
        defer { lock.unlock() }
        return messages.filter { $0["type"] as? String != "level" }
    }

    func states() -> [String] {
        protocolMessages.filter { $0["type"] as? String == "state" }.compactMap { $0["state"] as? String }
    }

    func errorCodes() -> [String] {
        protocolMessages.filter { $0["type"] as? String == "error" }.compactMap { $0["code"] as? String }
    }

    /// Polls until `condition` holds, for at most `timeout` seconds.
    func wait(timeout: TimeInterval = 10, until condition: () -> Bool) async -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if condition() { return true }
            try? await Task.sleep(nanoseconds: 20_000_000)
        }
        return condition()
    }
}

final class ControllerTests: XCTestCase {
    // In-person meeting: microphone only, no process tap and no voice processing. With the prompt
    // held open, no microphone is opened either: nothing here needs audio hardware.
    private let startLine = #"{"cmd":"start","room":true,"keep_audio":false,"apps":[]}"#

    /// Commands are handled one after the other, each awaited before the next, as the protocol
    /// loop of `StenoAudioMain` does.
    private func runCommandLoop(_ controller: Controller, _ lines: [String]) -> Task<Void, Never> {
        Task {
            for line in lines { await controller.handle(line: line) }
        }
    }

    func testCommandsAreHandledWhileTheMicrophonePromptIsOpen() async {
        let prompt = HeldMicrophonePrompt()
        let captured = CapturedOutput()
        let controller = Controller(output: captured.output, backend: NoModelBackend(),
                                    microphone: prompt.authorization)

        let loop = runCommandLoop(controller, [
            startLine,
            #"{"cmd":"pause"}"#,
            #"{"cmd":"aside","on":true}"#,
            #"{"cmd":"stop"}"#,
        ])

        let stopped = await captured.wait { captured.states().last == "stopped" }
        XCTAssertTrue(stopped, "stop must not wait for the user to answer the microphone prompt; states: \(captured.states())")
        XCTAssertEqual(captured.states(), ["listening", "paused", "stopped"])

        // The answer comes after the capture stopped: it starts nothing and reports nothing.
        prompt.answer(.denied)
        await loop.value
        let lateError = await captured.wait(timeout: 1) { captured.errorCodes().contains("mic_denied") }
        XCTAssertFalse(lateError, "an answer for a stopped capture must be ignored")
    }

    func testTheMicrophoneAnswerIsAppliedToTheRunningCapture() async {
        let prompt = HeldMicrophonePrompt()
        let captured = CapturedOutput()
        let controller = Controller(output: captured.output, backend: NoModelBackend(),
                                    microphone: prompt.authorization)

        await runCommandLoop(controller, [startLine]).value
        let listening = await captured.wait { captured.states() == ["listening"] }
        XCTAssertTrue(listening, "states: \(captured.states())")
        XCTAssertFalse(captured.errorCodes().contains("mic_denied"))

        prompt.answer(.denied)
        let reported = await captured.wait { captured.errorCodes().contains("mic_denied") }
        XCTAssertTrue(reported, "a refusal given while listening must be reported; errors: \(captured.errorCodes())")

        await runCommandLoop(controller, [#"{"cmd":"stop"}"#]).value
        let stopped = await captured.wait { captured.states().last == "stopped" }
        XCTAssertTrue(stopped)
    }
}
