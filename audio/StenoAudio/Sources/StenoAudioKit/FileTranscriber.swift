// Transcription of an existing audio or video file (`transcribe_file`, docs/contracts.md §2,
// "Recording import").
//
// Three stages, each reported by `file_progress`:
// 1. decode: AVAssetReader reads the file's first audio track (any container and codec
//    AVFoundation knows: WAV, MP3, M4A/AAC, MP4/MOV, Ogg Opus or Vorbis, FLAC…; not FLAC in Ogg,
//    nor WebM/Matroska, both answered `file_unsupported`) and writes it as a 16 kHz mono WAV
//    (`decoded.wav`) in the folder the core gave; the original is only read.
// 2. transcribe: the WAV is read by excerpts of 30 s, cut into sentences by voice detection (the
//    live `UtteranceSegmenter`), and each sentence is transcribed with the end-of-meeting model
//    in the language the core set: memory stays flat whatever the length of the file.
// 3. diarize (when asked): speaker turns over the WAV, as at the end of a meeting.
// `cancel_file` is checked between buffers and sentences; the decoded WAV is deleted whatever the
// outcome (the core deletes its folder too).

import AVFoundation
import Foundation

struct FileTranscriptionRequest: Equatable {
    var requestId: String
    /// Absolute path of the file to read.
    var file: String
    /// Folder of the decoded audio (created by the core, deleted by it).
    var audioDir: String
    var language: String
    var vocabulary: [String] = []
    var diarize: Bool = false

    /// Name of the decoded audio in `audioDir` (`DECODED_FILE` in steno-protocol).
    static let decodedFile = "decoded.wav"
}

enum FileStage: String, Equatable {
    case decode, transcribe, diarize
}

/// Why a file cannot be transcribed, with its protocol code.
enum FileImportError: Error, Equatable, CustomStringConvertible {
    case unsupported(String)
    case damaged(String)
    case protected
    case empty(String)
    case cancelled
    case failed(String)

    var code: ErrorCode {
        switch self {
        case .unsupported: return .fileUnsupported
        case .damaged: return .fileDamaged
        case .protected: return .fileProtected
        case .empty: return .fileEmpty
        case .cancelled: return .fileCancelled
        case .failed: return .fileFailed
        }
    }

    /// Message for the log and the `error` event (the core shows its own text for each code).
    var description: String {
        switch self {
        case let .unsupported(why): return "Format de fichier non pris en charge : \(why)"
        case let .damaged(why): return "Fichier endommagé ou incomplet : \(why)"
        case .protected: return "Fichier protégé (DRM) : son audio ne peut pas être lu."
        case let .empty(why): return "Aucun son exploitable : \(why)"
        case .cancelled: return "Transcription du fichier annulée."
        case let .failed(why): return "Transcription du fichier impossible : \(why)"
        }
    }
}

/// Cancellation flag shared by the controller and a running transcription.
final class CancelFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var cancelled = false

    var isCancelled: Bool {
        lock.lock(); defer { lock.unlock() }
        return cancelled
    }

    func cancel() {
        lock.lock(); cancelled = true; lock.unlock()
    }

    func check() throws {
        if isCancelled { throw FileImportError.cancelled }
    }
}

/// Calls `send` at most once a second per stage (the first and last calls always go through).
final class ProgressThrottle {
    private var last: (stage: FileStage, at: Date)?
    private let send: (FileStage, Double, Double) -> Void
    private let interval: TimeInterval

    init(interval: TimeInterval = 1, send: @escaping (FileStage, Double, Double) -> Void) {
        self.interval = interval
        self.send = send
    }

    func report(_ stage: FileStage, done: Double, total: Double, force: Bool = false) {
        let now = Date()
        if !force, let last, last.stage == stage, now.timeIntervalSince(last.at) < interval { return }
        last = (stage, now)
        send(stage, done, max(total, done))
    }
}

enum MediaDecoder {
    /// Shortest audio worth transcribing, in seconds.
    static let minimumSeconds = 0.5

