import AppKit
import Observation
import os

private let dictationLog = Logger.app("dictation")

@MainActor
@Observable
final class DictationController {
    static let shared = DictationController()
    private(set) var enabled: Bool
    private(set) var model: DictationModel
    private(set) var microphone: DictationMicrophone?
    private(set) var session = DictationSession()
    private(set) var progress: Double = 0
    private(set) var level: Double = 0
    private(set) var error: String?
    private(set) var lastCorrectableResult: DictationResult?
    var lastResult: String? { results[.dictation] }
    func previewCorrection(_ result: DictationResult) { lastCorrectableResult = result }

    @ObservationIgnored private let results: LastResults

    @ObservationIgnored private let engine: any DictationRecognizing
    @ObservationIgnored private let recorder: any DictationRecording
    @ObservationIgnored private let interaction: DictationInteraction
    @ObservationIgnored private let saveModel: (DictationModel) -> Void
    @ObservationIgnored private let saveMicrophone: (DictationMicrophone?) -> Void
    @ObservationIgnored private(set) var operation: Task<Void, Never>?
    @ObservationIgnored private var pressureSource: DispatchSourceMemoryPressure?
    @ObservationIgnored private var modelRelease: Task<Void, Never>?
    @ObservationIgnored private var modelWarmup: Task<Void, Error>?
    @ObservationIgnored private var releaseOnCompletion = false
    @ObservationIgnored private var meter: Timer?
    @ObservationIgnored private(set) var tail: Task<Void, Never>?
    @ObservationIgnored private let releaseTail: Duration
    @ObservationIgnored private let sleep: @MainActor (Duration) async throws -> Void
    @ObservationIgnored private var ownsActivity = false
    @ObservationIgnored private var prepareAfterOperation = false
    @ObservationIgnored private var canRetryCapture = false

    init(enabled: Bool, model: DictationModel = .turbo,
         engine: any DictationRecognizing, recorder: any DictationRecording,
         interaction: DictationInteraction, results: LastResults = LastResults(),
         releaseTail: Duration = .zero,
         sleep: @escaping @MainActor (Duration) async throws -> Void = { try await Task.sleep(for: $0) },
         saveModel: @escaping (DictationModel) -> Void = { Settings.dictationModel = $0 },
         microphone: DictationMicrophone? = nil,
         saveMicrophone: @escaping (DictationMicrophone?) -> Void = { Settings.dictationMicrophone = $0 }) {
        self.enabled = enabled
        self.model = model
        self.microphone = microphone
        self.saveMicrophone = saveMicrophone
        self.engine = engine
        self.recorder = recorder
        recorder.useInput(microphone?.uid)
        self.interaction = interaction
        self.results = results
        self.releaseTail = releaseTail
        self.sleep = sleep
        self.saveModel = saveModel
    }

