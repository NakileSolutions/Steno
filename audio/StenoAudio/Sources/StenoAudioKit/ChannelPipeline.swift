// Chaîne de traitement d'un canal (« me » ou « them ») :
//   échantillons 16 kHz → (WAV) → niveaux → VAD → segmenteur → ASR → vocabulaire → segment.
//
// Deux boucles asynchrones par canal :
//   - boucle VAD : consomme l'audio, détecte les énoncés ;
//   - boucle ASR : transcrit les énoncés dans l'ordre (le modèle est partagé entre canaux).
// Les trous du flux (tap absent ou recréé) sont détectés grâce à l'horloge
// monotone : l'horloge du segmenteur avance d'autant et le WAV est complété par du silence,
// ce qui garde t0/t1 alignés sur le `start` de la session.
//
// A sleep is not such a gap: `systemUptime` stops with the Mac. The wall clock does not, and
// `ClockShifts` carries the difference into each utterance so its `ts` stays right.

import Foundation

@available(macOS 14.2, *)
final class ChannelPipeline {
    struct Chunk {
        let samples: [Float]
        /// Horloge monotone (systemUptime) à la réception du bloc.
        let uptime: TimeInterval
        /// Wall clock at the same moment: unlike `uptime`, it keeps counting while the Mac sleeps.
        let date: Date
    }

    let channel: Channel

    private let sessionStartUptime: TimeInterval
    private let sessionStartDate: Date
    private let segmenterConfig: SegmenterConfig
    private let models: SpeechModels
    private let corrector: VocabularyCorrector
    private let language: String?
    private let wav: WavWriter?
    private let meter: LevelMeter
    private let onSegment: (Utterance, String, String?) -> Void
    private let onError: (ErrorCode, String) -> Void

    private let chunkStream: AsyncStream<Chunk>
    private let chunkContinuation: AsyncStream<Chunk>.Continuation
    private let utteranceStream: AsyncStream<Utterance>
    private let utteranceContinuation: AsyncStream<Utterance>.Continuation
    private var vadTask: Task<Void, Never>?
    private var asrTask: Task<Void, Never>?

    /// Écart minimal entre l'horloge et l'audio reçu pour considérer qu'il y a un trou.
    private static let gapThresholdSeconds = 0.5

    init(channel: Channel,
         sessionStartUptime: TimeInterval,
         sessionStartDate: Date = Date(),
         silenceMs: Int,
         vocabulary: [String],
         language: String? = nil,
         models: SpeechModels,
         wav: WavWriter?,
         meter: LevelMeter,
         onSegment: @escaping (Utterance, String, String?) -> Void,
         onError: @escaping (ErrorCode, String) -> Void)
    {
        self.channel = channel
        self.sessionStartUptime = sessionStartUptime
        self.sessionStartDate = sessionStartDate
        var config = SegmenterConfig()
        config.silenceMs = silenceMs
        self.segmenterConfig = config
        self.models = models
        self.corrector = VocabularyCorrector(vocabulary: vocabulary)
        self.language = language
        self.wav = wav
        self.meter = meter
        self.onSegment = onSegment
        self.onError = onError
        let chunks = AsyncStream<Chunk>.makeStream(bufferingPolicy: .unbounded)
        chunkStream = chunks.stream
        chunkContinuation = chunks.continuation
        let utterances = AsyncStream<Utterance>.makeStream(bufferingPolicy: .unbounded)
        utteranceStream = utterances.stream
        utteranceContinuation = utterances.continuation
    }

    /// Fournit des échantillons 16 kHz mono. Sûr depuis n'importe quel thread.
    func feed(_ samples: [Float], uptime: TimeInterval = ProcessInfo.processInfo.systemUptime,
              date: Date = Date())
    {
        guard !samples.isEmpty else { return }
        chunkContinuation.yield(Chunk(samples: samples, uptime: uptime, date: date))
    }

