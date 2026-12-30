import AppKit
import CoreFoundation
import Foundation
import os

private let servicesLog = Logger.app("services")

// Exposes Translate and Rewrite in the macOS Services menu (NSServices) so
// sandboxed Mac App Store installs can replace selected text in place even
// without Translate Like Me Bridge.
@MainActor
final class SystemServicesProvider: NSObject {
    static let shared = SystemServicesProvider()

    @objc func translateSelectionService(_ pasteboard: NSPasteboard,
                                         userData: String,
                                         error: AutoreleasingUnsafeMutablePointer<NSString?>) {
        guard let pair = Settings.languagePairs.first(where: \.isComplete) else {
            let message = String(localized: "Choose two different languages for this pair in Settings first.")
            error.pointee = message as NSString
            PopupController.shared.showError(message, settings: .general)
            return
        }
        performService(on: pasteboard, kind: .translation, error: error) { text in
            try await Translator.translate(text, pair: pair) { ActivityIndicator.translation.showPolishing() }
        }
    }

    @objc func rewriteSelectionService(_ pasteboard: NSPasteboard,
                                       userData: String,
                                       error: AutoreleasingUnsafeMutablePointer<NSString?>) {
        guard let preset = Settings.rewritePresets.first else {
            let message = String(localized: "Add a Rewrite preset in Settings first.")
            error.pointee = message as NSString
            PopupController.shared.showError(message, settings: .rewrite)
            return
        }
        performService(on: pasteboard, kind: .message, error: error) { text in
            try await Translator.rewrite(text, preset: preset) { ActivityIndicator.translation.showPolishing() }
        }
    }

    @objc func rememberDictationCorrectionService(
        _ pasteboard: NSPasteboard,
        userData: String,
        error: AutoreleasingUnsafeMutablePointer<NSString?>
    ) {
        let dictation = DictationController.shared
        guard !dictation.isActive, let result = dictation.lastCorrectableResult else {
            error.pointee = String(localized: "Dictate a short phrase first.") as NSString
            return
        }
        guard let written = DictationCorrections.selectedCorrection(pasteboard.string(forType: .string), for: result)
        else {
            error.pointee = String(localized: "Select the corrected phrase and try again.") as NSString
            return
        }
        PopupController.shared.showDictationCorrection(result, written: written)
    }

    func performService(on pasteboard: NSPasteboard,
                        kind: PopupController.ResultKind,
                        error: AutoreleasingUnsafeMutablePointer<NSString?>?,
                        timeout: TimeInterval = 120,
                        present: @MainActor (Error) -> Void = SystemServicesProvider.present,
                        transform: @escaping SelectionTransform) {
        guard let input = pasteboard.string(forType: .string),
              !input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return
        }
        guard !TranslationActivity.shared.isBusy else { return }
        TranslationActivity.shared.isBusy = true
        var outcome: Result<String, Error>?
        let runLoop = CFRunLoopGetCurrent()
        let task = Task {
            do {
                let output = try await transform(input)
                LastResults.shared.record(output, kind: kind)
                ReviewPrompt.recordCompletedAction()
                outcome = .success(output)
            } catch {
                outcome = .failure(error)
            }
            CFRunLoopStop(runLoop)
        }
        ActivityIndicator.translation.show(kind: kind) {
            task.cancel()
            CFRunLoopStop(runLoop)
        }
        // Below the services' NSTimeout (build.sh), after which macOS stops waiting.
        let deadline = Date().addingTimeInterval(timeout)
        while outcome == nil && !task.isCancelled {
            let remaining = deadline.timeIntervalSinceNow
            if remaining <= 0 { break }
            _ = CFRunLoopRunInMode(.defaultMode, min(remaining, 0.5), true)
        }
        ActivityIndicator.translation.hide()
        TranslationActivity.shared.isBusy = false
        if outcome == nil, !task.isCancelled {
            task.cancel()
            outcome = .failure(TranslatorError.timedOut)
        }
        switch outcome {
        case .success(let output):
            pasteboard.clearContents()
            pasteboard.setString(output, forType: .string)
            servicesLog.notice("NSServices completed \(String(describing: kind), privacy: .public)")
        case .failure(let failure):
            guard !(failure is CancellationError) else { return }
            error?.pointee = failure.localizedDescription as NSString
            present(failure)
        case nil:
            break
        }
    }

    private static func present(_ failure: Error) {
        if let limit = failure as? LimitReachedError {
            PopupController.shared.showLimitReached(limit.message)
        } else {
            PopupController.shared.showError(failure.localizedDescription,
                                             settings: TranslationController.settingsPane(for: failure))
        }
    }
}
