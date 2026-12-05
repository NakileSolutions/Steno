import Foundation
import XCTest
@testable import StenoAudioKit

/// Speech when the frame is loud, silence otherwise.
private final class LoudnessVAD: VoiceActivityDetector {
    let name = "test"
    let frameSize = 512
    func speechProbability(_ frame: [Float]) async throws -> Float {
        frame.contains { abs($0) > 0.1 } ? 1 : 0
    }
}

private final class FixedRecognizer: SpeechRecognizer {
    let name = "test"
    func transcribe(_ samples: [Float]) async throws -> String { "On reprend après la pause de midi" }
}

private final class SpeakingBackend: SpeechBackend {
    let asrName = "test"
    func loadRecognizer() async throws -> SpeechRecognizer { FixedRecognizer() }
    func loadVADFactory() async throws -> () -> VoiceActivityDetector { { LoudnessVAD() } }
    func loadDiarizer() async throws -> SpeakerDiarizer { throw SpeechModelError.unavailable("unused") }
}

/// Utterances handed to `onSegment` (called from the ASR task).
private final class UtteranceLog {
    private let lock = NSLock()
    private var items: [Utterance] = []

    func append(_ u: Utterance) {
        lock.lock()
        items.append(u)
        lock.unlock()
    }

    var all: [Utterance] {
        lock.lock()
        defer { lock.unlock() }
        return items
    }
}

final class SleepTimestampTests: XCTestCase {
    func testClockShiftAppliesFromTheSampleWhereItWasMeasured() {
        var shifts = ClockShifts()
        XCTAssertFalse(shifts.observe(position: 1_000, offset: 0.4))
        XCTAssertTrue(shifts.observe(position: 16_000, offset: 600))
        XCTAssertFalse(shifts.observe(position: 32_000, offset: 600.5))
        XCTAssertTrue(shifts.observe(position: 48_000, offset: -30), "a wall clock set back is followed too")
        XCTAssertEqual(shifts.offset(endingAt: 16_000), 0, "an utterance ending at the sleep was said before it")
        XCTAssertEqual(shifts.offset(endingAt: 16_001), 600)
        XCTAssertEqual(shifts.offset(endingAt: 48_000), 600)
        XCTAssertEqual(shifts.offset(endingAt: 60_000), -30)
    }

    @available(macOS 14.2, *)
    func testSentencesAfterASleepCarryTheTimeSlept() async throws {
        let start = Date(timeIntervalSince1970: 1_800_000_000)
        let log = UtteranceLog()
        let pipeline = ChannelPipeline(
            channel: .me, sessionStartUptime: 1_000, sessionStartDate: start, silenceMs: 1000,
            vocabulary: [], models: SpeechModels(backend: SpeakingBackend(), forceEnergyVAD: false),
            wav: nil, meter: LevelMeter(),
            onSegment: { utterance, _, _ in log.append(utterance) },
            onError: { _, message in XCTFail("unexpected pipeline error: \(message)") })
        pipeline.start()
        // 100 ms blocks: 1 s of speech, 10 minutes of sleep (systemUptime stops, the wall clock
        // does not), 1 s of speech, 2 s of silence.
        let runs: [(value: Float, blocks: Int, slept: Double)] = [(0.5, 10, 0), (0.5, 10, 600), (0, 20, 600)]
        var position = 0
        for (value, blocks, slept) in runs {
            for _ in 0..<blocks {
                position += 1_600
                let elapsed = Double(position) / 16_000
                pipeline.feed([Float](repeating: value, count: 1_600), uptime: 1_000 + elapsed,
                              date: start.addingTimeInterval(elapsed + slept))
            }
        }
        await pipeline.finish()

        let u = log.all
        XCTAssertEqual(u.count, 2, "the sleep ends the sentence")
        guard u.count == 2 else { return }
        XCTAssertLessThanOrEqual(u[0].endSample, 16_000)
        XCTAssertEqual(u[0].clockShift, 0, accuracy: 0.01)
        XCTAssertEqual(u[1].t1, 2.1, accuracy: 0.2, "t0/t1 stay on the sample clock")
        XCTAssertEqual(u[1].clockShift, 600, accuracy: 0.01)
        let ts = CaptureSession.segmentDate(start: start, utterance: u[1])
        XCTAssertEqual(ts.timeIntervalSince(start), 600 + u[1].t1, accuracy: 0.01)
    }
}
