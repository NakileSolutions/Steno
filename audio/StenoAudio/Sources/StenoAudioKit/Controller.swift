// Contrôleur du mode protocole : reçoit les commandes, pilote la session de capture,
// relaie la surveillance des apps de visio (`watch` → `call`), les permissions, les
// périphériques audio (`devices`, `set_input`) et le signal sonore (`play`).

import CoreAudio
import Foundation

@available(macOS 14.2, *)
actor Controller {
    private let output: Output
    private let models: SpeechModels
    private let permissions = PermissionsTracker()
    private let microphone: MicrophoneAuthorization
    private let monitor = CallMonitor()
    private let deviceWatcher = AudioDeviceWatcher()
    private let feedback = FeedbackPlayer()
    private var session: CaptureSession?
    /// Micro coupé dans Sténo : appliqué aussi à la capture suivante.
    private var micMuted = false
    /// Capture drain owns the WAV files until their final headers are written and
    /// the files close. Post-processing and the stopped acknowledgement wait for it.
    private var pendingStop: Task<Void, Never>?
    /// Micro choisi (`start.input_device` ou `set_input`), conservé d'une capture à l'autre.
    private var inputSelection: DeviceSelection = .systemDefault
    /// `start.apps` de la session en cours (vide = toutes les apps surveillées).
    private var captureRequest: [String] = []
    /// `start.language` of the running capture: the wake-word test transcribes with it.
    private var captureLanguage: String?
    private var shuttingDown = false
    /// The file being transcribed (`transcribe_file`), if any: one at a time.
    private var fileJob: (requestId: String, cancel: CancelFlag)?
    /// Records the microphone for a wake-word test outside a capture: seconds, microphone UID
    /// (nil = system default). Replaced in tests.
    private let recordMic: (Double, String?) async throws -> [Float]
    /// Program and arguments that run a post-meeting job (`diarize`, `retranscribe`,
    /// `transcribe_file`) in a child process (`JobProcess`); nil runs them in this process (job
    /// process itself, tests).
    private let jobProgram: (URL, [String])?
    /// The job processes running, stopped with the sidecar.
    private var jobProcesses: [ObjectIdentifier: JobProcess] = [:]
    /// The job process of the file being transcribed, which `cancel_file` reaches.
    private var fileProcess: JobProcess?

    init(output: Output, backend: SpeechBackend = FluidAudioBackend(),
         microphone: MicrophoneAuthorization = .system,
         recordMic: @escaping (Double, String?) async throws -> [Float] = { seconds, device in
             try await MicRecorder.record(seconds: seconds, inputDevice: device)
         },
         jobProgram: (URL, [String])? = nil)
    {
        self.output = output
        self.models = SpeechModels(backend: backend)
        self.microphone = microphone
        self.recordMic = recordMic
        self.jobProgram = jobProgram
    }

    /// Démarrage : `ready`, `permissions`, `devices`, surveillance des apps et des
    /// périphériques, préchargement des modèles.
    func boot() async {
        output.send(.ready(version: SidecarInfo.version, asr: models.asrName))
        output.send(.permissions(permissions.snapshot()))

        // Le micro ne peut pas être ajouté à la main dans Réglages → Confidentialité : macOS
        // n'y inscrit une app qu'après une demande. On la fait dès le lancement (invite au nom
        // de Steno.app, processus responsable), sans attendre la première écoute.
        let tracker = permissions
        let out = output
        Task {
            if PermissionsTracker.microphoneStatus() == .unknown {
                _ = await PermissionsTracker.requestMicrophoneIfNeeded()
                out.send(.permissions(tracker.snapshot()))
            }
        }

        let output = self.output
        // Périphériques : liste après `ready`, puis à chaque changement (anti-rebond ≈ 300 ms).
        deviceWatcher.onChange = { list in output.send(.devices(list)) }
        deviceWatcher.start()
        output.send(.devices(deviceWatcher.current()))

        await models.setRecognizerFailureHandler { error in
            output.send(.error(code: .modelMissing,
                               message: "Modèle de transcription indisponible : \(error). Vérifiez la connexion à Internet (le modèle se télécharge au démarrage de l'écoute) ou lancez `steno doctor`.",
                               recoverable: false))
        }

        monitor.onCallChange = { app, active, title in
            output.send(.call(active: active, app: app.id, title: title))
        }
        monitor.onSnapshot = { [weak self] snapshot in
            Task { await self?.snapshotChanged(snapshot) }
        }
        monitor.start()

        // Modèles chargés au premier `start` (RAM au repos minimale, objectif < 120 Mo) ;
        // STENO_PRELOAD_MODELS=1 les charge dès le lancement (première phrase plus rapide).
        if ProcessInfo.processInfo.environment["STENO_PRELOAD_MODELS"] == "1" {
            await models.preload()
        }
        Log.info("prêt (steno-audio \(SidecarInfo.version), ASR \(models.asrName))")
    }

    // MARK: Commandes

    func handle(line: String) async {
        switch CommandParser.parse(line) {
        case let .success(command):
            if let jobProgram, !shuttingDown, let failure = Self.jobFailure(command) {
                startJobProcess(command, line: line, program: jobProgram, failure: failure)
            } else {
                await handle(command)
            }
        case let .failure(error):
            Log.warn("commande rejetée : \(error.message)")
            output.send(.error(code: .badCommand, message: error.message, recoverable: true))
        }
    }

    func handle(_ command: Command) async {
        guard !shuttingDown else { return }
        switch command {
        case let .watch(apps):
            // Le relevé fait aussitôt par le moniteur met à jour le tap si une capture tourne.
            monitor.setApps(apps)
            Log.info("apps surveillées : \(apps.isEmpty ? "aucune" : apps.map(\.id).joined(separator: ", "))")

        case let .start(options):
            await start(options)

        case let .setInput(selection):
            inputSelection = selection
            if let s = session {
                Log.info("set_input : micro \(selection.label)")
                s.setInputDevice(selection.uid)
            } else {
                Log.info("set_input hors capture : micro \(selection.label) mémorisé pour le prochain start")
            }

        case .devices:
            output.send(.devices(deviceWatcher.current()))

        case let .play(sound, device):
            // Asynchrone : la boucle de commandes n'attend pas la fin du son.
            feedback.play(sound, deviceUID: device.uid)

        case .stop:
            await stop()

        case let .aside(on):
            session?.setAside(on)
            Log.info("aparté \(on ? "activé" : "désactivé")")

        case .pause:
            guard let s = session else { return }
            s.setPaused(true)
            Log.info("écoute en pause")
            output.send(.state(.paused))

        case .resume:
            guard let s = session else { return }
            s.setPaused(false)
            Log.info("écoute reprise")
            output.send(.state(.listening))

        case let .mute(on):
            micMuted = on
            session?.setMicMuted(on)
            Log.info("micro \(on ? "coupé" : "rétabli") dans Sténo")

        case let .wakeTest(seconds, language):
            // En tâche séparée : la boucle de commandes reste disponible pendant l'enregistrement.
            Task { await self.runWakeTest(seconds: seconds, language: language) }

        case let .diarize(meetingId, audioDir, file):
            Task { await self.diarize(meetingId: meetingId, audioDir: audioDir, file: file) }

        case let .retranscribe(meetingId, audioDir, language, vocabulary, items):
            Task {
                await self.retranscribe(meetingId: meetingId, audioDir: audioDir, language: language,
                                        vocabulary: vocabulary, items: items)
            }

        case let .transcribeFile(request):
            guard fileJob == nil else {
                output.send(.error(code: .fileFailed,
                                   message: "Transcription du fichier impossible : un autre fichier est en cours.",
                                   recoverable: true))
                return
            }
            let cancel = CancelFlag()
            fileJob = (request.requestId, cancel)
            Task { await self.transcribeFile(request, cancel: cancel) }

        case let .cancelFile(requestId):
            if let job = fileJob, job.requestId == requestId {
                Log.info("file transcription cancelled")
                job.cancel.cancel()
                fileProcess?.send(Self.cancelLine(requestId))
            } else {
                // Nothing running under that id (already over): the core still gets its answer.
                output.send(.error(code: .fileCancelled, message: FileImportError.cancelled.description, recoverable: true))
            }

        case .permissions:
            output.send(.permissions(permissions.snapshot()))

        case let .calendarEvents(from, to):
            let start = from ?? Date()
            let end = to ?? start.addingTimeInterval(7 * 24 * 3600)
            output.send(.calendar(events: CalendarReader.events(from: start, to: end)))

        case let .requestPermission(kind):
            let tracker = permissions
            let out = output
            Task {
                await tracker.request(kind)
                out.send(.permissions(tracker.snapshot()))
            }

        case .shutdown:
            await shutdown(reason: "commande shutdown")
        }
    }

    private func start(_ options: StartOptions) async {
        if session != nil {
            Log.warn("start reçu alors que la capture tourne déjà : ignoré (sauf input_device)")
            if let selection = options.inputDevice, selection != inputSelection {
                await handle(.setInput(selection))
            }
            output.send(.state(.listening))
            return
        }
        await models.retryIfFailed()
        await models.preload()
        // `input_device` absent : on garde le choix mémorisé (`set_input` hors capture).
        if let selection = options.inputDevice { inputSelection = selection }
        let config = CaptureSession.Config(
            vocabulary: options.vocabulary,
            silenceMs: options.silenceMs,
            keepAudio: options.keepAudio,
            audioDir: options.audioDir.map { URL(fileURLWithPath: $0, isDirectory: true) },
            inputDevice: inputSelection.uid,
            room: options.room,
            language: options.language
        )
        let s = CaptureSession(config: config, output: output, permissions: permissions, models: models)
        session = s
        captureRequest = options.apps
        captureLanguage = options.language
        // Relevé frais : le dernier relevé du minuteur peut dater de 2 s ou précéder un `watch`.
        let snapshot = monitor.scanNow()
        let selection = CaptureAppSelection.resolve(requested: captureRequest, watched: snapshot.apps.map(\.app))
        if !selection.unknown.isEmpty {
            Log.warn("start.apps : app(s) non surveillée(s) ignorée(s) : \(selection.unknown.joined(separator: ", "))")
        }
        s.setMicMuted(micMuted)
        let micPermission = microphone.status()
        // Acknowledge the new session before its audio callbacks can emit segments.
        output.send(.state(.listening))
        s.start(tapSource: tapSource(for: snapshot), micPermission: micPermission)
        if micPermission == .unknown {
            // The macOS prompt waits for the user, maybe behind other windows: the command loop
            // must not wait with it, or stop, pause, aside and shutdown would all queue up behind
            // it. The rest of the capture runs meanwhile; the microphone starts with the answer.
            Log.info("microphone access not answered yet: capture started without the microphone until the macOS prompt is answered")
            let request = microphone.request
            Task { [weak self, weak s] in
                let answer = await request()
                guard let s else { return }
                await self?.microphoneAnswered(answer, for: s)
            }
        }
        Log.info("capture démarrée (micro \(inputSelection.label), \(options.room ? "présentiel" : "apps " + selection.apps.map(\.id).joined(separator: ", ")), silence \(options.silenceMs) ms, vocabulaire \(options.vocabulary.count) mots, audio \(options.keepAudio ? "conservé" : "non conservé"))")
    }

    /// Starts the microphone of `s` once the user has answered the prompt, if `s` is still the
    /// running capture (a capture stopped meanwhile starts nothing and reports nothing).
    private func microphoneAnswered(_ answer: PermissionValue, for s: CaptureSession) {
        guard session === s, !shuttingDown else {
            Log.info("microphone access answered (\(answer.rawValue)) after the capture stopped: nothing to start")
            return
        }
        Log.info("microphone access answered (\(answer.rawValue))")
        // The microphone chosen meanwhile (`set_input`) wins over the one of `start`.
        s.startMic(permission: answer, inputDevice: inputSelection.uid)
    }

    private func stop() async {
        guard let s = session else {
            output.send(.state(.stopped))
            return
        }
        session = nil
        let stopping = Task { await s.stop() }
        pendingStop = stopping
        // Stopped is a drain boundary. The core bounds the wait and replaces a
        // stalled process instead of allowing its segments into the next meeting.
        await stopping.value
        Log.info("capture stopped")
        output.send(.state(.stopped))
        // Retour au niveau de repos (modèles rechargés au prochain `start`), mais jamais pendant
        // que les derniers énoncés sont encore transcrits.
        Task { [weak self] in
            await stopping.value
            await self?.unloadIfIdle()
        }
    }

    private func unloadIfIdle() async {
        guard session == nil else { return }
        await models.unload()
    }

    /// A test from Settings outside any capture frees the transcription model afterwards, as the
    /// end of a capture does: the idle sidecar must not keep it in memory. A capture started
    /// during the test keeps it (`unloadIfIdle` checks).
    private func runWakeTest(seconds: Double, language: String?) async {
        let outsideCapture = session == nil
        await wakeTest(seconds: seconds, language: language)
        if outsideCapture {
            await unloadIfIdle()
        }
    }

    /// `language`: the hint of the command, for a test outside a capture; during a capture, the
    /// test transcribes like the live pipeline, with the language of `start`.
    private func wakeTest(seconds: Double, language: String?) async {
        let samples: [Float]
        var hint = language
        if let s = session {
            hint = captureLanguage ?? language
            samples = await s.recordMic(seconds: seconds)
        } else {
            let mic = await microphone.request()
            guard mic != .denied else {
                output.send(.error(code: .wakeTestFailed, message: "Accès au micro refusé : test impossible.", recoverable: false))
                return
            }
            do {
                samples = try await recordMic(seconds, inputSelection.uid)
            } catch {
                output.send(.error(code: .wakeTestFailed, message: "Micro indisponible pour le test : \(error)", recoverable: true))
                return
            }
        }
        guard let recognizer = await models.recognizer() else {
            // `model_missing` is reported once per load failure; the test still needs its own answer.
            output.send(.error(code: .wakeTestFailed,
                               message: "Transcription du test impossible : modèle de transcription indisponible",
                               recoverable: true))
            return
        }
        do {
            // Transcription brute, sans correction par le vocabulaire (c'est ce qu'on teste), avec
            // l'indice de langue du direct : sans lui, Parakeet applique le filtre français.
            let text = try await recognizer.transcribeDetailed(samples, language: hint).text
            output.send(.wakeTest(text: text.trimmingCharacters(in: .whitespacesAndNewlines)))
        } catch {
            output.send(.error(code: .wakeTestFailed, message: "Transcription du test impossible : \(error)", recoverable: true))
        }
    }

    private func diarize(meetingId: String, audioDir: String, file: String) async {
        // `them.wav` n'est lisible qu'une fois la capture complètement arrêtée.
        if let pendingStop {
            await pendingStop.value
        }
        let url: URL
        do {
            url = try diarizationInput(audioDir: audioDir, file: file)
        } catch {
            output.send(.error(code: .diarizeFailed, message: "Diarisation impossible : \(error)", recoverable: true))
            return
        }
        let diarizer: SpeakerDiarizer
        do {
            // No capture running: the live models go before the diarizer comes in.
            diarizer = try await models.diarizer(captureRunning: session != nil)
        } catch {
            Log.error("modèles de diarisation : \(error)")
            output.send(.error(code: .diarizeFailed, message: "Modèles de diarisation indisponibles : \(error)", recoverable: true))
            return
        }
        do {
            let turns = try await runDiarization(fileURL: url, diarizer: diarizer)
            output.send(.diarization(meetingId: meetingId, turns: turns))
        } catch SpeakerDiarizerError.noSpeech {
            // Personne n'a parlé côté appel (test seul, micro coupé…) : rien à attribuer.
            Log.info("diarisation : aucune voix dans \(file)")
            output.send(.diarization(meetingId: meetingId, turns: []))
        } catch {
            Log.error("diarisation : \(error)")
            output.send(.error(code: .diarizeFailed, message: "Diarisation impossible : \(error)", recoverable: true))
        }
        // Whatever the outcome, failures included: the diarization models (~350 MB) must not
        // stay in memory until the next diarization.
        await models.releaseDiarizer()
    }

    private func retranscribe(meetingId: String, audioDir: String, language: String,
                              vocabulary: [String], items: [RetranscribeItem]) async {
        // Les fichiers ne sont complets qu'une fois la capture arrêtée.
        if let pendingStop {
            await pendingStop.value
        }
        let recognizer: FinalRecognizer
        do {
            // No capture running: the live models go before the ~1 GB retranscription model
            // comes in, without waiting for the deferred unload of `stop()`.
            recognizer = try await models.finalRecognizer(language: language, captureRunning: session != nil)
        } catch {
            Log.error("modèle de retranscription : \(error)")
            output.send(.error(code: .retranscribeFailed, message: "Retranscription impossible : \(error)", recoverable: true))
            return
        }
        let result = await Retranscriber.run(
            items: items,
            audioDir: URL(fileURLWithPath: audioDir, isDirectory: true),
            recognizer: recognizer,
            corrector: VocabularyCorrector(vocabulary: vocabulary),
            language: language
        )
        output.send(.retranscription(meetingId: meetingId, items: result))
    }

    // MARK: Job processes

    /// The error sent when the job process of `command` ends without answering; nil for a
    /// command that is not a post-meeting job.
    static func jobFailure(_ command: Command) -> (code: ErrorCode, message: String)? {
        let why = "le processus de travail s'est arrêté sans répondre"
        switch command {
        case .diarize: return (.diarizeFailed, "Diarisation impossible : \(why)")
        case .retranscribe: return (.retranscribeFailed, "Retranscription impossible : \(why)")
        case .transcribeFile: return (.fileFailed, FileImportError.failed(why).description)
        default: return nil
        }
    }

    static func cancelLine(_ requestId: String) -> String {
        let object = ["cmd": "cancel_file", "request_id": requestId]
        guard let data = try? JSONSerialization.data(withJSONObject: object) else { return "" }
        return String(decoding: data, as: UTF8.self)
    }

    /// Runs a post-meeting job in a child process (`JobProcess`), so that its memory goes back to
    /// the system once it ends. Same rules as in this process: one file at a time, the capture's
    /// files complete before they are read, the live models gone before the job's come in.
    private func startJobProcess(_ command: Command, line: String, program: (URL, [String]),
                                 failure: (code: ErrorCode, message: String)) {
        var request: FileTranscriptionRequest?
        if case let .transcribeFile(r) = command {
            guard fileJob == nil else {
                output.send(.error(code: .fileFailed,
                                   message: "Transcription du fichier impossible : un autre fichier est en cours.",
                                   recoverable: true))
                return
            }
            fileJob = (r.requestId, CancelFlag())
            request = r
        }
        let job = JobProcess(executable: program.0, arguments: program.1)
        jobProcesses[ObjectIdentifier(job)] = job
        if request != nil { fileProcess = job }
        Task { await self.runJobProcess(job, line: line, request: request, failure: failure) }
    }

    private func runJobProcess(_ job: JobProcess, line: String, request: FileTranscriptionRequest?,
                               failure: (code: ErrorCode, message: String)) async {
        if request == nil, let pendingStop {
            await pendingStop.value
        }
        if session == nil {
            await models.unload()
        }
        let output = self.output
        var answered = false
        do {
            answered = try await job.run(command: line) { output.sendEncoded($0) }
        } catch {
            Log.error("job process could not start: \(error)")
        }
        jobProcesses[ObjectIdentifier(job)] = nil
        if let request {
            if fileProcess === job { fileProcess = nil }
            fileJob = nil
            // Left behind by a job process that crashed.
            let wav = URL(fileURLWithPath: request.audioDir, isDirectory: true)
                .appendingPathComponent(FileTranscriptionRequest.decodedFile)
            try? FileManager.default.removeItem(at: wav)
        }
        if !answered, !shuttingDown {
            output.send(.error(code: failure.code, message: failure.message, recoverable: true))
        }
    }

    /// In the job process (`steno-audio --job`): runs the job of `line` and returns once it
    /// answered. `cancel_file` reaches it through `handle(line:)` meanwhile.
    func runJob(line: String) async {
        switch CommandParser.parse(line) {
        case let .success(.diarize(meetingId, audioDir, file)):
            await diarize(meetingId: meetingId, audioDir: audioDir, file: file)
        case let .success(.retranscribe(meetingId, audioDir, language, vocabulary, items)):
            await retranscribe(meetingId: meetingId, audioDir: audioDir, language: language,
                               vocabulary: vocabulary, items: items)
        case let .success(.transcribeFile(request)):
            let cancel = CancelFlag()
            fileJob = (request.requestId, cancel)
            await transcribeFile(request, cancel: cancel)
        case .success:
            output.send(.error(code: .badCommand, message: "steno-audio --job : commande de travail attendue",
                               recoverable: false))
        case let .failure(error):
            output.send(.error(code: .badCommand, message: error.message, recoverable: false))
        }
    }

    // MARK: Fichiers

    /// `transcribe_file`: decode, transcribe by excerpt, diarize; one `file_done` or one `file_*`
    /// error, never both. The decoded audio is deleted whatever the outcome.
    private func transcribeFile(_ request: FileTranscriptionRequest, cancel: CancelFlag) async {
        let started = Date()
        let id = request.requestId
        let output = self.output
        let throttle = ProgressThrottle { stage, done, total in
            output.send(.fileProgress(requestId: id, stage: stage, done: done, total: total))
        }
        let wav = URL(fileURLWithPath: request.audioDir, isDirectory: true).appendingPathComponent(FileTranscriptionRequest.decodedFile)
        defer {
            try? FileManager.default.removeItem(at: wav)
            fileJob = nil
        }
        do {
            let duration = try await MediaDecoder.decode(URL(fileURLWithPath: request.file), to: wav, cancel: cancel) { done, total in
                throttle.report(.decode, done: done, total: total)
            }
            throttle.report(.decode, done: duration, total: duration, force: true)
            Log.info("file decoded: \(String(format: "%.1f", duration)) s of audio in \(String(format: "%.1f", Date().timeIntervalSince(started))) s")
            try cancel.check()

            let recognize = try await fileRecognizer(language: request.language)
            let source: AudioClipSource
            do {
                source = try WavClipReader(wav)
            } catch {
                throw FileImportError.failed("audio décodé illisible (\(error))")
            }
            let vad = await models.makeVAD()
            throttle.report(.transcribe, done: 0, total: duration, force: true)
            let sentences = try await FileTranscriber.transcribe(
                source: source, vad: vad, language: request.language,
                corrector: VocabularyCorrector(vocabulary: request.vocabulary), cancel: cancel,
                recognize: recognize,
                progress: { throttle.report(.transcribe, done: $0, total: duration) },
                emit: { t0, t1, text in output.send(.fileSegment(requestId: id, t0: t0, t1: t1, text: text)) })
            throttle.report(.transcribe, done: duration, total: duration, force: true)
            Log.info("file transcribed: \(sentences) sentences (\(vad.name) voice detection)")

            var turns: [DiarizationTurn] = []
            if request.diarize && sentences > 0 {
                try cancel.check()
                throttle.report(.diarize, done: 0, total: duration, force: true)
                turns = await fileTurns(wav)
                throttle.report(.diarize, done: duration, total: duration, force: true)
            }
            try cancel.check()
            output.send(.fileDone(requestId: id, duration: duration, turns: turns))
            Log.info("file transcription done in \(String(format: "%.1f", Date().timeIntervalSince(started))) s")
        } catch {
            let failure = MediaDecoder.classify(error)
            if failure == .cancelled {
                Log.info("file transcription stopped (cancelled)")
            } else {
                Log.warn("file transcription: \(failure)")
            }
            output.send(.error(code: failure.code, message: failure.description, recoverable: true))
        }
        await models.releaseDiarizer()
        if session == nil {
            await models.unload()
        }
    }

    /// The model that transcribes a file: the end-of-meeting one in `language`, else the live one
    /// with `language` as its hint (a language the final model does not know).
    private func fileRecognizer(language: String) async throws -> ([Float]) async throws -> String {
        do {
            let final = try await models.finalRecognizer(language: language, captureRunning: session != nil)
            return { try await final.transcribe($0) }
        } catch {
            Log.warn("file transcription: end-of-meeting model unavailable for \(language) (\(error)): live model used")
        }
        guard let live = await models.recognizer() else {
            throw FileImportError.failed("modèle de transcription indisponible")
        }
        return { try await live.transcribeDetailed($0, language: language).text }
    }

    /// Speaker turns of the decoded file; none when diarization fails (the transcript is kept).
    private func fileTurns(_ wav: URL) async -> [DiarizationTurn] {
        do {
            let diarizer = try await models.diarizer(captureRunning: session != nil)
            return try await runDiarization(fileURL: wav, diarizer: diarizer)
        } catch SpeakerDiarizerError.noSpeech {
            return []
        } catch {
            Log.warn("file diarization failed (\(error)): speakers left unnamed")
            return []
        }
    }

    // MARK: Apps surveillées

    private func snapshotChanged(_ snapshot: CallSnapshot) {
        // La session ignore une source identique à la précédente.
        session?.updateTapSource(tapSource(for: snapshot))
    }

    /// Processus à taper : ceux des apps de `start.apps` (ou de toutes les apps surveillées).
    private func tapSource(for snapshot: CallSnapshot) -> TapSource {
        let apps = CaptureAppSelection.resolve(requested: captureRequest, watched: snapshot.apps.map(\.app)).apps
        return TapSource(appNames: apps.map(\.name), processes: snapshot.processObjects(forApps: apps.map(\.id)))
    }

    // MARK: Arrêt

    /// Arrêt propre : capture coupée (segments vidés si possible en 5 s), sortie vidée, exit(0).
    func shutdown(reason: String) async {
        guard !shuttingDown else { return }
        shuttingDown = true
        Log.info("arrêt (\(reason))")
        monitor.stop()
        deviceWatcher.stop()
        feedback.stop()
        for job in jobProcesses.values {
            job.terminate()
        }
        if let s = session {
            session = nil
            await runWithTimeout(seconds: 5) { await s.stop() }
            output.send(.state(.stopped))
        }
        output.drain()
        exit(0)
    }
}