    private convenience init() {
        self.init(enabled: Settings.dictationEnabled, model: Settings.dictationModel,
                  engine: DictationEngine(
                      waitForFiles: { await DictationModelDownloads.shared.waitUntilIdle() },
                      destinationContext: { await DictationContext.live() },
                      vocabulary: { DictationVocabulary.cached(for: Settings.dictationVocabulary) },
                      corrections: { DictationCorrections.saved }, saveTrace: DictationTrace.saveIfEnabled
                  ),
                  recorder: DictationRecorder(),
                  interaction: .live, results: .shared, releaseTail: Self.liveReleaseTail,
                  microphone: Settings.dictationMicrophone)
        let source = DispatchSource.makeMemoryPressureSource(eventMask: [.warning, .critical], queue: .main)
        source.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.releaseForMemoryPressure()
            }
        }
        pressureSource = source
        source.resume()
    }

    // Speakers often finish their last word just after letting go of the key.
    static let liveReleaseTail = Duration.seconds(1)

    var phase: DictationSession.Phase { session.phase }
    var isActive: Bool { [.starting, .recording, .recognizing, .cancelling].contains(phase) }

    func releaseForMemoryPressure() {
        releaseOnCompletion = true
        if operation == nil && !ownsActivity { releaseModelIfNeeded() }
    }

    // Removal is offered only for an unused model. A disabled controller may
    // still be finishing its asynchronous release, so drain it first.
    func unloadForModelRemoval() async {
        await modelRelease?.value
        if !enabled { await engine.unload() }
    }

    func activateUpdate(
        _ model: DictationModel, staged: DictationModelFiles.PreparedSnapshots, files: DictationModelFiles
    ) async throws {
        guard let engine = engine as? DictationEngine else { throw DictationError.notReady }
        try await engine.withVerifiedUpdate(model, staged: staged) { [self] in
            while isActive || operation != nil {
                if let operation { await operation.value } else { try await sleep(.milliseconds(250)) }
                try Task.checkCancellation()
            }
            try Task.checkCancellation()
            let previous = modelRelease
            let activation = Task {
                await previous?.value
                try await engine.commitUpdate(model, files: files)
            }
            // A new capture may start while the old runtime drains. Its
            // warmup waits here before it can access the new installation.
            modelRelease = Task { _ = await activation.result }
            try await activation.value
        }
    }

    func restore() { if enabled { prepare() } }

    // Sleep can leave the prepared input bound to a stale device.
    func systemDidWake() { if enabled { recorder.warmUp(rebuild: true) } }

    func setEnabled(_ value: Bool) {
        guard enabled != value else { return }
        enabled = value
        Settings.dictationEnabled = value
        if value {
            Settings.dictationShortcut = Settings.dictationShortcut
            if operation == nil { prepare() } else { prepareAfterOperation = true }
        } else {
            prepareAfterOperation = false
            cancel()
            recorder.coolDown()
        }
        HotKeyManager.shared.reload()
    }

    func prepare() {
        guard enabled, operation == nil else { return }
        error = nil
        progress = 0
        let id = session.begin(.preparing)
        operation = Task { [self] in
            var prepared = false
            defer { complete(id, resumeHeldShortcut: prepared) }
            guard await recorder.requestPermission() else {
                fail(String(localized: """
                    Microphone access is off. Allow Translate Like Me in System Settings > Privacy & Security > \
                    Microphone.
                    """), id: id)
                return
            }
            recorder.warmUp(rebuild: false)
            do {
                try await prepareEngine(id)
                guard session.accepts(id, in: .preparing), !Task.isCancelled else { return }
                prepared = session.transition(.ready, for: id)
                dictationLog.notice("Dictation model ready")
            } catch { handle(error, id: id) }
        }
    }

    func shortcutPressed() {
        if enabled && phase == .preparing && !TranslationActivity.shared.isBusy {
            beginActivity()
            interaction.showCapture()
            dictationLog.notice("Dictation hold waiting for model preparation")
            return
        }
        guard enabled, phase == .ready || (phase == .failed && canRetryCapture),
              operation == nil, !TranslationActivity.shared.isBusy else {
            dictationLog.notice("""
                Dictation press ignored: enabled \(self.enabled), phase \
                \(String(describing: self.phase), privacy: .public), \
                operation \(self.operation != nil), busy \(TranslationActivity.shared.isBusy)
                """)
            return
        }
        if phase == .failed { recorder.warmUp(rebuild: true) }
        dictationLog.notice("Dictation hold pressed")
        startCapture()
    }

    func shortcutReleased() {
        dictationLog.notice("Dictation hold released, phase \(String(describing: self.phase), privacy: .public)")
        guard !dismissPendingHold() else { return }
        switch session.releaseAction() {
        case .stop: finishAfterTail()
        case .ignore: break
        }
    }

    func shortcutCancelled() {
        dictationLog.notice("Dictation hold cancelled, phase \(String(describing: self.phase), privacy: .public)")
        guard !dismissPendingHold() else { return }
        if phase == .starting || phase == .recording { cancel() }
    }

    func cancelFromIndicator() {
        if !dismissPendingHold() { cancel() }
    }

    private func dismissPendingHold() -> Bool {
        guard phase == .preparing, ownsActivity else { return false }
        endCapture()
        return true
    }

    private func startCapture(indicatorVisible: Bool = false) {
        error = nil
        canRetryCapture = false
        beginActivity()
        let id = session.begin(.starting)
        do {
            // Hardware starts on the capture queue.
            try recorder.start()
            recorder.onEnd = { [weak self] success in
                guard let self, self.session.id == id else { return }
                if success {
                    self.stop()
                } else if self.phase == .starting {
                    self.fail(DictationError.microphone.localizedDescription, id: id)
                    self.endCapture()
                } else {
                    self.fail(String(localized: """
                        Recording stopped unexpectedly. Check your microphone, then try again.
                        """), id: id)
                    self.endCapture()
                }
            }
            let started = ContinuousClock.now
            // A short interval shows Listening within 10 ms of the first audio.
            meter = Timer.scheduledTimer(withTimeInterval: 0.01, repeats: true) { [weak self] _ in
                MainActor.assumeIsolated {
                    guard let self, self.session.id == id, self.phase == .starting else { return }
                    // Listening appears only once the microphone delivers sound.
                    if self.recorder.isListening {
                        self.session.transition(.recording, for: id)
                        if !indicatorVisible { self.interaction.showCapture() }
                        let elapsed = Int(started.duration(to: .now) / .milliseconds(1))
                        dictationLog.notice("Dictation first audio \(elapsed, privacy: .public) ms after press")
                        self.startModelWarmup(id)
                        self.meterLevel(id)
                    } else if started.duration(to: .now) > .seconds(10) {
                        // Bound startup including the capture worker’s retries.
                        self.fail(DictationError.microphone.localizedDescription, id: id)
                        self.endCapture()
                    }
                }
            }
        } catch {
            handle(error, id: id)
            endCapture()
        }
    }

    func stop() {
        guard phase == .recording || phase == .starting, operation == nil else { return }
        meter?.invalidate()
        meter = nil
        let id = session.id
        do {
            let drain = try recorder.stop()
            session.transition(.recognizing, for: id)
            operation = Task { [self] in
                defer { complete(id) }
                do {
                    let audio = try await drain.value
                    guard session.accepts(id, in: .recognizing), !Task.isCancelled else { return }
                    dictationLog.notice("Dictation recording drained; recognition queued")
                    try await awaitPreparedEngine(id)
                    guard session.accepts(id, in: .recognizing), !Task.isCancelled else { return }
                    dictationLog.notice("Dictation recognition started")
                    let result = try await engine.transcribeResult(audio)
                    dictationLog.notice("Dictation recognition finished, empty \(result.text.isEmpty)")
                    guard session.accepts(id, in: .recognizing), !Task.isCancelled else { return }
                    guard !result.text.isEmpty else {
                        session.transition(.ready, for: id)
                        return
                    }
                    lastCorrectableResult = result.correctable ? result : nil
                    results.record(result.text, kind: .dictation)
                    let delivered = try await interaction.deliver?(result) ?? false
                    guard session.accepts(id, in: .recognizing), !Task.isCancelled else { return }
                    if !delivered { interaction.showResult(result.text) }
                    ReviewPrompt.recordCompletedAction()
                    session.transition(.ready, for: id)
                } catch { handle(error, id: id) }
            }
        } catch {
            handle(error, id: id)
            endCapture()
        }
    }

    func shutdown() {
        cancel(restartPreparation: false)
        recorder.shutdown()
    }

    func cancel(restartPreparation: Bool = true) {
        if !restartPreparation { prepareAfterOperation = false }
        if restartPreparation && enabled && phase == .preparing { prepareAfterOperation = true }
        operation?.cancel()
        _ = session.begin(enabled && operation != nil ? .cancelling : enabled ? .ready : .disabled)
        endCapture()
        if operation == nil { releaseModelIfNeeded() }
    }
}

