import AppKit
import Carbon
import Foundation
import os
import XCTest
@testable import TranslateLikeMe
import TranslateLikeMeBridgeKit

@MainActor
final class AppEditionAndBridgeTests: XCTestCase {
    func testEditionResolutionAndCapabilities() {
        XCTAssertEqual(
            AppEdition.resolve(bundleID: "com.wiltodelta.translatelikeme", argument: nil, compiledForAppStore: false),
            .direct
        )
        XCTAssertEqual(
            AppEdition.resolve(bundleID: "com.wiltodelta.translatelikeme.mas", argument: nil,
                               compiledForAppStore: false),
            .appStore
        )
        XCTAssertEqual(
            AppEdition.resolve(bundleID: "com.wiltodelta.translatelikeme.mas.dev", argument: nil,
                               compiledForAppStore: false),
            .appStore
        )
        XCTAssertEqual(
            AppEdition.resolve(bundleID: "com.wiltodelta.translatelikeme", argument: "mas",
                               compiledForAppStore: false),
            .appStore
        )
        XCTAssertEqual(
            AppEdition.resolve(bundleID: "com.wiltodelta.translatelikeme.mas", argument: "direct",
                               compiledForAppStore: true),
            .direct
        )

        XCTAssertTrue(AppEdition.direct.supportsCLIEngines)
        XCTAssertTrue(AppEdition.direct.supportsSelfUpdate)
        XCTAssertTrue(AppEdition.direct.requiresOwnAccessibility)

        XCTAssertFalse(AppEdition.appStore.supportsCLIEngines)
        XCTAssertFalse(AppEdition.appStore.supportsSelfUpdate)
        XCTAssertFalse(AppEdition.appStore.requiresOwnAccessibility)
        let appStoreDefault = KeyCombo(keyCode: 40, modifiers: Int(cmdKey | optionKey))
        let rightOption = KeyCombo(keyCode: 61, modifiers: Int(optionKey))
        XCTAssertEqual(AppEdition.appStore.defaultDictationShortcut, appStoreDefault)
        XCTAssertEqual(AppEdition.appStore.activeDictationShortcut(for: rightOption, canInsertDirectly: false),
                       appStoreDefault)
        XCTAssertEqual(AppEdition.appStore.activeDictationShortcut(for: rightOption, canInsertDirectly: true),
                       rightOption)
        XCTAssertEqual(AppEdition.direct.activeDictationShortcut(for: rightOption, canInsertDirectly: false),
                       rightOption)
    }

    func testResultCopiesOnlyOnRequestAndResetsFeedbackForTheNextPopup() {
        var copied: [String] = []
        let popup = PopupController(showsWindow: false, copyText: { copied.append($0) })
        popup.showResult("Коммит готов.", kind: .dictation)
        let firstID = popup.model.resultID
        XCTAssertEqual(popup.model.resultKind, .dictation)
        XCTAssertTrue(copied.isEmpty)
        popup.model.action?.handler()
        XCTAssertEqual(copied, ["Коммит готов."])
        XCTAssertTrue(popup.model.copied)

        popup.showResult("Коммит готов.", kind: .dictation)
        XCTAssertNotEqual(popup.model.resultID, firstID)
        XCTAssertFalse(popup.model.copied)
        popup.showError("Test")
        XCTAssertNil(popup.model.resultKind)
    }

    func testSupportLinksAndEmptyClipboardPopupHelp() {
        XCTAssertEqual(AppEdition.privacyURL.absoluteString,
                       "https://wiltodelta.com/projects/translate-like-me/privacy/")
        XCTAssertEqual(AppEdition.supportURL.absoluteString,
                       "https://wiltodelta.com/projects/translate-like-me/support/")
        XCTAssertTrue(AppEdition.appStore.showsDirectInsertionHelp(canInsertDirectly: false))
        XCTAssertFalse(AppEdition.appStore.showsDirectInsertionHelp(canInsertDirectly: true))
        XCTAssertFalse(AppEdition.direct.showsDirectInsertionHelp(canInsertDirectly: false))
        XCTAssertFalse(AppEdition.direct.showsDirectInsertionHelp(canInsertDirectly: true))

        var openedURLs: [URL] = []
        let popup = PopupController(showsWindow: false, openURL: { openedURLs.append($0) })
        popup.showEmptyClipboardHelp()
        XCTAssertEqual(popup.model.header, String(localized: "Shortcut needs copied text"))
        XCTAssertEqual(popup.model.body,
                       String(localized: "Copy text first (⌘C) or use Services from the context menu."))
        XCTAssertEqual(popup.model.action?.title, String(localized: "Replacing Text in Place"))
        popup.model.action?.handler()
        XCTAssertEqual(openedURLs, [AppEdition.supportURL])
    }

    func testStatusMenuOmitsCheckForUpdatesInAppStoreMode() {
        let controller = DictationController(
            enabled: false,
            engine: ControlledDictationEngine(),
            recorder: ControlledDictationRecorder(),
            interaction: DictationInteraction(endCapture: {}, showError: { _ in }, showResult: { _ in }, deliver: nil)
        )
        let masMenu = StatusMenu(dictation: { controller }, pendingUpdate: { "9.9.9" }, showsUpdates: false)
        masMenu.rebuild()
        let masTitles = masMenu.menu.items.map(\.title)
        XCTAssertFalse(masTitles.contains(String(localized: "Check for Updates…")))
        XCTAssertFalse(masTitles.contains(String(localized: "Install Update…")))
        XCTAssertTrue(masTitles.contains(String(localized: "Settings…")))

        let directMenu = StatusMenu(dictation: { controller }, pendingUpdate: { nil }, showsUpdates: true)
        directMenu.rebuild()
        XCTAssertTrue(directMenu.menu.items.map(\.title).contains(String(localized: "Check for Updates…")))
    }