    private static let outputSettings: [String: Any] = [
        AVFormatIDKey: kAudioFormatLinearPCM,
        AVSampleRateKey: AudioFormat.sampleRate,
        AVNumberOfChannelsKey: 1,
        AVLinearPCMBitDepthKey: 32,
        AVLinearPCMIsFloatKey: true,
        AVLinearPCMIsNonInterleaved: false,
        AVLinearPCMIsBigEndianKey: false,
    ]

    /// The file's own reason for failing to open or decode, in protocol terms.
    static func classify(_ error: Error) -> FileImportError {
        if let known = error as? FileImportError { return known }
        let ns = error as NSError
        let why = ns.localizedFailureReason ?? ns.localizedDescription
        guard ns.domain == AVFoundationErrorDomain, let code = AVError.Code(rawValue: ns.code) else {
            return .damaged(why)
        }
        switch code {
        case .fileFormatNotRecognized, .decoderNotFound, .decoderTemporarilyUnavailable, .formatUnsupported:
            return .unsupported(why)
        case .contentIsProtected, .contentIsNotAuthorized:
            return .protected
        default:
            return .damaged(why)
        }
    }

    /// Decodes the first audio track of `url` into a 16 kHz mono WAV at `output`, and returns its
    /// length in seconds. `progress(done, total)` gets the seconds decoded and the file's length.
    static func decode(_ url: URL, to output: URL, cancel: CancelFlag,
                       progress: (Double, Double) -> Void) async throws -> Double {
        guard FileManager.default.isReadableFile(atPath: url.path) else {
            throw FileImportError.failed("fichier introuvable ou illisible")
        }
        let asset = AVURLAsset(url: url)
        let tracks: [AVAssetTrack]
        let duration: Double
        do {
            let (protected, length) = try await asset.load(.hasProtectedContent, .duration)
            if protected { throw FileImportError.protected }
            duration = length.isNumeric ? max(0, length.seconds) : 0
            tracks = try await asset.loadTracks(withMediaType: .audio)
        } catch {
            throw classify(error)
        }
        guard let track = tracks.first else { throw FileImportError.empty("aucune piste audio") }
        // FLAC inside Ogg: AVFoundation opens it but decodes nothing (unknown error -11800, which
        // would read as a damaged file). Said unsupported before reading.
        if ["ogg", "oga"].contains(url.pathExtension.lowercased()),
           let formats = try? await track.load(.formatDescriptions),
           formats.contains(where: { CMFormatDescriptionGetMediaSubType($0) == kAudioFormatFLAC }) {
            throw FileImportError.unsupported("FLAC dans un conteneur Ogg")
        }
        try cancel.check()

        let reader: AVAssetReader
        do {
            reader = try AVAssetReader(asset: asset)
        } catch {
            throw classify(error)
        }
        let trackOutput = AVAssetReaderTrackOutput(track: track, outputSettings: outputSettings)
        trackOutput.alwaysCopiesSampleData = false
        guard reader.canAdd(trackOutput) else { throw FileImportError.unsupported("piste audio illisible") }
        reader.add(trackOutput)
        guard reader.startReading() else {
            throw reader.error.map(classify) ?? .damaged("lecture impossible")
        }
        defer { if reader.status == .reading { reader.cancelReading() } }

        try? FileManager.default.removeItem(at: output)
        let writer: WavWriter
        do {
            writer = try WavWriter(url: output)
        } catch {
            throw FileImportError.failed("écriture de l'audio décodé impossible (\(error))")
        }
        var written = 0
        progress(0, duration)
        while let buffer = trackOutput.copyNextSampleBuffer() {
            try cancel.check()
            let samples = floats(of: buffer)
            if samples.isEmpty { continue }
            do {
                try writer.append(samples)
            } catch {
                throw FileImportError.failed("écriture de l'audio décodé impossible (\(error))")
            }
            written += samples.count
            progress(Double(written) / AudioFormat.sampleRate, duration)
        }
        do {
            try writer.close()
        } catch {
            throw FileImportError.failed("écriture de l'audio décodé impossible (\(error))")
        }
        try cancel.check()
        if reader.status == .failed {
            throw reader.error.map(classify) ?? .damaged("décodage interrompu")
        }
        let seconds = Double(written) / AudioFormat.sampleRate
        guard seconds >= minimumSeconds else { throw FileImportError.empty("piste audio vide") }
        return seconds
    }