extension DictationController {
    private func prepareEngine(_ id: UUID, download: Bool = true) async throws {
        // An earlier cancelled warmup or pressure notification may still be
        // unwinding before this session takes or reloads a model.
        await modelRelease?.value
        modelRelease = nil
        try Task.checkCancellation()
        try await engine.prepare(model: model, download: download) { [weak self] value in
            Task { @MainActor in
                guard let self, self.session.id == id else { return }
                self.progress = value
            }
        }
        try Task.checkCancellation()
    }

    private func handle(_ failure: Error, id: UUID) {
        guard session.id == id else { return }
        if failure is CancellationError {
            session.transition(enabled ? .ready : .disabled, for: id)
        } else {
            let kind = String(describing: type(of: failure))
            let detail = String(describing: failure)
            dictationLog.error("Dictation failed (\(kind, privacy: .public)): \(detail, privacy: .public)")
            let message = switch failure {
            case DictationError.microphone, DictationError.insufficientStorage, DictationError.recognitionLimit:
                failure.localizedDescription
            case _ where phase == .preparing:
                String(localized: "Dictation couldn't be prepared. Check your connection, then choose Try Again.")
            default:
                String(localized: """
                    Speech couldn't be recognized. Try dictating again, or prepare dictation again in Settings.
                    """)
            }
            fail(message, id: id)
        }
    }

