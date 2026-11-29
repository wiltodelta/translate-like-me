import XCTest
@testable import TranslateLikeMe

final class DictationTests: XCTestCase {
    func testCaptureStartupStopsOnReleaseAndCancellationRejectsLateStart() {
        var session = DictationSession()
        let id = session.begin(.starting)
        XCTAssertEqual(session.releaseAction(), .stop)
        _ = session.begin(.cancelling)
        XCTAssertFalse(session.transition(.recording, for: id))
        XCTAssertEqual(session.releaseAction(), .ignore)
    }

    func testReleaseStopsCapturedAudioAndNeverStopsAnUnrelatedOperation() {
        var session = DictationSession()
        _ = session.begin(.starting)
        XCTAssertEqual(session.releaseAction(), .stop)
        _ = session.begin(.recording)
        XCTAssertEqual(session.releaseAction(), .stop)
        for phase: DictationSession.Phase in [.disabled, .preparing, .ready, .recognizing, .failed] {
            _ = session.begin(phase)
            XCTAssertEqual(session.releaseAction(), .ignore)
        }
    }

    func testCancellationRejectsLateRecognitionAndNewSessionUsesNewIdentity() {
        var session = DictationSession()
        let cancelled = session.begin(.recognizing)
        _ = session.begin(.cancelling)
        XCTAssertFalse(session.transition(.ready, for: cancelled))
        XCTAssertFalse(session.accepts(cancelled, in: .recognizing))
        let next = session.begin(.starting)
        XCTAssertNotEqual(next, cancelled)
        XCTAssertFalse(session.transition(.recording, for: cancelled))
        XCTAssertTrue(session.transition(.recording, for: next))
    }

    func testQueuedMeterCallbackCannotReturnRecognitionToRecording() {
        var session = DictationSession()
        let id = session.begin(.starting)
        XCTAssertTrue(session.transition(.recording, for: id))
        XCTAssertTrue(session.transition(.recognizing, for: id))
        XCTAssertFalse(session.transition(.recording, for: id))
        XCTAssertEqual(session.phase, .recognizing)
    }
}
