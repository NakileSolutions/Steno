import AVFoundation
import Foundation
import XCTest
@testable import StenoAudioKit

// `transcribe_file`: decoding of generated files (no recording is committed), sentence cutting by
// excerpt, error codes, cancellation, and the controller's replies. Every sound is synthesized here:
// tone bursts separated by silences, which the energy voice detection takes for sentences.

/// Bursts of a 220 Hz tone (`seconds` each) separated by `gap` seconds of silence, at `rate`.
private func bursts(_ count: Int, seconds: Double = 2, gap: Double = 1.5, rate: Double = 16_000) -> [Float] {
    var out = [Float](repeating: 0, count: Int(gap * rate))
    for _ in 0..<count {
        out += (0..<Int(seconds * rate)).map { Float(0.3 * sin(2 * Double.pi * 220 * Double($0) / rate)) }
        out += [Float](repeating: 0, count: Int(gap * rate))
    }
    return out
}

/// Writes `samples` (mono, at `rate`) to `url` in the format its settings ask for.
private func writeAudio(_ samples: [Float], rate: Double, to url: URL, settings: [String: Any]) throws {
    let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: rate, channels: 1))
    let file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
    let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(samples.count)))
    buffer.frameLength = AVAudioFrameCount(samples.count)
    samples.withUnsafeBufferPointer { src in
        buffer.floatChannelData?[0].update(from: src.baseAddress!, count: samples.count)
    }
    try file.write(from: buffer)
}

private final class NumberedRecognizer {
    private(set) var lengths: [Int] = []
    func recognize(_ samples: [Float]) async throws -> String {
        lengths.append(samples.count)
        return "  Phrase numéro \(lengths.count) sur le projet Hublot. "
    }
}

/// A recording of `seconds` that is never held in memory: each read makes its excerpt (one 2 s
/// burst every 60 s, silence otherwise) and the largest read is recorded.
private final class GeneratedClipSource: AudioClipSource {
    let length: Int
    private(set) var reads = 0
    private(set) var largestRead = 0

    init(seconds: Int) { length = seconds * 16_000 }

    func read(_ range: Range<Int>) throws -> [Float] {
        reads += 1
        largestRead = max(largestRead, range.count)
        return range.map { i in
            let inMinute = i % (60 * 16_000)
            return inMinute >= 10 * 16_000 && inMinute < 12 * 16_000 ? Float(0.3 * sin(Double(i) * 0.0864)) : 0
        }
    }
}

final class FileTranscriberTests: XCTestCase {
    private var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("steno-file-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: dir)
    }

    private func decode(_ url: URL, cancel: CancelFlag = CancelFlag()) async throws -> (Double, URL) {
        let out = dir.appendingPathComponent(FileTranscriptionRequest.decodedFile)
        var reported: [Double] = []
        let seconds = try await MediaDecoder.decode(url, to: out, cancel: cancel) { done, _ in reported.append(done) }
        XCTAssertEqual(reported.first, 0, "progress starts at 0")
        XCTAssertEqual(reported.last ?? 0, seconds, accuracy: 0.01, "and ends with the whole file")
        return (seconds, out)
    }

    /// WAV, M4A (AAC) and FLAC at their own rates and channel layouts all become the same 16 kHz
    /// mono WAV, the length of the original.
    func testEveryGeneratedFormatDecodesTo16kMono() async throws {
        let samples44 = bursts(2, rate: 44_100)
        let length = Double(samples44.count) / 44_100
        let cases: [(String, [String: Any])] = [
            ("point.wav", [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 44_100, AVNumberOfChannelsKey: 1,
                           AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false]),
            ("point.m4a", [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 44_100, AVNumberOfChannelsKey: 1]),
            ("point.flac", [AVFormatIDKey: kAudioFormatFLAC, AVSampleRateKey: 44_100, AVNumberOfChannelsKey: 1]),
        ]
        for (name, settings) in cases {
            let url = dir.appendingPathComponent(name)
            try writeAudio(samples44, rate: 44_100, to: url, settings: settings)
            let (seconds, wav) = try await decode(url)
            XCTAssertEqual(seconds, length, accuracy: 0.1, name)
            let reader = try WavClipReader(wav)
            XCTAssertEqual(Double(reader.length) / 16_000, seconds, accuracy: 0.01, name)
            // The burst of the original is in the decoded audio, at its place.
            let burst = try reader.read(Int(2.0 * 16_000)..<Int(3.0 * 16_000))
            XCTAssertGreaterThan(AudioLevel.dbfs(burst), -20, name)
            let silence = try reader.read(0..<Int(1.0 * 16_000))
            XCTAssertLessThan(AudioLevel.dbfs(silence), -40, name)
        }
    }

