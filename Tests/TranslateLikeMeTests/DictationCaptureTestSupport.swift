import Foundation
import XCTest
@testable import TranslateLikeMe

@MainActor
final class ControlledDictationEngine: DictationRecognizing {
    var loaded = false
    var transcript = ""
    var recognitionError: DictationError?
    var blockNextPreparation = false
    var failNextPreparation = false
    var preparations: [Bool] = []
    var models: [DictationModel] = []
    private(set) var loadedModel: DictationModel?
    var transcribed: [URL] = []
    private var pending: CheckedContinuation<Void, Never>?
    private var preparationObserver: CheckedContinuation<Void, Never>?
    private var unloadObserver: CheckedContinuation<Void, Never>?
    private var unloaded = false

    func prepare(model: DictationModel, download: Bool, progress: @escaping @Sendable (Double) -> Void) async throws {
        loaded = false
        unloaded = false
        preparations.append(download)
        models.append(model)
        if blockNextPreparation {
            blockNextPreparation = false
            await withCheckedContinuation {
                pending = $0
                preparationObserver?.resume()
                preparationObserver = nil
            }
        }
        try Task.checkCancellation()
        if failNextPreparation {
            failNextPreparation = false
            throw DictationError.notReady
        }
        loaded = true
        loadedModel = model
    }

    func transcribeResult(_ audio: URL) async throws -> DictationResult {
        XCTAssertTrue(loaded)
        transcribed.append(audio)
        if let recognitionError { throw recognitionError }
        return DictationResult(recognized: transcript, text: transcript)
    }

    func unload() async {
        loaded = false
        loadedModel = nil
        unloaded = true
        unloadObserver?.resume()
        unloadObserver = nil
    }

    func waitForUnload() async {
        if !unloaded { await withCheckedContinuation { unloadObserver = $0 } }
    }

    func waitForPreparation() async {
        if pending == nil { await withCheckedContinuation { preparationObserver = $0 } }
    }

    func waitForPreparation(timeout: Duration) async -> Bool {
        let deadline = ContinuousClock.now + timeout
        while pending == nil, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        return pending != nil
    }

    func finishPreparation() {
        pending?.resume()
        pending = nil
    }
}

@MainActor
final class ControlledDictationRecorder: DictationRecording {
    var onEnd: ((Bool) -> Void)?
    let level = 0.5
    var isListening = true
    var trailingQuiet: TimeInterval = 0
    let audio = URL(fileURLWithPath: "/synthetic-dictation.wav")
    var permissions = 0
    var permitted = true
    var warmUps: [Bool] = []
    var inputs: [String?] = []
    var starts = 0
    var stops = 0
    var hasAudio = false
    var startError: DictationError?
    var blockDrain = false
    private var drain: CheckedContinuation<URL, Error>?
    private var drainObserver: CheckedContinuation<Void, Never>?

    func requestPermission() async -> Bool { permissions += 1; return permitted }
    func useInput(_ uid: String?) { inputs.append(uid) }
    func warmUp(rebuild: Bool) { warmUps.append(rebuild) }
    func coolDown() {}
    func start() throws {
        starts += 1
        hasAudio = true
        if let startError { throw startError }
    }
    func stop() throws -> Task<URL, Error> {
        stops += 1
        return Task {
            if blockDrain {
                return try await withCheckedThrowingContinuation { continuation in
                    drain = continuation
                    drainObserver?.resume()
                    drainObserver = nil
                }
            }
            return audio
        }
    }
    func waitForDrain() async {
        if drain == nil { await withCheckedContinuation { drainObserver = $0 } }
    }
    func finishDrain() { drain?.resume(returning: audio); drain = nil }
    func discard() { hasAudio = false }
    func shutdown() { discard() }
}
