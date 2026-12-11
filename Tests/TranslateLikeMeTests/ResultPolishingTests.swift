import os
import XCTest
@testable import TranslateLikeMe

final class ResultPolishingTests: XCTestCase {
    private let draft = "The project stayed within its budget after we cut spending by 18% in 2026."

    func testDisabledPassDoesNotCallTheModel() async throws {
        let result = try await ResultPolishing.apply(to: draft, enabled: false, onStart: {
            XCTFail("Polishing progress was shown while disabled")
        }, complete: { text in
            XCTFail("The optional model ran while disabled")
            return text
        })
        XCTAssertEqual(result, draft)
    }

    func testUsesThePrimaryResultAndPreservesNumbers() async throws {
        let polished = "Cutting spending by 18% in 2026 kept the project within budget."
        let started = OSAllocatedUnfairLock(initialState: false)
        let result = try await ResultPolishing.apply(to: draft, enabled: true, onStart: {
            started.withLock { $0 = true }
        }, complete: { text in
            XCTAssertTrue(started.withLock { $0 })
            XCTAssertEqual(text, self.draft)
            return polished
        })
        XCTAssertEqual(result, polished)

        let changed = try await ResultPolishing.apply(to: draft, enabled: true, complete: { _ in
            "Cutting spending by 19% in 2026 kept the project within budget."
        })
        XCTAssertEqual(changed, draft)
    }

    func testFailureKeepsThePrimaryResultButCancellationPropagates() async throws {
        let result = try await ResultPolishing.apply(to: draft, enabled: true, complete: { _ in
            throw LocalModelError.outputLimit
        })
        XCTAssertEqual(result, draft)

        do {
            _ = try await ResultPolishing.apply(to: draft, enabled: true, complete: { _ in throw CancellationError() })
            XCTFail("Cancellation must not deliver the primary result")
        } catch is CancellationError {
            // Expected.
        }
    }
}