    func start() {
        vadTask = Task { [self] in await runVADLoop() }
        asrTask = Task { [self] in await runASRLoop() }
    }

    /// Termine le flux : vide le segmenteur, transcrit les énoncés restants, ferme le WAV.
    func finish() async {
        chunkContinuation.finish()
        await vadTask?.value
        await asrTask?.value
    }

    // MARK: Boucle VAD

    private func runVADLoop() async {
        let vad = await models.makeVAD()
        Log.info("canal \(channel.rawValue) : VAD \(vad.name)")
        _ = await runVADLoop(vad: vad)
    }

    /// The elapsed sample count excludes the final VAD-only frame padding.
    func runVADLoop(vad: VoiceActivityDetector) async -> Int {
        var segmenter = UtteranceSegmenter(config: segmenterConfig)
        var shifts = ClockShifts()
        var pending: [Float] = []
        let frameSize = vad.frameSize
        let rate = Double(segmenterConfig.sampleRate)
        let gapThreshold = Int(Self.gapThresholdSeconds * rate)

        for await chunk in chunkStream {
            // 1. Trou dans le flux ?
            let expectedStart = Int(((chunk.uptime - sessionStartUptime) * rate).rounded()) - chunk.samples.count
            var gap = expectedStart - (segmenter.position + pending.count)
            if gap > gapThreshold {
                let wavGap = gap
                if !pending.isEmpty {
                    // Complète la trame en cours avec du silence avant de sauter.
                    let pad = frameSize - pending.count
                    pending += [Float](repeating: 0, count: pad)
                    gap -= pad
                    await process(frame: pending, vad: vad, segmenter: &segmenter, shifts: shifts)
                    pending.removeAll(keepingCapacity: true)
                }
                Log.debug("canal \(channel.rawValue) : trou de \(String(format: "%.2f", Double(gap) / rate)) s")
                if let u = segmenter.skip(samples: gap) { utteranceContinuation.yield(shifts.stamp(u)) }
                // VAD padding consumes gap time without writing samples to the WAV.
                writeWav { try $0.appendSilence(wavGap) }
            }

            // 2. Did the Mac sleep? `systemUptime` did not count it, so it is no gap above; the
            // wall clock did. It ends the sentence and shifts the later ones' `ts`.
            let clockOffset = chunk.date.timeIntervalSince(sessionStartDate) - (chunk.uptime - sessionStartUptime)
            if shifts.observe(position: segmenter.position + pending.count, offset: clockOffset) {
                Log.info("channel \(channel.rawValue): wall clock \(String(format: "%+.1f", clockOffset)) s from the session clock (sleep?)")
                if let u = segmenter.skip(samples: 0) { utteranceContinuation.yield(shifts.stamp(u)) }
            }

            // 3. Audio réel.
            writeWav { try $0.append(chunk.samples) }
            meter.add(chunk.samples, channel: channel)
            pending += chunk.samples
            while pending.count >= frameSize {
                let frame = Array(pending.prefix(frameSize))
                pending.removeFirst(frameSize)
                await process(frame: frame, vad: vad, segmenter: &segmenter, shifts: shifts)
            }
        }

        let elapsedSamples = segmenter.position + pending.count
        // Fin de flux : dernière trame partielle puis vidage.
        if !pending.isEmpty {
            pending += [Float](repeating: 0, count: frameSize - pending.count)
            await process(frame: pending, vad: vad, segmenter: &segmenter, shifts: shifts)
        }
        if let u = segmenter.flush() { utteranceContinuation.yield(shifts.stamp(u)) }
        utteranceContinuation.finish()
        if let wav {
            do { try wav.close() } catch { Log.warn("fermeture de \(wav.url.lastPathComponent) : \(error)") }
        }
        return elapsedSamples
    }

    private func process(frame: [Float], vad: VoiceActivityDetector, segmenter: inout UtteranceSegmenter,
                         shifts: ClockShifts) async
    {
        let probability: Float
        do {
            probability = try await vad.speechProbability(frame)
        } catch {
            Log.debug("VAD : \(error)")
            probability = 0
        }
        for u in segmenter.push(frame, probability: probability) {
            utteranceContinuation.yield(shifts.stamp(u))
        }
    }

