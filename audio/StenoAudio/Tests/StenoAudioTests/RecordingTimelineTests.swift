import Foundation
import XCTest
@testable import StenoAudioKit

private final class SilentVAD: VoiceActivityDetector {
    let name = "test"
    let frameSize = 512
    func speechProbability(_ frame: [Float]) async throws -> Float { 0 }
}

private final class UnusedBackend: SpeechBackend {
    let asrName = "test"
    func loadRecognizer() async throws -> SpeechRecognizer { throw SpeechModelError.unavailable("unused") }
    func loadVADFactory() async throws -> () -> VoiceActivityDetector { throw SpeechModelError.unavailable("unused") }
    func loadDiarizer() async throws -> SpeakerDiarizer { throw SpeechModelError.unavailable("unused") }
}

/// Errors a pipeline reported, in order.
private final class ReportedErrors {
    private let lock = NSLock()
    private var errors: [(ErrorCode, String)] = []

    func add(_ code: ErrorCode, _ message: String) {
        lock.lock(); errors.append((code, message)); lock.unlock()
    }

    func all() -> [(ErrorCode, String)] {
        lock.lock(); defer { lock.unlock() }
        return errors
    }
}

final class RecordingTimelineTests: XCTestCase {
    private func temporaryDirectory() -> URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("steno-timeline-\(UUID().uuidString)")
    }

    @available(macOS 14.2, *)
    func testPartialFramesAndRepeatedGapsPreserveExactWavOffsets() async throws {
        for initial in [1, 100, 511, 512] {
            let dir = temporaryDirectory()
            defer { try? FileManager.default.removeItem(at: dir) }
            let url = dir.appendingPathComponent("me.wav")
            let wav = try WavWriter(url: url)
            let models = SpeechModels(backend: UnusedBackend())
            let pipeline = ChannelPipeline(channel: .me, sessionStartUptime: 0, silenceMs: 1000,
                vocabulary: [], models: models, wav: wav, meter: LevelMeter(),
                onSegment: { _, _, _ in XCTFail("silent VAD must not emit speech") },
                onError: { _, _ in XCTFail("unexpected pipeline error") })
            for (offset, count, value) in [(0, initial, Float(0.25)), (16_000, 512, 0.5), (32_000, 100, 0.25), (48_000, 512, 0.5)] {
                pipeline.feed([Float](repeating: value, count: count), uptime: Double(offset + count) / 16_000)
            }
            // No ASR task or model is needed: finish closes the queued input stream.
            await pipeline.finish()
            let elapsed = await pipeline.runVADLoop(vad: SilentVAD())
            let bytes = try Data(contentsOf: url)
            XCTAssertEqual(elapsed, 48_512)
            XCTAssertEqual((bytes.count - 44) / 2, elapsed)
            XCTAssertTrue(bytes[(44 + initial * 2)..<(44 + 16_000 * 2)].allSatisfy { $0 == 0 })
            XCTAssertEqual(Array(bytes[(44 + 16_000 * 2)..<(46 + 16_000 * 2)]), [255, 63])
            XCTAssertEqual(Array(bytes[(44 + 48_000 * 2)..<(46 + 48_000 * 2)]), [255, 63])
        }
    }

    func testWavSizeLimitIsAnErrorNotASilentDrop() throws {
        let dir = temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let url = dir.appendingPathComponent("me.wav")
        XCTAssertTrue(FileManager.default.createFile(atPath: url.path, contents: nil))
        // One sample left before the 4 GiB limit.
        let handle = try FileHandle(forWritingTo: url)
        let writer = WavWriter(url: url, handle: handle, dataBytes: UInt32.max - 68)
        try writer.append([0.5])
        XCTAssertThrowsError(try writer.append([0.5])) { error in
            XCTAssertEqual("\(error)", "limite de 4 Gio du format WAV atteinte")
        }
        XCTAssertThrowsError(try writer.appendSilence(1))
        XCTAssertEqual(try Data(contentsOf: url).count, 2)
    }

    @available(macOS 14.2, *)
    func testFailingRecordingIsReportedOnceAndListeningGoesOn() async throws {
        let dir = temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let me = dir.appendingPathComponent("me.wav")
        let them = dir.appendingPathComponent("them.wav")
        for url in [me, them] { XCTAssertTrue(FileManager.default.createFile(atPath: url.path, contents: nil)) }
        let readOnly = try FileHandle(forReadingFrom: me)
        let writable = try FileHandle(forWritingTo: them)
        let writers: [(WavWriter, String)] = [
            // A handle that cannot write, as when the disk is full from the first write.
            (WavWriter(url: me, handle: readOnly, dataBytes: 0), "me.wav"),
            // 4 GiB WAV limit reached after one second of audio (about 37 hours at 16 kHz).
            (WavWriter(url: them, handle: writable, dataBytes: UInt32.max - 66 - 32_000), "them.wav"),
        ]
        for (wav, file) in writers {
            let reported = ReportedErrors()
            let pipeline = ChannelPipeline(channel: .me, sessionStartUptime: 0, silenceMs: 1000,
                vocabulary: [], models: SpeechModels(backend: UnusedBackend()), wav: wav, meter: LevelMeter(),
                onSegment: { _, _, _ in XCTFail("silent VAD must not emit speech") },
                onError: { code, message in reported.add(code, message) })
            // Several seconds of audio, with a gap (silence written to the WAV) in the middle.
            for (offset, count) in [(0, 16_000), (16_000, 16_000), (64_000, 16_000), (80_000, 512)] {
                pipeline.feed([Float](repeating: 0.25, count: count), uptime: Double(offset + count) / 16_000)
            }
            await pipeline.finish()
            let elapsed = await pipeline.runVADLoop(vad: SilentVAD())
            // Listening went on to the end of the stream.
            XCTAssertEqual(elapsed, 80_512)
            let errors = reported.all()
            XCTAssertEqual(errors.count, 1, "\(file): \(errors)")
            XCTAssertEqual(errors.first?.0, .recordingFailed)
            let message = errors.first?.1 ?? ""
            XCTAssertTrue(message.hasPrefix("L'audio de la réunion n'est plus enregistré (\(file) : "), message)
            XCTAssertTrue(message.hasSuffix(") : la transcription en direct continue."), message)
        }
        XCTAssertEqual(try Data(contentsOf: them).count, 32_000)
    }

    func testRestartPreservesSamplesAndAlignsBothChannels() throws {
        let dir = temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let me = dir.appendingPathComponent("me.wav")
        let them = dir.appendingPathComponent("them.wav")
        // Stale size fields simulate a crash between header refreshes.
        try (WavWriter.header(sampleRate: 16_000, dataBytes: 0) + Data([1, 0, 2, 0, 3, 0])).write(to: me)
        try (WavWriter.header(sampleRate: 16_000, dataBytes: 2) + Data([4, 0])).write(to: them)
        let a = try WavWriter(url: me)
        let b = try WavWriter(url: them)
        try WavWriter.alignPair(a, b)
        XCTAssertEqual(a.durationSeconds, 3.0 / 16_000)
        XCTAssertEqual(a.durationSeconds, b.durationSeconds)
        try a.append([0.5])
        try b.append([-0.5])
        try a.close()
        try b.close()
        XCTAssertEqual(Array(try Data(contentsOf: me).dropFirst(44)), [1, 0, 2, 0, 3, 0, 255, 63])
        XCTAssertEqual(Array(try Data(contentsOf: them).dropFirst(44)), [4, 0, 0, 0, 0, 0, 1, 192])
    }

    func testInvalidRecordingsArePreservedBeforeReplacement() throws {
        let dir = temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        for bytes in [Data("broken".utf8), WavWriter.header(sampleRate: 16_000, dataBytes: 0) + Data([1]),
                      WavWriter.header(sampleRate: 48_000, dataBytes: 0)] {
            let url = dir.appendingPathComponent("me.wav")
            try bytes.write(to: url)
            let writer = try WavWriter(url: url)
            try writer.close()
            let backups = try FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
                .filter { $0.lastPathComponent.contains(".corrupt-") }
            XCTAssertTrue(try backups.contains { try Data(contentsOf: $0) == bytes })
            XCTAssertEqual(try Data(contentsOf: url).count, 44)
        }
    }
}
