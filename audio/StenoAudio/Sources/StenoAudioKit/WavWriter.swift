// Écriture WAV PCM 16 bits mono 16 kHz, seulement si `start.keep_audio` vaut true
// (ou en mode spike). Le fichier est créé en 0600.

import Foundation

enum WavWriterError: Error, CustomStringConvertible {
    /// The 4 GiB limit of the WAV format (about 37 hours at 16 kHz).
    case sizeLimitReached

    var description: String {
        switch self {
        case .sizeLimitReached: return "limite de 4 Gio du format WAV atteinte"
        }
    }
}

final class WavWriter {
    let url: URL
    let sampleRate: Int

    private let handle: FileHandle
    private var dataBytes: UInt32 = 0
    private var closed = false
    /// `dataBytes` when the header was last written.
    private var headerBytes: UInt32 = 0

    /// The header is rewritten with the current sizes every this many seconds of audio, so a
    /// sidecar killed before `close` (SIGKILL, crash) leaves a readable file missing at most
    /// that much audio.
    static let headerRefreshSeconds: Double = 5

    init(url: URL, sampleRate: Int = AudioFormat.sampleRateInt) throws {
        self.url = url
        self.sampleRate = sampleRate
        let fm = FileManager.default
        try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        if fm.fileExists(atPath: url.path) {
            let existing = try FileHandle(forUpdating: url)
            do {
                if let bytes = try Self.resumeBytes(existing, sampleRate: sampleRate) {
                    handle = existing
                    dataBytes = bytes
                    try refreshHeader()
                    return
                }
                try existing.close()
            } catch {
                try? existing.close()
                throw error
            }
            let backup = url.deletingPathExtension().appendingPathExtension("corrupt-\(UUID().uuidString).wav")
            try fm.moveItem(at: url, to: backup)
        }
        guard fm.createFile(atPath: url.path, contents: nil, attributes: [.posixPermissions: 0o600]) else {
            throw CocoaError(.fileWriteUnknown, userInfo: [NSFilePathErrorKey: url.path])
        }
        handle = try FileHandle(forWritingTo: url)
        try handle.write(contentsOf: Self.header(sampleRate: sampleRate, dataBytes: 0))
    }

    /// A writer on a file already open, holding `dataBytes` bytes of audio (tests: a file that
    /// cannot be written, a file at the WAV size limit).
    init(url: URL, handle: FileHandle, sampleRate: Int = AudioFormat.sampleRateInt, dataBytes: UInt32) {
        self.url = url
        self.sampleRate = sampleRate
        self.handle = handle
        self.dataBytes = dataBytes
        self.headerBytes = dataBytes
    }

    /// Message of the `recording_failed` error when the files cannot be created.
    static func notRecordedMessage(_ cause: String) -> String {
        "L'audio de la réunion n'est pas enregistré (\(cause)) : la transcription en direct continue."
    }

    /// Message of the `recording_failed` error when a file can no longer be written.
    static func noLongerRecordedMessage(file: String, error: Error) -> String {
        "L'audio de la réunion n'est plus enregistré (\(file) : \(error)) : la transcription en direct continue."
    }

    /// Only the writer's PCM layout is appendable; stale size fields are expected after a crash.
    private static func resumeBytes(_ file: FileHandle, sampleRate: Int) throws -> UInt32? {
        let length = try file.seekToEnd()
        guard length >= 44, length - 44 < UInt64(UInt32.max - 64), (length - 44) % 2 == 0 else { return nil }
        try file.seek(toOffset: 0)
        guard let h = try file.read(upToCount: 44), h.count == 44 else { return nil }
        let bytes = UInt32(length - 44)
        let expected = header(sampleRate: sampleRate, dataBytes: bytes)
        func u32(_ at: Int) -> UInt32 {
            (0..<4).reduce(UInt32(0)) { $0 | (UInt32(h[at + $1]) << ($1 * 8)) }
        }
        guard h[0..<4] == expected[0..<4], h[8..<40] == expected[8..<40],
              u32(40) % 2 == 0, u32(40) <= bytes, u32(4) >= 36,
              UInt64(u32(4)) + 8 <= length else { return nil }
        return bytes
    }