    private var wavFailed = false

    /// A failed write (disk full, folder removed, 4 GiB limit) ends the recording of this
    /// channel, reported once; listening goes on.
    private func writeWav(_ body: (WavWriter) throws -> Void) {
        guard let wav, !wavFailed else { return }
        do {
            try body(wav)
        } catch {
            wavFailed = true
            Log.error("écriture de \(wav.url.lastPathComponent) impossible : \(error)")
            onError(.recordingFailed, WavWriter.noLongerRecordedMessage(file: wav.url.lastPathComponent, error: error))
        }
    }

    // MARK: Boucle ASR

    private func runASRLoop() async {
        for await utterance in utteranceStream {
            guard let recognizer = await models.recognizer() else { continue } // model_missing déjà signalé
            let started = Date()
            do {
                let (raw, confidence) = try await recognizer.transcribeDetailed(utterance.samples, language: language)
                let text = corrector.correct(SpelledLetters.normalize(raw.trimmingCharacters(in: .whitespacesAndNewlines), language: language))
                if !text.isEmpty, let why = HallucinationFilter.rejection(
                    text: text, confidence: confidence, duration: utterance.duration,
                    rmsDb: HallucinationFilter.rmsDb(utterance.samples)
                ) {
                    // The words stay out of steno.log: only the debug level prints them.
                    Log.info("channel \(channel.rawValue): sentence dropped (\(text.count) chars, \(String(format: "%.1f", utterance.duration)) s): \(why)")
                    Log.debug("channel \(channel.rawValue): dropped text « \(text) »")
                    continue
                }
                let elapsed = Date().timeIntervalSince(started)
                Log.debug("canal \(channel.rawValue) : \(String(format: "%.1f", utterance.duration)) s transcrits en \(String(format: "%.2f", elapsed)) s")
                guard !text.isEmpty else { continue }
                // Intervenants : pas d'identification en direct (« Eux »), seulement la
                // diarisation de fin de réunion.
                onSegment(utterance, text, nil)
            } catch {
                onError(.asrFailed, "Transcription impossible : \(error)")
            }
        }
    }
}

/// How far the wall clock is ahead of the session's sample clock, from which sample on.
///
/// `t0`/`t1` and the WAV files follow `systemUptime`, which stops while the Mac sleeps: after a
/// sleep they simply carry on, and `start + t1` would lag behind the real time by the time slept.
/// Each block measures the offset between the two clocks; when it moves by more than
/// `jumpSeconds`, the new offset applies from that block's first sample. A segment's wall-clock
/// time is `start + t1 + offset at t1`. Mirrors `ClockShifts` in the Linux sidecar.
struct ClockShifts {
    /// A change of at least this much is a sleep (or a clock set by hand or by NTP), not jitter.
    static let jumpSeconds = 2.0

    /// `(first sample, offset in seconds)`, in increasing sample order.
    private var shifts: [(position: Int, offset: Double)] = [(position: 0, offset: 0)]

    /// Records the offset measured on a block whose first sample is `position`. Returns true when
    /// it moved by more than `jumpSeconds` (the offset is then re-anchored).
    mutating func observe(position: Int, offset: Double) -> Bool {
        let current = shifts.last?.offset ?? 0
        guard abs(offset - current) >= Self.jumpSeconds else { return false }
        shifts.append((position: position, offset: offset))
        return true
    }

    /// Offset for an utterance ending just before sample `end` (exclusive bound).
    func offset(endingAt end: Int) -> Double {
        shifts.last(where: { $0.position < end })?.offset ?? 0
    }

    func stamp(_ utterance: Utterance) -> Utterance {
        var u = utterance
        u.clockShift = offset(endingAt: u.endSample)
        return u
    }
}
