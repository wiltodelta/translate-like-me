import AppKit
import XCTest
@testable import TranslateLikeMe

@MainActor
final class ReviewPromptTests: XCTestCase {
    private var suiteName: String!
    private var defaults: UserDefaults!

    override func setUp() async throws {
        suiteName = "com.wiltodelta.translatelikeme.tests.review.\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suiteName)!
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suiteName)
    }

    func testRequestsOnceAfterThresholdInAppStoreEdition() {
        var calls = 0
        var clock = Date(timeIntervalSince1970: 1_700_000_000)
        var version = "3.7.38"
        let host = NSViewController()

        func request(isPreview: Bool = false) -> Bool {
            ReviewPrompt.requestIfEligible(
                in: host,
                defaults: defaults,
                edition: .appStore,
                version: version,
                now: clock,
                isPreview: isPreview,
                requestReview: { _ in calls += 1 }
            )
        }

        for _ in 0..<(ReviewPrompt.threshold - 1) {
            ReviewPrompt.recordCompletedAction(defaults: defaults, edition: .appStore)
            XCTAssertFalse(request())
        }
        XCTAssertEqual(calls, 0)

        ReviewPrompt.recordCompletedAction(defaults: defaults, edition: .appStore)
        // Preview launches never prompt.
        XCTAssertFalse(request(isPreview: true))
        XCTAssertEqual(calls, 0)

        XCTAssertTrue(request())
        XCTAssertEqual(calls, 1)

        // Same version never prompts twice.
        XCTAssertFalse(request())
        XCTAssertEqual(calls, 1)

        // Newer version within cooldown still waits.
        version = "3.7.39"
        clock = clock.addingTimeInterval(30 * 24 * 60 * 60)
        XCTAssertFalse(request())
        XCTAssertEqual(calls, 1)

        // Newer version past cooldown prompts again.
        clock = clock.addingTimeInterval(61 * 24 * 60 * 60)
        XCTAssertTrue(request())
        XCTAssertEqual(calls, 2)
    }

    func testDirectEditionNeverRecordsOrRequestsReview() {
        var calls = 0
        let host = NSViewController()

        for _ in 0..<(ReviewPrompt.threshold + 2) {
            ReviewPrompt.recordCompletedAction(defaults: defaults, edition: .direct)
        }
        XCTAssertFalse(
            ReviewPrompt.requestIfEligible(
                in: host,
                defaults: defaults,
                edition: .direct,
                version: "3.7.38",
                now: Date(timeIntervalSince1970: 1_700_000_000),
                isPreview: false,
                requestReview: { _ in calls += 1 }
            )
        )
        XCTAssertEqual(calls, 0)
    }
}