    /// The two new pipeline clocks share an exact offset in their resumed files.
    static func alignPair(_ a: WavWriter, _ b: WavWriter) throws {
        let end = max(a.dataBytes, b.dataBytes)
        for writer in [a, b] {
            try writer.appendSilence(Int((end - writer.dataBytes) / 2))
            try writer.refreshHeader()
        }
    }

    deinit {
        try? close()
    }

    /// Ajoute des échantillons Float32 dans [-1, 1].
    func append(_ samples: [Float]) throws {
        guard !closed, !samples.isEmpty else { return }
        var data = Data(count: samples.count * 2)
        data.withUnsafeMutableBytes { (raw: UnsafeMutableRawBufferPointer) in
            let out = raw.bindMemory(to: Int16.self)
            for (i, s) in samples.enumerated() {
                let clamped = max(-1, min(1, s.isFinite ? s : 0))
                out[i] = Int16(clamped * 32767).littleEndian
            }
        }
        try write(data)
    }

    /// Ajoute `count` échantillons de silence (trous du flux). Never capped: the segmenter clock
    /// advances by the whole gap, and `retranscribe` / diarization cut the WAV at `t0`/`t1`, so
    /// the file must advance by as much (about 115 MB per hour of gap; the 4 GiB WAV limit
    /// still applies).
    func appendSilence(_ count: Int) throws {
        guard !closed, count > 0 else { return }
        var remaining = count
        let chunk = Data(count: min(remaining, sampleRate) * 2)
        while remaining > 0 {
            let n = min(remaining, sampleRate)
            try write(n == sampleRate ? chunk : Data(count: n * 2))
            remaining -= n
        }
    }

    var durationSeconds: Double { Double(dataBytes / 2) / Double(sampleRate) }

    /// Réécrit l'en-tête avec les tailles finales et ferme le fichier.
    func close() throws {
        guard !closed else { return }
        closed = true
        defer { try? handle.close() }
        try handle.seek(toOffset: 0)
        try handle.write(contentsOf: Self.header(sampleRate: sampleRate, dataBytes: dataBytes))
        try handle.synchronize()
    }

    private func write(_ data: Data) throws {
        // WAV format limit (4 GiB): an error rather than a corrupt file, so the pipeline reports
        // that the audio is no longer recorded.
        guard UInt64(dataBytes) + UInt64(data.count) < UInt64(UInt32.max - 64) else {
            throw WavWriterError.sizeLimitReached
        }
        try handle.write(contentsOf: data)
        dataBytes += UInt32(data.count)
        let refreshBytes = UInt32(Self.headerRefreshSeconds * Double(sampleRate)) * 2
        if dataBytes - headerBytes >= refreshBytes { try refreshHeader() }
    }

    /// Rewrites the header with the current sizes, then goes back to the end of the file.
    private func refreshHeader() throws {
        try handle.seek(toOffset: 0)
        try handle.write(contentsOf: Self.header(sampleRate: sampleRate, dataBytes: dataBytes))
        try handle.seekToEnd()
        headerBytes = dataBytes
    }

    static func header(sampleRate: Int, dataBytes: UInt32) -> Data {
        var d = Data()
        func u32(_ v: UInt32) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
        func u16(_ v: UInt16) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
        let channels: UInt16 = 1
        let bits: UInt16 = 16
        let byteRate = UInt32(sampleRate) * UInt32(channels) * UInt32(bits / 8)
        d.append(contentsOf: Array("RIFF".utf8)); u32(36 + dataBytes)
        d.append(contentsOf: Array("WAVE".utf8))
        d.append(contentsOf: Array("fmt ".utf8)); u32(16)
        u16(1) // PCM
        u16(channels)
        u32(UInt32(sampleRate))
        u32(byteRate)
        u16(channels * bits / 8)
        u16(bits)
        d.append(contentsOf: Array("data".utf8)); u32(dataBytes)
        return d
    }
}
