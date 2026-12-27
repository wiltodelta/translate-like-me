import AppKit
import CTlmFFI
import os

private let log = Logger.app("translation")

@MainActor
final class TranslationActivity {
    static let shared = TranslationActivity()
    private init() {}
    var isBusy = false {
        didSet {
            guard oldValue != isBusy else { return }
            NotificationCenter.default.post(name: .translationActivityChanged, object: nil)
        }
    }
}

typealias SelectionTransform = @Sendable (String) async throws -> String

@MainActor
struct TranslationInteraction {
    var showProgress: (PopupController.ResultKind, @escaping () -> Void) -> Void
    var hideProgress: () -> Void
    var showError: (String, SettingsPane?) -> Void
    var showEmptyClipboard: () -> Void
    var showLimit: (String) -> Void
    var showResult: (String, PopupController.ResultKind) -> Void
    var run: @MainActor (PopupController.ResultKind, SelectionTransform) async throws -> SelectionOutcome
    var showPolishing: PolishingStarted?

    static let live = TranslationInteraction(
        showProgress: { ActivityIndicator.translation.show(kind: $0, cancel: $1) },
        hideProgress: { ActivityIndicator.translation.hide() },
        showError: { PopupController.shared.showError($0, settings: $1) },
        showEmptyClipboard: { PopupController.shared.showEmptyClipboardHelp() },
        showLimit: { PopupController.shared.showLimitReached($0) },
        showResult: { PopupController.shared.showResult($0, kind: $1) },
        run: { try await runSelection(kind: $0, transform: $1) },
        showPolishing: { ActivityIndicator.translation.showPolishing() }
    )

    private static func runSelection(
        kind: PopupController.ResultKind,
        transform: SelectionTransform
    ) async throws -> SelectionOutcome {
        if AppEdition.current == .appStore {
            return try await BridgeClient.shared.runSelection(
                recordResult: { await LastResults.shared.record($0, kind: kind) },
                transform: transform
            )
        }
        let (copyKey, pasteKey) = KeyboardLayout.copyAndPasteKeys
        let started: (sessionAddr: UInt, text: String)? = await Task.detached(priority: .userInitiated) {
            var pid: Int32 = 0
            var textPtr: UnsafeMutablePointer<CChar>?
            guard let session = tlm_selection_begin(copyKey, pasteKey, &pid, &textPtr) else {
                if let textPtr { tlm_string_free(textPtr) }
                return nil
            }
            defer { if let textPtr { tlm_string_free(textPtr) } }
            let text = textPtr.map { String(cString: $0) } ?? ""
            return (UInt(bitPattern: session), text)
        }.value
        guard let started else { return .noSelection }
        let pendingSession = OSAllocatedUnfairLock<UInt?>(initialState: started.sessionAddr)
        let takeSession: @Sendable () -> UInt? = {
            pendingSession.withLock { addr in
                defer { addr = nil }
                return addr
            }
        }
        do {
            try Task.checkCancellation()
            let result = try await transform(started.text)
            try Task.checkCancellation()
            LastResults.shared.record(result, kind: kind)
            let reply = try await FFIBridge.runCancellableCompletion { ctx, doneCb in
                guard let sessionAddr = takeSession() else { return 0 }
                return result.withCString { cRep in
                    tlm_selection_finish_async(UnsafeMutableRawPointer(bitPattern: sessionAddr), cRep, ctx, doneCb)
                }
            }
            if reply["cancelled"] as? Bool == true { throw CancellationError() }
            return (reply["delivered"] as? Bool == true) ? .pasted : .result(result)
        } catch {
            if let sessionAddr = takeSession() {
                tlm_selection_abort(UnsafeMutableRawPointer(bitPattern: sessionAddr))
            }
            throw error
        }
    }
}

@MainActor
final class TranslationController {
    static let shared = TranslationController()

    private let interaction: TranslationInteraction
    private(set) var operation: Task<Void, Never>?

    init(interaction: TranslationInteraction = .live) { self.interaction = interaction }

    func cancel() { operation?.cancel() }

    func run(pair: LanguagePair) {
        guard pair.isComplete else {
            interaction.showError(
                String(localized: "Choose two different languages for this pair in Settings first."), .general
            )
            return
        }
        let subject = "\(Languages.name(for: pair.first)) ↔ \(Languages.name(for: pair.second))"
        perform("Translate", subject: subject, kind: .translation) { [showPolishing = interaction.showPolishing] in
            try await Translator.translate($0, pair: pair, onPolishing: showPolishing)
        }
    }

    func rewrite(preset: RewritePreset) {
        let showPolishing = interaction.showPolishing
        perform("Rewrite", subject: "preset \(preset.title)", kind: .message) {
            try await Translator.rewrite($0, preset: preset, onPolishing: showPolishing)
        }
    }

    // The pane where the user can fix a failed engine; other failures have none.
    static func settingsPane(for error: Error) -> SettingsPane? {
        switch error {
        case TranslatorError.binaryNotFound, TranslatorError.notSignedIn,
             LocalModelError.notDownloaded, LocalModelError.insufficientMemory: .translation
        default: nil
        }
    }

    private func perform(
        _ action: String,
        subject: String,
        kind: PopupController.ResultKind,
        transform: @escaping @Sendable (String) async throws -> String
    ) {
        guard !TranslationActivity.shared.isBusy else {
            log.notice("\(action, privacy: .public) ignored: a run is already in progress")
            return
        }
        TranslationActivity.shared.isBusy = true
        interaction.showProgress(kind) { [weak self] in self?.cancel() }
        operation = Task {
            defer {
                interaction.hideProgress()
                TranslationActivity.shared.isBusy = false
                operation = nil
            }
            log.notice("\(action, privacy: .public) started, \(subject, privacy: .public)")
            do {
                try Task.checkCancellation()
                let outcome = try await interaction.run(kind, transform)
                try Task.checkCancellation()
                switch outcome {
                case .noSelection:
                    interaction.showError(
                        String(localized: "No text selected. Select some text first, then try again."), nil
                    )
                case .emptyClipboard:
                    interaction.showEmptyClipboard()
                case .pasted:
                    log.info("\(action, privacy: .public) done, selection replaced")
                    ReviewPrompt.recordCompletedAction()
                case .result(let result):
                    log.info("\(action, privacy: .public) done, result shown without automatic insertion")
                    ReviewPrompt.recordCompletedAction()
                    interaction.showResult(result, kind)
                }
            } catch where Task.isCancelled || error is CancellationError {
                log.info("\(action, privacy: .public) cancelled")
            } catch {
                let kindName = String(describing: type(of: error))
                let detail = error.localizedDescription
                log.error("""
                    \(action, privacy: .public) failed (\(kindName, privacy: .public)): \(detail, privacy: .private)
                    """)
                if let limit = error as? LimitReachedError {
                    interaction.showLimit(limit.message)
                } else {
                    interaction.showError(error.localizedDescription, Self.settingsPane(for: error))
                }
            }
        }
    }
}
