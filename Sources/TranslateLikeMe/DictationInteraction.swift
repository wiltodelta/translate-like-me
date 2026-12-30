@MainActor
struct DictationInteraction {
    var endCapture: () -> Void
    var showError: (String) -> Void
    var showResult: (String) -> Void
    var showCapture: () -> Void = {}
    // Returns whether the text reached the focused app; nil never pastes (tests).
    // Main actor: the Paste key lookup reads Text Input Sources, which trap elsewhere.
    var deliver: (@MainActor (DictationResult) async throws -> Bool)?

    static let live = DictationInteraction(endCapture: { DictationIndicator.shared.hide() },
       showError: { PopupController.shared.showError($0) },
       showResult: { PopupController.shared.showResult($0, kind: .dictation) },
       showCapture: {
           DictationEditMonitor.shared.stop()
           PopupController.shared.dismissAutomaticCorrection()
           DictationIndicator.shared.show()
       },
       deliver: { try await deliverAndObserve($0) })

    static func deliverAndObserve(_ result: DictationResult) async throws -> Bool {
        let monitor = DictationEditMonitor.shared
        let destination = result.correctable && AppEdition.current == .direct ? monitor.destination() : nil
        let delivered = try await deliverAtFocus(result.text)
        if delivered, !Task.isCancelled, let destination {
            monitor.observe(destination, result: result)
        }
        return delivered
    }

    private static func deliverAtFocus(_ text: String) async throws -> Bool {
        let vocabulary = DictationVocabulary.cached(for: Settings.dictationVocabulary)
        let languages = DictationLanguagePreference.configuredIdentifiers
        if AppEdition.current == .appStore {
            return try await BridgeClient.shared.deliverDictation(text, vocabulary: vocabulary,
                                                                  languageIdentifiers: languages)
        }
        struct DeliverReply: Decodable, Sendable {
            let delivered: Bool?
            let cancelled: Bool?
        }
        let pasteKey = KeyboardLayout.pasteKey
        let reply: DeliverReply = try await FFIBridge.callAsyncDict("paste.deliverDictationLive", [
            "text": text,
            "pasteKey": Int(pasteKey),
            "vocabulary": Settings.dictationVocabulary,
            "languageIdentifiers": languages
        ])
        if reply.cancelled == true { throw CancellationError() }
        return reply.delivered == true
    }
}

extension DictationController {
    // Only work in progress stops: cancelling a failed preparation would report it ready.
    func systemWillSleep() {
        if isActive || phase == .preparing { cancel() }
    }
}
