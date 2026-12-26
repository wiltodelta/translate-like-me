import XCTest
@testable import TranslateLikeMe

@MainActor
final class PopupControllerTests: XCTestCase {
    func testFixableProblemsOpenTheirSettingsPane() {
        let popup = PopupController(showsWindow: false)
        var opened: [SettingsPane?] = []
        let observer = NotificationCenter.default.addObserver(forName: .openSettings, object: nil, queue: nil) { note in
            let pane = note.object as? SettingsPane
            MainActor.assumeIsolated { opened.append(pane) }
        }
        defer { NotificationCenter.default.removeObserver(observer) }

        popup.showError("Test")
        XCTAssertNil(popup.model.action)
        popup.showError("Test", settings: .rewrite)
        popup.model.action?.handler()
        // The text tells the user to switch engines, so the last viewed pane is not enough.
        popup.showLimitReached("Limit")
        popup.model.action?.handler()
        XCTAssertEqual(opened, [.rewrite, .translation])
    }

    func testOnlyEngineSetupFailuresOfferSettings() {
        for error in [TranslatorError.notSignedIn(.anthropic), TranslatorError.binaryNotFound("claude"),
                      LocalModelError.notDownloaded(.gemma4E2B),
                      LocalModelError.insufficientMemory(.gemma4Model12B)] as [any Error] {
            XCTAssertEqual(TranslationController.settingsPane(for: error), .translation, "\(error)")
        }
        XCTAssertNil(TranslationController.settingsPane(for: TranslatorError.timedOut))
    }
}