    func testGarbageIsDamagedOrUnsupportedAndNothingIsLeft() async throws {
        let url = dir.appendingPathComponent("faux.mp3")
        try Data("ceci n'est pas de l'audio, seulement du texte".utf8).write(to: url)
        do {
            _ = try await decode(url)
            XCTFail("garbage decoded")
        } catch let error as FileImportError {
            XCTAssertTrue([.fileDamaged, .fileUnsupported].contains(error.code), "\(error)")
        }
    }

    /// Containers AVFoundation reads only in part, made by an installed ffmpeg (skipped without
    /// one): Ogg Opus decodes; FLAC in Ogg and WebM are unsupported, not damaged.
    func testOggAndWebMAreReadOrSaidUnsupported() async throws {
        guard let ffmpeg = ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"].first(where: FileManager.default.isExecutableFile)
        else { throw XCTSkip("ffmpeg missing: Ogg and WebM not tested") }
        func make(_ name: String, _ codec: [String]) throws -> URL {
            let url = dir.appendingPathComponent(name)
            let p = Process()
            p.executableURL = URL(fileURLWithPath: ffmpeg)
            p.arguments = ["-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=2"] + codec + [url.path]
            try p.run()
            p.waitUntilExit()
            try XCTSkipIf(p.terminationStatus != 0, "this ffmpeg cannot write \(name)")
            return url
        }
        let opus = try make("memo.ogg", ["-c:a", "libopus"])
        let (seconds, _) = try await decode(opus)
        XCTAssertEqual(seconds, 2, accuracy: 0.1)
        for (name, codec) in [("point.ogg", ["-c:a", "flac"]), ("point.webm", ["-c:a", "libopus"])] {
            let url = try make(name, codec)
            do {
                _ = try await decode(url)
                XCTFail("\(name) decoded")
            } catch let error as FileImportError {
                XCTAssertEqual(error.code, .fileUnsupported, name)
            }
        }
    }

    func testAFileWithoutSoundIsEmpty() async throws {
        let url = dir.appendingPathComponent("court.wav")
        try writeAudio([Float](repeating: 0, count: 1_600), rate: 16_000, to: url,
                       settings: [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16_000, AVNumberOfChannelsKey: 1])
        do {
            _ = try await decode(url)
            XCTFail("a tenth of a second decoded")
        } catch let error as FileImportError {
            XCTAssertEqual(error.code, .fileEmpty)
        }
    }

    func testACancelledDecodeStops() async throws {
        let url = dir.appendingPathComponent("long.wav")
        try writeAudio(bursts(4), rate: 16_000, to: url,
                       settings: [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16_000, AVNumberOfChannelsKey: 1])
        let cancel = CancelFlag()
        cancel.cancel()
        do {
            _ = try await decode(url, cancel: cancel)
            XCTFail("decoded although cancelled")
        } catch let error as FileImportError {
            XCTAssertEqual(error, .cancelled)
        }
    }

    func testErrorsMapToTheirCodes() {
        let avError = { (code: AVError.Code) in NSError(domain: AVFoundationErrorDomain, code: code.rawValue) }
        XCTAssertEqual(MediaDecoder.classify(avError(.fileFormatNotRecognized)).code, .fileUnsupported)
        XCTAssertEqual(MediaDecoder.classify(avError(.decoderNotFound)).code, .fileUnsupported)
        XCTAssertEqual(MediaDecoder.classify(avError(.contentIsProtected)), .protected)
        XCTAssertEqual(MediaDecoder.classify(avError(.decodeFailed)).code, .fileDamaged)
        // -11800, AVFoundation's generic error (also a cut or corrupt MP3/M4A): damaged. Only FLAC
        // found inside an Ogg file is said unsupported, from its codec, before reading.
        XCTAssertEqual(MediaDecoder.classify(avError(.unknown)).code, .fileDamaged)
        XCTAssertEqual(MediaDecoder.classify(FileImportError.cancelled), .cancelled)
    }

