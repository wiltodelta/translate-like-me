import Foundation
import TranslateLikeMeBridgeKit
import XCTest
@testable import TranslateLikeMe

final class RustFFIBridgeTests: XCTestCase {
    func testSyncCallDecodesEnvelopeAndPropagatesUnknownMethodError() throws {
        struct EchoReply: Decodable { let isEcho: Bool }
        let echo: EchoReply = try FFIBridge.callDict(
            "translator.isEcho",
            ["result": "İstanbul", "source": "istanbul"]
        )
        XCTAssertTrue(echo.isEcho)

        XCTAssertThrowsError(try FFIBridge.callVoid("nonexistent.ffi.method")) { error in
            guard let ffiError = error as? FFIError else {
                return XCTFail("Expected FFIError, got \(error)")
            }
            XCTAssertTrue(ffiError.message.contains("Unknown method"))
        }
    }

    func testAsyncCallCancelsCleanlyAndPropagatesCancellationError() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("tlm-ffi-cancel-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let sleeper = dir.appendingPathComponent("slow-cli")
        try """
        #!/bin/sh
        sleep 30
        """.write(to: sleeper, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: sleeper.path)

        struct RunReply: Decodable, Sendable {
            let text: String?
            let translatorError: RustTranslatorErrorDTO?
        }

        let started = ContinuousClock.now
        let task = Task {
            let reply: RunReply = try await FFIBridge.callAsyncDict("cli.run", [
                "provider": "anthropic",
                "binary": sleeper.path,
                "system": "SYS",
                "text": "Hello"
            ])
            if let dto = reply.translatorError {
                throw TranslatorError.decode(from: dto)
            }
            return reply.text
        }
        try await Task.sleep(for: .milliseconds(80))
        task.cancel()
        do {
            _ = try await task.value
            XCTFail("Expected CancellationError")
        } catch is CancellationError {
            XCTAssertLessThan(started.duration(to: .now), .seconds(3))
        }
    }

    func testBinaryAudioPipelineNormalizesAndRejectsMissingFile() throws {
        let missing = FileManager.default.temporaryDirectory
            .appendingPathComponent("nonexistent-\(UUID().uuidString).wav")
        XCTAssertThrowsError(try DictationAudioLoader.load(missing)) { error in
            XCTAssertEqual(error as? DictationError, .microphone)
        }

        let quiet: [Float] = (0..<16_000).map { idx in
            sin(Float(idx) * 0.1) * 0.02
        }
        let gained = DictationAudioGain.normalize(quiet)
        XCTAssertEqual(gained.samples.count, quiet.count)
        XCTAssertGreaterThan(gained.gain, 1.0)
    }

    @MainActor
    func testSuiteUserDefaultsPtrDelegatesMigrationsAndCancellationCleanly() async throws {
        let suiteName = "com.wiltodelta.tlm.ffi.\(UUID().uuidString)"
        let suite = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { suite.removePersistentDomain(forName: suiteName) }

        FirstRunRecommendations.apply(
            in: suite,
            suggestions: ["en", "de"],
            physicalMemory: 16 << 30
        )
        let pairs = try XCTUnwrap(Settings.storedPairs(in: suite))
        XCTAssertEqual(pairs.count, 1)
        XCTAssertEqual(pairs.first?.first, "en")
        XCTAssertEqual(pairs.first?.second, "de")
        XCTAssertTrue(Settings.canRecommendProvider(in: suite))

        suite.set("concise formal tone", forKey: "style")
        Settings.moveStyleIntoPairs(in: suite)
        XCTAssertNil(suite.string(forKey: "style"))
        XCTAssertEqual(Settings.storedPairs(in: suite)?.first?.style, "concise formal tone")

        let client = BridgeClient(
            socketURL: URL(fileURLWithPath: "/tmp/tlm-unused-\(UUID().uuidString.prefix(8)).sock"),
            sameUserOnly: true,
            autoStart: false,
            readClipboardText: { "Fallback clip" }
        )
        defer { client.stop() }

        let entered = TestGate()
        let task = Task { @MainActor in
            try await client.runSelection(
                recordResult: { _ in },
                transform: { _ in
                    await entered.open()
                    try await Task.sleep(for: .seconds(10))
                    return "Never reached"
                }
            )
        }
        await entered.wait()
        task.cancel()
        do {
            _ = try await task.value
            XCTFail("Expected CancellationError")
        } catch is CancellationError {}

        let followUp = try await client.runSelection(
            recordResult: { _ in },
            transform: { "Translated: \($0)" }
        )
        XCTAssertEqual(followUp, .result("Translated: Fallback clip"))
    }

    func testFFIEnvelopeDecodesNullOkAndDictationShortcutCanBeCleared() throws {
        let suiteName = "com.wiltodelta.tlm.nullok.\(UUID().uuidString)"
        let suite = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { suite.removePersistentDomain(forName: suiteName) }

        let ptrAddr = UInt64(UInt(bitPattern: Unmanaged.passUnretained(suite).toOpaque()))
        try withExtendedLifetime(suite) {
            let saved = KeyCombo(keyCode: 61, modifiers: 2048)
            let savedData = try JSONEncoder().encode(saved)
            let savedObj = try JSONSerialization.jsonObject(with: savedData)
            try FFIBridge.callVoid(
                "settings.set",
                ["field": "dictationShortcut", "value": savedObj, "defaultsPtr": ptrAddr]
            )
            let loaded: KeyCombo? = try FFIBridge.callDict(
                "settings.get",
                ["field": "dictationShortcut", "defaultsPtr": ptrAddr]
            )
            XCTAssertEqual(loaded, saved)

            try FFIBridge.callVoid(
                "settings.set",
                ["field": "dictationShortcut", "value": NSNull(), "defaultsPtr": ptrAddr]
            )
            let cleared: KeyCombo? = try FFIBridge.callDict(
                "settings.get",
                ["field": "dictationShortcut", "defaultsPtr": ptrAddr]
            )
            XCTAssertNil(cleared)
        }

        try FFIBridge.callVoid("platform.hotkeysPause", ["paused": false])
        try FFIBridge.callVoid("platform.hotkeysReload", [
            "specs": [[
                "keyCode": 61,
                "modifiers": 0,
                "isOptionOnly": true,
                "kind": "dictation",
                "useBridgeOption": true
            ]]
        ])
        struct PauseReply: Decodable {
            let active: Bool
            let keyCode: Int?
        }
        let pauseReply: PauseReply = try FFIBridge.callDict("platform.hotkeysPause", ["paused": true])
        XCTAssertTrue(pauseReply.active)
        XCTAssertNil(pauseReply.keyCode)
        try FFIBridge.callVoid("platform.hotkeysPause", ["paused": false])
        try FFIBridge.callVoid("platform.hotkeysReload", ["specs": []])
    }

    func testDictationErrorDownloadFailedPreservesServerDetail() {
        let err = DictationError.fromRustCode("downloadFailed", detail: "HTTP 503 Service Unavailable")
        XCTAssertEqual(err as? DictationError, .downloadFailed("HTTP 503 Service Unavailable"))
        XCTAssertEqual(err.localizedDescription, "HTTP 503 Service Unavailable")
    }
}
