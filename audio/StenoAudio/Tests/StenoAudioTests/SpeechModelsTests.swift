@testable import StenoAudioKit
import XCTest

private final class FakeDiarizer: SpeakerDiarizer {
    func diarize(fileURL: URL) async throws -> [RawSpeakerTurn] { [] }
}

/// Counts model loads; nothing is downloaded or run.
private final class CountingBackend: SpeechBackend {
    let asrName = "fake"
    var diarizerLoads = 0

    func loadRecognizer() async throws -> SpeechRecognizer {
        throw SpeechModelError.unavailable("not used in this test")
    }

    func loadVADFactory() async throws -> () -> VoiceActivityDetector {
        throw SpeechModelError.unavailable("not used in this test")
    }

    func loadDiarizer() async throws -> SpeakerDiarizer {
        diarizerLoads += 1
        return FakeDiarizer()
    }
}

private final class FakeModel {}

private final class TrackedRecognizer: SpeechRecognizer, FinalRecognizer {
    let name = "fake"
    func transcribe(_ samples: [Float]) async throws -> String { "" }
}

private final class TrackedVAD: VoiceActivityDetector {
    let name = "silero"
    let frameSize = 512
    let model: FakeModel
    init(model: FakeModel) { self.model = model }
    func speechProbability(_ frame: [Float]) async throws -> Float { 0 }
}

private final class TrackedDiarizer: SpeakerDiarizer {
    func diarize(fileURL: URL) async throws -> [RawSpeakerTurn] { [] }
}

/// Records, at each load, which of the models loaded before are still alive.
///
/// `SpeechModels` hands models out through `Task` results. A finished task keeps its result until
/// the concurrency runtime drops its own reference to the task, which can happen just after the
/// awaiting caller has resumed: a model that `SpeechModels` already released may outlive it by a
/// moment. Each load therefore waits, up to `releaseGrace`, for the earlier models to be freed
/// before recording which ones are still alive. A model that `SpeechModels` still references never
/// gets freed, so it is still reported once the grace period is over.
private final class TrackingBackend: SpeechBackend {
    let asrName = "fake"
    var releaseGrace: Duration
    private var loaded: [(String, () -> Bool)] = []
    private(set) var aliveAtLoad: [String: [String]] = [:]

    init(releaseGrace: Duration = .seconds(2)) {
        self.releaseGrace = releaseGrace
    }

    private func track(_ name: String, _ object: AnyObject) async {
        let clock = ContinuousClock()
        let deadline = clock.now + releaseGrace
        while loaded.contains(where: { $0.1() }), clock.now < deadline {
            try? await Task.sleep(for: .milliseconds(1))
        }
        aliveAtLoad[name] = loaded.filter { $0.1() }.map(\.0)
        loaded.append((name, { [weak object] in object != nil }))
    }

    func loadRecognizer() async throws -> SpeechRecognizer {
        let r = TrackedRecognizer()
        await track("asr", r)
        return r
    }

    func loadVADFactory() async throws -> () -> VoiceActivityDetector {
        let model = FakeModel()
        await track("vad", model)
        return { TrackedVAD(model: model) }
    }

    func loadDiarizer() async throws -> SpeakerDiarizer {
        let d = TrackedDiarizer()
        await track("diarizer", d)
        return d
    }

    func loadFinalRecognizer(language: String) async throws -> FinalRecognizer {
        let r = TrackedRecognizer()
        await track("final", r)
        return r
    }
}

final class SpeechModelsTests: XCTestCase {
    func testPrefetchFreesEachModelBeforeLoadingTheNext() async {
        let backend = TrackingBackend()
        let models = SpeechModels(backend: backend, forceEnergyVAD: false)
        let code = await Spikes.prefetchModels(models: models)
        XCTAssertEqual(code, 0)
        // Every model was loaded, and none of the earlier ones was still in memory by then
        // (they used to pile up to ~2.4 GB during `make install`).
        XCTAssertEqual(backend.aliveAtLoad.keys.sorted(), ["asr", "diarizer", "final", "vad"])
        for (name, alive) in backend.aliveAtLoad {
            XCTAssertEqual(alive, [], "still loaded when \(name) was loaded: \(alive)")
        }
    }

    func testDiarizerIsCachedUntilReleased() async throws {
        let backend = CountingBackend()
        let models = SpeechModels(backend: backend, forceEnergyVAD: true)
        let first = try await models.diarizer(captureRunning: false)
        let second = try await models.diarizer(captureRunning: false)
        XCTAssertTrue(first === second)
        XCTAssertEqual(backend.diarizerLoads, 1)

        await models.releaseDiarizer()
        _ = try await models.diarizer(captureRunning: false)
        XCTAssertEqual(backend.diarizerLoads, 2)
    }

    func testUnloadAlsoFreesTheDiarizer() async throws {
        let backend = CountingBackend()
        let models = SpeechModels(backend: backend, forceEnergyVAD: true)
        _ = try await models.diarizer(captureRunning: false)

        // End of listening: the diarizer must not survive it (it used to stay for the whole
        // life of the process when a diarization had failed).
        await models.unload()
        _ = try await models.diarizer(captureRunning: false)
        XCTAssertEqual(backend.diarizerLoads, 2, "unload() must drop the cached diarizer")
    }

    /// Loads the live ASR and VAD models, as a capture does, without keeping them.
    private func loadLiveModels(_ models: SpeechModels, _ backend: TrackingBackend) async {
        // The ASR model is meant to stay loaded while the VAD loads: no release to wait for.
        let grace = backend.releaseGrace
        backend.releaseGrace = .zero
        _ = await models.recognizer()
        _ = await models.makeVAD()
        backend.releaseGrace = grace
    }

    func testRetranscriptionFreesLiveModelsWhenNoCaptureRuns() async throws {
        let backend = TrackingBackend()
        let models = SpeechModels(backend: backend, forceEnergyVAD: false)
        await loadLiveModels(models, backend)

        // Just after `stop`: the deferred unload has not run yet when the core asks for the
        // retranscription. Parakeet and Silero must be gone before Canary is loaded.
        _ = try await models.finalRecognizer(language: "en", captureRunning: false)
        XCTAssertEqual(backend.aliveAtLoad["final"], [])
    }

    func testDiarizationFreesLiveModelsWhenNoCaptureRuns() async throws {
        let backend = TrackingBackend()
        let models = SpeechModels(backend: backend, forceEnergyVAD: false)
        await loadLiveModels(models, backend)

        _ = try await models.diarizer(captureRunning: false)
        XCTAssertEqual(backend.aliveAtLoad["diarizer"], [])
    }

    func testBatchJobsKeepLiveModelsWhileACaptureRuns() async throws {
        // The live models are expected to stay alive: waiting for their release would only
        // slow the test down.
        let backend = TrackingBackend(releaseGrace: .zero)
        let models = SpeechModels(backend: backend, forceEnergyVAD: false)
        await loadLiveModels(models, backend)

        // A new meeting started right after the previous one: its models stay loaded.
        _ = try await models.finalRecognizer(language: "en", captureRunning: true)
        _ = try await models.diarizer(captureRunning: true)
        XCTAssertEqual(backend.aliveAtLoad["final"]?.sorted(), ["asr", "vad"])
        XCTAssertEqual(backend.aliveAtLoad["diarizer"]?.sorted(), ["asr", "vad"])
    }
}