    private func fail(_ message: String, id: UUID) {
        let recordingFailed = ownsActivity && phase != .preparing
        guard session.transition(.failed, for: id) else { return }
        // A failed hold can retry on the next press; preparation failures still
        // require Settings so a hotkey never bypasses permission or asset setup.
        canRetryCapture = recordingFailed
        dictationLog.notice("Dictation entered failed state")
        error = message
        if ownsActivity { interaction.showError(message) }
    }

    private func complete(_ id: UUID, resumeHeldShortcut: Bool = false) {
        operation = nil
        if resumeHeldShortcut && ownsActivity && session.accepts(id, in: .ready) {
            dictationLog.notice("Dictation starting on held shortcut after model preparation")
            startCapture(indicatorVisible: true)
            return
        }
        endCapture()
        if prepareAfterOperation && enabled {
            prepareAfterOperation = false
            prepare()
            return
        }
        if session.id != id { _ = session.begin(enabled ? .ready : .disabled) }
        releaseModelIfNeeded()
    }

    private func beginActivity() {
        ownsActivity = true
        TranslationActivity.shared.isBusy = true
    }

    private func endCapture() {
        cancelModelWarmup()
        tail?.cancel()
        tail = nil
        meter?.invalidate()
        meter = nil
        recorder.discard()
        level = 0
        if ownsActivity { TranslationActivity.shared.isBusy = false }
        ownsActivity = false
        interaction.endCapture()
    }

    private func releaseModelIfNeeded() {
        guard !enabled || releaseOnCompletion else { return }
        releaseOnCompletion = false
        let engine = engine
        let previous = modelRelease
        modelRelease = Task {
            await previous?.value
            await engine.unload()
        }
    }

    private func startModelWarmup(_ id: UUID) {
        guard modelWarmup == nil else { return }
        modelWarmup = Task { [self] in
            try await prepareEngine(id, download: false)
        }
    }

    private func awaitPreparedEngine(_ id: UUID) async throws {
        if let warmup = modelWarmup {
            try await warmup.value
            if modelWarmup == warmup { modelWarmup = nil }
        } else {
            try await prepareEngine(id, download: false)
        }
    }

    private func cancelModelWarmup() {
        guard let warmup = modelWarmup else { return }
        modelWarmup = nil
        warmup.cancel()
        let previous = modelRelease
        modelRelease = Task {
            await previous?.value
            _ = await warmup.result
        }
    }
}

// Settings choices; both are blocked while a recording or recognition is active.
extension DictationController {
    func selectModel(_ model: DictationModel) {
        guard self.model != model, !isActive else { return }
        self.model = model
        saveModel(model)
        error = nil
        progress = 0
        if operation != nil {
            cancel(restartPreparation: false)
            prepareAfterOperation = enabled
        } else if enabled {
            prepare()
        }
    }

    // Rebuild the prepared input now rather than on the next press.
    func selectMicrophone(_ microphone: DictationMicrophone?) {
        guard self.microphone != microphone, !isActive else { return }
        self.microphone = microphone
        saveMicrophone(microphone)
        recorder.useInput(microphone?.uid)
        if enabled { recorder.warmUp(rebuild: true) }
    }
}

// The release tail; the class body holds its state.
extension DictationController {
    // Keep recording briefly after release, then stop as an immediate release would.
    // Audio that has gone quiet ends the tail early; without a quiet reading it runs in full.
    private func finishAfterTail() {
        guard releaseTail > .zero else { return stop() }
        guard tail == nil else { return }
        let id = session.id
        tail = Task { [self] in
            var waited = Duration.zero
            // Quiet duration updates in 100 ms energy windows, so waiting 200 ms ensures at
            // least one post-release window was measured; 300 ms of quiet ends a last word.
            while waited < releaseTail, waited < .milliseconds(200) || recorder.trailingQuiet < 0.3 {
                let step = min(.milliseconds(50), releaseTail - waited)
                try? await sleep(step)
                guard !Task.isCancelled, session.id == id else { return }
                waited += step
            }
            dictationLog.notice("Dictation release tail \(Int(waited / .milliseconds(1)), privacy: .public) ms")
            stop()
        }
    }

    private func meterLevel(_ id: UUID) {
        meter?.invalidate()
        meter = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.session.id == id, self.phase == .recording else { return }
                self.level = self.recorder.level
            }
        }
    }
}
