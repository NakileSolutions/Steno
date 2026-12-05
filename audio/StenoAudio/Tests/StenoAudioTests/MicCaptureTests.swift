import XCTest
@testable import StenoAudioKit

/// The engine start is simulated (`startEngineForTesting`): these tests need no microphone,
/// only the HAL listeners on the system object.
final class MicCaptureTests: XCTestCase {
    private struct SimulatedFailure: Error {}

    func testFailedStartStillFollowsDeviceChanges() {
        let mic = MicCapture(voiceProcessing: false,
                             startEngineForTesting: { throw SimulatedFailure() },
                             onSamples: { _, _ in })
        XCTAssertFalse(mic.followsDeviceChanges)

        XCTAssertThrowsError(try mic.start())
        XCTAssertTrue(mic.followsDeviceChanges, "listeners registered even though the engine did not start")

        mic.stop()
        XCTAssertFalse(mic.followsDeviceChanges, "stop releases the listeners")

        // A new start after stop registers them again.
        XCTAssertThrowsError(try mic.start())
        XCTAssertTrue(mic.followsDeviceChanges)
        mic.stop()
    }

    func testRetryAfterFailedStartKeepsFollowingDeviceChanges() {
        // Only touched on the capture's queue (start and restarts).
        var calls = 0
        let mic = MicCapture(voiceProcessing: false,
                             startEngineForTesting: {
                                 calls += 1
                                 if calls == 1 { throw SimulatedFailure() }
                             },
                             onSamples: { _, _ in })
        let recovered = expectation(description: "microphone restarted")
        mic.onRecovered = { recovered.fulfill() }

        XCTAssertThrowsError(try mic.start())
        mic.restartNow(reason: "test")
        wait(for: [recovered], timeout: 5)

        XCTAssertTrue(mic.followsDeviceChanges)
        mic.stop()
        XCTAssertFalse(mic.followsDeviceChanges)
    }
}