    /// Each burst becomes one sentence at its place in the file, read 30 s at a time.
    func testSentencesAreCutAndTimedFromExcerpts() async throws {
        let recognizer = NumberedRecognizer()
        var sentences: [(Double, Double, String)] = []
        var progress: [Double] = []
        let sent = try await FileTranscriber.transcribe(
            source: InMemoryClipSource(samples: bursts(3)), vad: EnergyVAD(), language: "fr",
            corrector: VocabularyCorrector(vocabulary: ["Hublot"]), cancel: CancelFlag(),
            recognize: recognizer.recognize, progress: { progress.append($0) },
            emit: { sentences.append(($0, $1, $2)) })
        XCTAssertEqual(sent, 3)
        XCTAssertEqual(sentences.map(\.2), ["Phrase numéro 1 sur le projet Hublot.", "Phrase numéro 2 sur le projet Hublot.",
                                            "Phrase numéro 3 sur le projet Hublot."])
        for (k, (t0, t1, _)) in sentences.enumerated() {
            let start = 1.5 + Double(k) * 3.5
            XCTAssertEqual(t0, start, accuracy: 0.3, "sentence \(k) starts with its burst")
            XCTAssertEqual(t1, start + 2, accuracy: 0.3, "sentence \(k) ends with its burst")
        }
        XCTAssertEqual(progress.last ?? 0, Double(bursts(3).count) / 16_000, accuracy: 0.01)
    }

    /// A 3-hour file is read by 30 s excerpts only: memory never holds more than one excerpt and
    /// one sentence.
    func testAThreeHourFileIsReadByExcerpts() async throws {
        let source = GeneratedClipSource(seconds: 3 * 3600)
        let recognizer = NumberedRecognizer()
        var count = 0
        try await FileTranscriber.transcribe(
            source: source, vad: EnergyVAD(), language: "fr", corrector: VocabularyCorrector(vocabulary: []),
            cancel: CancelFlag(), recognize: recognizer.recognize, progress: { _ in }, emit: { _, _, _ in count += 1 })
        XCTAssertEqual(count, 180, "one sentence per minute")
        XCTAssertEqual(source.largestRead, FileTranscriber.excerptSamples)
        XCTAssertEqual(source.reads, 3 * 3600 / 30)
        XCTAssertLessThanOrEqual(recognizer.lengths.max() ?? 0, 4 * 16_000, "a sentence holds its own samples only")
    }

    func testCancellationStopsBetweenSentences() async throws {
        let cancel = CancelFlag()
        var sentences = 0
        do {
            try await FileTranscriber.transcribe(
                source: InMemoryClipSource(samples: bursts(5)), vad: EnergyVAD(), language: "fr",
                corrector: VocabularyCorrector(vocabulary: []), cancel: cancel,
                recognize: { _ in "Une phrase." }, progress: { _ in },
                emit: { _, _, _ in
                    sentences += 1
                    cancel.cancel()
                })
            XCTFail("not cancelled")
        } catch let error as FileImportError {
            XCTAssertEqual(error, .cancelled)
        }
        XCTAssertEqual(sentences, 1)
    }
}

// MARK: - Controller

private final class FixedFinal: FinalRecognizer {
    let name = "fake-final"
    func transcribe(_ samples: [Float]) async throws -> String { "On valide le planning de Hublot." }
}

private final class TwoVoices: SpeakerDiarizer {
    func diarize(fileURL: URL) async throws -> [RawSpeakerTurn] {
        [RawSpeakerTurn(speakerId: "b", start: 1, end: 4), RawSpeakerTurn(speakerId: "a", start: 4.5, end: 8)]
    }
}

private final class FileBackend: SpeechBackend {
    let asrName = "fake"
    func loadRecognizer() async throws -> SpeechRecognizer { throw SpeechModelError.unavailable("unused") }
    func loadVADFactory() async throws -> () -> VoiceActivityDetector { throw SpeechModelError.unavailable("energy VAD in tests") }
    func loadDiarizer() async throws -> SpeakerDiarizer { TwoVoices() }
    func loadFinalRecognizer(language: String) async throws -> FinalRecognizer { FixedFinal() }
}

private final class Lines {
    private let lock = NSLock()
    private var messages: [[String: Any]] = []

    lazy var output = Output(writer: { [weak self] data in
        if let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] {
            self?.lock.lock(); self?.messages.append(object); self?.lock.unlock()
        }
        return true
    })

    var all: [[String: Any]] {
        lock.lock(); defer { lock.unlock() }
        return messages
    }

    func wait(for type: String) async -> [String: Any]? {
        for _ in 0..<400 {
            if let m = all.first(where: { $0["type"] as? String == type }) { return m }
            try? await Task.sleep(nanoseconds: 25_000_000)
        }
        return nil
    }
}

final class ControllerFileTests: XCTestCase {
    private var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("steno-file-ctl-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: dir)
    }

    private func controller(_ lines: Lines) -> Controller {
        Controller(output: lines.output, backend: FileBackend(),
                   microphone: MicrophoneAuthorization(status: { .denied }, request: { .denied }))
    }