    func testAppStoreOnboardingCompletesWithMicrophoneOnly() async {
        var mic = false
        var openedAccessibility = false
        var completed = false
        let flow = OnboardingFlow(
            effects: .init(
                speech: { $0(1) },
                translation: {},
                translationState: { .ready },
                cancelDownload: {},
                microphoneGranted: { mic },
                accessibilityGranted: { false },
                requestMicrophone: { mic = true; return true },
                openMicrophoneSettings: {},
                openAccessibilitySettings: { openedAccessibility = true },
                activateDictation: {},
                deactivateDictation: {},
                complete: { completed = true }
            ),
            requiresAccessibility: false
        )
        flow.prepare()
        await flow.operation?.value
        XCTAssertTrue(flow.modelsReady)
        flow.continueFromPreparation()
        XCTAssertEqual(flow.step, .permissions)

        flow.permissionAction()
        await flow.operation?.value
        XCTAssertTrue(flow.permissionsReady)

        flow.permissionAction()
        await flow.operation?.value
        XCTAssertEqual(flow.step, .usage)
        XCTAssertFalse(openedAccessibility)
        XCTAssertTrue(flow.finish())
        XCTAssertTrue(completed)
    }

    func testSandboxedFallbacksWithoutBridgeConnected() async throws {
        let socketURL = URL(fileURLWithPath: "/tmp/tlm-absent-\(UUID().uuidString.prefix(8)).sock")
        let clipboard = FakeClipboardBox("Bonjour")
        let client = BridgeClient(
            socketURL: socketURL,
            sameUserOnly: true,
            autoStart: false,
            readClipboardText: { clipboard.text }
        )
        defer { client.stop() }

        var recorded: String?
        let outcome = try await client.runSelection(
            recordResult: { text in await MainActor.run { recorded = text } },
            transform: { "Translated: \($0)" }
        )
        XCTAssertEqual(outcome, .result("Translated: Bonjour"))
        XCTAssertEqual(recorded, "Translated: Bonjour")

        clipboard.text = "   "
        let emptyOutcome = try await client.runSelection(
            recordResult: { _ in },
            transform: { $0 }
        )
        XCTAssertEqual(emptyOutcome, .emptyClipboard)

        let delivered = try await client.deliverDictation(
            "Hello world.",
            vocabulary: .empty,
            languageIdentifiers: ["en"]
        )
        XCTAssertFalse(delivered)
    }

    func testLiveBridgeHostServerAndClientOverUnixSocket() async throws {
        let dir = URL(fileURLWithPath: "/tmp/tlm-b-\(UUID().uuidString.prefix(8))", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let socketURL = dir.appendingPathComponent("s")

        let countLock = OSAllocatedUnfairLock(initialState: 0)
        let server = BridgeHostServer(socketURL: socketURL, sameUserOnly: true) { count in
            countLock.withLock { $0 = count }
        }
        XCTAssertTrue(server.start())
        defer { server.stop() }

        let client = BridgeClient(
            socketURL: socketURL,
            sameUserOnly: true,
            autoStart: true,
            readClipboardText: { nil }
        )
        defer { client.stop() }

        try await waitUntil { client.isConnected && countLock.withLock({ $0 }) == 1 }
        XCTAssertNotNil(client.bridgeVersion)

        let secondClient = BridgeClient(
            socketURL: socketURL,
            sameUserOnly: true,
            autoStart: true,
            readClipboardText: { nil }
        )
        defer { secondClient.stop() }
        try await waitUntil { secondClient.isConnected && countLock.withLock({ $0 }) == 2 }

        server.broadcastTrustIfChanged(true)
        try await waitUntil { client.canInsertDirectly && secondClient.canInsertDirectly }
        server.broadcastTrustIfChanged(false)
        try await waitUntil { !client.canInsertDirectly && !secondClient.canInsertDirectly }

        secondClient.stop()
        try await waitUntil { countLock.withLock({ $0 }) == 1 }
    }

    func testSystemServicesProviderReplacesSelectionInPlace() {
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        board.clearContents()
        board.setString("Hello service", forType: .string)

        let results = LastResults.shared
        SystemServicesProvider.shared.performService(on: board, kind: .translation, error: nil) { input in
            "Привет: \(input)"
        }
        XCTAssertEqual(board.string(forType: .string), "Привет: Hello service")
        XCTAssertEqual(results[.translation], "Привет: Hello service")
    }

    func testServiceThatOutlivesItsDeadlineReportsTheTimeout() {
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        board.clearContents()
        board.setString("Hello service", forType: .string)
        var shown: [String] = []
        SystemServicesProvider.shared.performService(on: board, kind: .translation, error: nil, timeout: 0.05,
                                                     present: { shown.append($0.localizedDescription) },
                                                     transform: { _ in
            try await Task.sleep(for: .seconds(60))
            return "late"
        })
        XCTAssertEqual(shown, [TranslatorError.timedOut.localizedDescription])
        XCTAssertEqual(board.string(forType: .string), "Hello service")
        XCTAssertFalse(TranslationActivity.shared.isBusy)
    }

    private func waitUntil(
        timeout: Duration = .seconds(3),
        condition: @escaping @MainActor () -> Bool
    ) async throws {
        let deadline = ContinuousClock.now.advanced(by: timeout)
        while !condition() {
            if ContinuousClock.now >= deadline {
                XCTFail("Timed out waiting for condition")
                return
            }
            try await Task.sleep(for: .milliseconds(15))
        }
    }
}

@MainActor
private final class FakeClipboardBox {
    var text: String?
    init(_ text: String?) { self.text = text }
}
