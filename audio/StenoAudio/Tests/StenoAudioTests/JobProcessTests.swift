import Foundation
import XCTest
@testable import StenoAudioKit

/// Post-meeting jobs run in a child process (issue #1002). `/bin/sh` scripts stand in for
/// `steno-audio --job`: they read the command lines and write protocol lines.
final class JobProcessTests: XCTestCase {
    private var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("steno-job-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: dir)
    }

    private func shell(_ script: String) -> (URL, [String]) {
        (URL(fileURLWithPath: "/bin/sh"), ["-c", script])
    }

    private func received() throws -> [String] {
        try String(contentsOf: dir.appendingPathComponent("stdin.txt"), encoding: .utf8)
            .split(separator: "\n").map(String.init)
    }

    func testTheChildGetsTheCommandAndItsLinesAreForwardedUnchanged() async throws {
        let (program, args) = shell("""
            read cmd; printf '%s\\n' "$cmd" > '\(dir.path)/stdin.txt'
            echo '{"type":"file_progress","request_id":"r","stage":"decode","done":1,"total":2}'
            echo '{"type":"diarization","meeting_id":"m","turns":[],"text":"a\u{2028}b"}'
            """)
        let job = JobProcess(executable: program, arguments: args)
        let lines = Lines()

        let answered = try await job.run(command: #"{"cmd":"diarize","meeting_id":"m","audio_dir":"/x"}"#, forward: lines.add)

        XCTAssertTrue(answered)
        XCTAssertEqual(try received(), [#"{"cmd":"diarize","meeting_id":"m","audio_dir":"/x"}"#])
        XCTAssertEqual(lines.all(), [
            #"{"type":"file_progress","request_id":"r","stage":"decode","done":1,"total":2}"# + "\n",
            #"{"type":"diarization","meeting_id":"m","turns":[],"text":"a\#u{2028}b"}"# + "\n",
        ], "one line per message, even with a line separator inside a sentence")
    }

    func testAChildThatEndsWithoutAnsweringIsReported() async throws {
        let (program, args) = shell(#"read cmd; echo '{"type":"file_progress","request_id":"r","stage":"decode","done":1,"total":2}'; exit 3"#)
        let job = JobProcess(executable: program, arguments: args)

        let answered = try await job.run(command: "{}", forward: { _ in })

        XCTAssertFalse(answered)
    }

    func testACancelSentBeforeTheChildStartedFollowsTheCommand() async throws {
        let (program, args) = shell("""
            read cmd; read cancel; printf '%s\\n%s\\n' "$cmd" "$cancel" > '\(dir.path)/stdin.txt'
            echo '{"type":"error","code":"file_cancelled","message":"x","recoverable":true}'
            """)
        let job = JobProcess(executable: program, arguments: args)
        job.send(Controller.cancelLine("r"))

        let answered = try await job.run(command: "job", forward: { _ in })

        XCTAssertTrue(answered)
        let lines = try received()
        XCTAssertEqual(lines.first, "job")
        let cancel = try XCTUnwrap(lines.last.flatMap { try JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: String] })
        XCTAssertEqual(cancel, ["cmd": "cancel_file", "request_id": "r"])
    }

    /// The controller sends the job's own error when its process died without answering: the
    /// core is never left waiting.
    func testTheControllerAnswersForAJobProcessThatDied() async throws {
        let sent = Lines()
        let controller = Controller(output: Output(writer: { sent.add($0); return true }),
                                    jobProgram: shell("read cmd; exit 1"))

        await controller.handle(line: #"{"cmd":"retranscribe","meeting_id":"m","audio_dir":"/x","language":"fr","vocabulary":[],"items":[]}"#)

        let reply = try await sent.first()
        XCTAssertEqual(reply["type"] as? String, "error")
        XCTAssertEqual(reply["code"] as? String, "retranscribe_failed")
    }

    /// One file at a time, as in process: a second import is refused while the first one runs.
    func testASecondFileWaitsForTheFirstJobProcess() async throws {
        let sent = Lines()
        let controller = Controller(output: Output(writer: { sent.add($0); return true }),
                                    jobProgram: shell("read cmd; read more"))
        let file = #"{"cmd":"transcribe_file","request_id":"r1","file":"/x.m4a","audio_dir":"\#(dir.path)","language":"fr","vocabulary":[],"diarize":false}"#

        await controller.handle(line: file)
        await controller.handle(line: file.replacingOccurrences(of: "r1", with: "r2"))
        let refused = try await sent.first()
        XCTAssertEqual(refused["code"] as? String, "file_failed")

        // Cancelling reaches the child, which then ends without answering: the controller answers.
        await controller.handle(line: #"{"cmd":"cancel_file","request_id":"r1"}"#)
        let answers = try await sent.waitFor(count: 2)
        XCTAssertEqual(answers[1]["code"] as? String, "file_failed")
    }
}

/// Lines written, kept in order.
private final class Lines: @unchecked Sendable {
    private let lock = NSLock()
    private var lines: [Data] = []

    func add(_ line: Data) {
        lock.lock(); lines.append(line); lock.unlock()
    }

    func all() -> [String] {
        lock.lock(); defer { lock.unlock() }
        return lines.map { String(decoding: $0, as: UTF8.self) }
    }

    /// Waits (at most 10 s) for `count` lines, parsed.
    func waitFor(count: Int, file: StaticString = #filePath, line: UInt = #line) async throws -> [[String: Any]] {
        for _ in 0..<200 {
            let parsed = all().compactMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any] }
            if parsed.count >= count { return parsed }
            try await Task.sleep(nanoseconds: 50_000_000)
        }
        XCTFail("fewer than \(count) lines written", file: file, line: line)
        return []
    }

    func first(file: StaticString = #filePath, line: UInt = #line) async throws -> [String: Any] {
        try await waitFor(count: 1, file: file, line: line).first ?? [:]
    }
}