    /// The Float32 samples of a buffer read with `outputSettings`.
    private static func floats(of buffer: CMSampleBuffer) -> [Float] {
        guard let block = CMSampleBufferGetDataBuffer(buffer) else { return [] }
        let length = CMBlockBufferGetDataLength(block)
        let count = length / MemoryLayout<Float>.size
        guard count > 0 else { return [] }
        var samples = [Float](repeating: 0, count: count)
        let status = samples.withUnsafeMutableBytes { raw -> OSStatus in
            guard let base = raw.baseAddress else { return -1 }
            return CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: count * MemoryLayout<Float>.size, destination: base)
        }
        return status == kCMBlockBufferNoErr ? samples : []
    }
}

enum FileTranscriber {
    /// Samples read from the decoded WAV at a time (30 s).
    static let excerptSamples = 30 * AudioFormat.sampleRateInt

    /// Cuts `source` into sentences and transcribes each one, reading 30 s at a time. Sends each
    /// usable sentence to `emit(t0, t1, text)` and the seconds read so far to `progress`.
    /// Returns the number of sentences sent.
    @discardableResult
    static func transcribe(source: AudioClipSource,
                           vad: VoiceActivityDetector,
                           config: SegmenterConfig = SegmenterConfig(),
                           language: String?,
                           corrector: VocabularyCorrector,
                           cancel: CancelFlag,
                           recognize: ([Float]) async throws -> String,
                           progress: (Double) -> Void,
                           emit: (Double, Double, String) -> Void) async throws -> Int {
        var segmenter = UtteranceSegmenter(config: config)
        let frame = max(1, vad.frameSize)
        let rate = Double(config.sampleRate)
        var pending: [Float] = []
        var sent = 0
        var position = 0

        func handle(_ utterance: Utterance) async throws {
            try cancel.check()
            let raw: String
            do {
                raw = try await recognize(utterance.samples).trimmingCharacters(in: .whitespacesAndNewlines)
            } catch {
                // One sentence the model fails on does not end the import.
                Log.warn("file transcription: sentence at \(String(format: "%.1f", utterance.t0)) s failed (\(error))")
                return
            }
            guard Retranscriber.usable(raw, duration: utterance.duration) else {
                Log.debug("file transcription: doubtful text at \(String(format: "%.1f", utterance.t0)) s « \(raw.prefix(60)) »")
                return
            }
            emit(utterance.t0, utterance.t1, corrector.correct(SpelledLetters.normalize(raw, language: language)))
            sent += 1
        }

        while position < source.length {
            try cancel.check()
            let end = min(source.length, position + excerptSamples)
            pending += try source.read(position..<end)
            position = end
            var offset = 0
            while pending.count - offset >= frame {
                let chunk = Array(pending[offset..<(offset + frame)])
                offset += frame
                let p = (try? await vad.speechProbability(chunk)) ?? 0
                for utterance in segmenter.push(chunk, probability: p) {
                    try await handle(utterance)
                }
            }
            pending.removeFirst(offset)
            progress(Double(position) / rate)
        }
        if !pending.isEmpty {
            let last = pending + [Float](repeating: 0, count: frame - pending.count)
            let p = (try? await vad.speechProbability(last)) ?? 0
            for utterance in segmenter.push(last, probability: p) {
                try await handle(utterance)
            }
        }
        if let utterance = segmenter.flush() {
            try await handle(utterance)
        }
        return sent
    }
}
