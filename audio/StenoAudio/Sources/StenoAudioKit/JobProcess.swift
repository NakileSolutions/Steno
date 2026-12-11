// Post-meeting jobs (`diarize`, `retranscribe`, `transcribe_file`) run in a short-lived child
// process, `steno-audio --job`, so that the memory they use goes back to the system when it exits.
//
// Why a process: the retranscription model (~1 GB), the diarizer and the decoded audio of an
// imported file are freed after each job, but macOS's allocator keeps the freed pages in the
// process (`malloc_zone_pressure_relief` returns nothing on macOS 26): after a retranscription
// the sidecar kept a 675 MB footprint for 4 MB of live data, until the next job reused it
// (issue #1002, `docs/spikes.md` S5). A process that exits gives all of it back.
//
// The child speaks the same protocol: it reads the job's command line (and `cancel_file` for an
// import) on stdin, writes its messages on stdout, which the sidecar copies to its own stdout
// unchanged, and logs on stderr, which it shares with the sidecar. It exits once the job answered.

import Foundation

/// One job run in a child process.
final class JobProcess: @unchecked Sendable {
    /// The messages that end a job: its result, or an error.
    static let finalTypes: Set<String> = ["diarization", "retranscription", "file_done", "error"]

    private let process = Process()
    private let input = Pipe()
    private let lock = NSLock()
    private var inputOpen = true
    /// Lines sent before the job's command reached the child: they follow it.
    private var pending: [String]? = []

    /// `executable` and `arguments`: `steno-audio --job` (another program in tests).
    init(executable: URL, arguments: [String]) {
        process.executableURL = executable
        process.arguments = arguments
        process.standardInput = input
        // Logs go where the sidecar's go (the core's log).
        process.standardError = FileHandle.standardError
    }

    /// The sidecar's own executable, run as `steno-audio --job`. Not `Bundle.main`: inside
    /// Steno.app, that is the app's main executable, not the sidecar.
    static func sidecar() -> (URL, [String])? {
        var buffer = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        guard proc_pidpath(getpid(), &buffer, UInt32(buffer.count)) > 0 else { return nil }
        return (URL(fileURLWithPath: String(cString: buffer)), ["--job"])
    }

    /// Starts the child, sends it `command` (one protocol line), copies each line it writes to
    /// `forward` and returns once it exited: `true` if one of those lines ended the job
    /// (`finalTypes`). Throws if the child could not start.
    func run(command: String, forward: @escaping (Data) -> Void) async throws -> Bool {
        let stdout = Pipe()
        process.standardOutput = stdout
        let exited = AsyncStream<Void>.makeStream()
        process.terminationHandler = { _ in
            exited.continuation.yield()
            exited.continuation.finish()
        }
        try process.run()
        start(command)

        var answered = false
        var line = Data()
        // Byte by byte, split on "\n" only: a sentence may hold other line separators (U+2028).
        for try await byte in stdout.fileHandleForReading.bytes {
            guard byte == 0x0A else {
                line.append(byte)
                continue
            }
            if !line.isEmpty {
                answered = answered || Self.endsJob(line)
                line.append(0x0A)
                forward(line)
            }
            line = Data()
        }
        for await _ in exited.stream {}
        closeInput()
        if process.terminationStatus != 0 {
            Log.warn("job process exited with status \(process.terminationStatus)")
        }
        return answered
    }

    /// Sends one more command line to the child (`cancel_file`); ignored once its input is closed.
    func send(_ line: String) {
        lock.lock()
        defer { lock.unlock() }
        if pending != nil {
            pending?.append(line)
        } else {
            write(line)
        }
    }

    /// Writes the job's command, then the lines sent before it.
    private func start(_ command: String) {
        lock.lock()
        defer { lock.unlock() }
        write(command)
        for line in pending ?? [] {
            write(line)
        }
        pending = nil
    }

    /// Under `lock`.
    private func write(_ line: String) {
        guard inputOpen else { return }
        // The throwing API: the plain `write(_:)` raises an Objective-C exception once the child
        // has exited (EPIPE), which Swift cannot catch.
        try? input.fileHandleForWriting.write(contentsOf: Data((line + "\n").utf8))
    }

    /// Stops the child (sidecar shutting down).
    func terminate() {
        if process.isRunning { process.terminate() }
    }

    private func closeInput() {
        lock.lock()
        defer { lock.unlock() }
        guard inputOpen else { return }
        inputOpen = false
        try? input.fileHandleForWriting.close()
    }

    /// Whether a line the child wrote ends the job.
    static func endsJob(_ line: Data) -> Bool {
        guard let object = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
              let type = object["type"] as? String
        else { return false }
        return finalTypes.contains(type)
    }
}