    private func m4a(_ samples: [Float]) throws -> URL {
        let url = dir.appendingPathComponent("atelier.m4a")
        try writeAudio(samples, rate: 16_000, to: url,
                       settings: [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 16_000, AVNumberOfChannelsKey: 1])
        return url
    }

    func testAFileIsTranscribedWithSpeakersAndItsDecodedAudioDeleted() async throws {
        let lines = Lines()
        let c = controller(lines)
        let file = try m4a(bursts(2))
        let audioDir = dir.appendingPathComponent("import-1")
        try FileManager.default.createDirectory(at: audioDir, withIntermediateDirectories: true)
        await c.handle(line: #"{"cmd":"transcribe_file","request_id":"import-1","file":"\#(file.path)","audio_dir":"\#(audioDir.path)","language":"fr","vocabulary":[],"diarize":true}"#)
        let done = await lines.wait(for: "file_done")
        let unwrapped = try XCTUnwrap(done, "types: \(lines.all.compactMap { $0["type"] })")
        XCTAssertEqual(unwrapped["request_id"] as? String, "import-1")
        XCTAssertEqual(unwrapped["duration"] as? Double ?? 0, 8.5, accuracy: 0.1)
        let turns = try XCTUnwrap(unwrapped["turns"] as? [[String: Any]])
        XCTAssertEqual(turns.compactMap { $0["speaker"] as? String }, ["S1", "S2"])
        let segments = lines.all.filter { $0["type"] as? String == "file_segment" }
        XCTAssertEqual(segments.count, 2)
        XCTAssertEqual(segments.first?["text"] as? String, "On valide le planning de Hublot.")
        let stages = lines.all.filter { $0["type"] as? String == "file_progress" }.compactMap { $0["stage"] as? String }
        XCTAssertEqual(Array(NSOrderedSet(array: stages)) as? [String], ["decode", "transcribe", "diarize"])
        XCTAssertFalse(lines.all.contains { $0["type"] as? String == "error" })
        // Give the task a moment to run its cleanup after the last message.
        try await Task.sleep(nanoseconds: 100_000_000)
        XCTAssertFalse(FileManager.default.fileExists(atPath: audioDir.appendingPathComponent("decoded.wav").path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: file.path), "the original is never touched")
    }

    func testAnUnreadableFileAnswersItsCodeAndNoDone() async throws {
        let lines = Lines()
        let c = controller(lines)
        let file = dir.appendingPathComponent("faux.m4a")
        try Data(repeating: 7, count: 4_096).write(to: file)
        await c.handle(.transcribeFile(FileTranscriptionRequest(requestId: "import-2", file: file.path, audioDir: dir.path, language: "fr")))
        let reply = await lines.wait(for: "error")
        let error = try XCTUnwrap(reply)
        XCTAssertTrue(["file_damaged", "file_unsupported"].contains(error["code"] as? String ?? ""), "\(error)")
        XCTAssertNil(lines.all.first { $0["type"] as? String == "file_done" })
    }

    func testCancelAnswersFileCancelled() async throws {
        let lines = Lines()
        let c = controller(lines)
        await c.handle(.cancelFile(requestId: "import-3"))
        let reply = await lines.wait(for: "error")
        let error = try XCTUnwrap(reply)
        XCTAssertEqual(error["code"] as? String, "file_cancelled")
    }

    func testTheCommandIsCheckedBeforeAnythingRuns() {
        XCTAssertEqual(CommandParser.parse(#"{"cmd":"transcribe_file","request_id":"r","file":"relatif.m4a","audio_dir":"/tmp/x","language":"fr"}"#),
                       .failure(.invalidField(command: "transcribe_file", field: "file")))
        XCTAssertEqual(CommandParser.parse(#"{"cmd":"transcribe_file","request_id":"","file":"/a.m4a","audio_dir":"/tmp/x","language":"fr"}"#),
                       .failure(.invalidField(command: "transcribe_file", field: "request_id")))
        XCTAssertEqual(CommandParser.parse(#"{"cmd":"transcribe_file","request_id":"r","file":"/a.m4a","audio_dir":"/tmp/x"}"#),
                       .failure(.invalidField(command: "transcribe_file", field: "language")))
        XCTAssertEqual(CommandParser.parse(#"{"cmd":"cancel_file"}"#), .failure(.invalidField(command: "cancel_file", field: "request_id")))
        XCTAssertEqual(CommandParser.parse(#"{"cmd":"transcribe_file","request_id":"r","file":"/a.m4a","audio_dir":"/tmp/x","language":" EN "}"#),
                       .success(.transcribeFile(FileTranscriptionRequest(requestId: "r", file: "/a.m4a", audioDir: "/tmp/x", language: "en"))))
    }
}
