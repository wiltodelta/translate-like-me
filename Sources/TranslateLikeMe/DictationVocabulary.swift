import Foundation
import os
@preconcurrency import WhisperKit

struct DictationVocabulary: Sendable, Equatable {
    struct Replacement: Codable, Sendable, Equatable {
        let spoken: String
        let written: String
    }

    private struct VocabDTO: Decodable {
        let terms: [String]
        let replacements: [Replacement]
        let summary: String
        let glossaryPrompt: String
        let isEmpty: Bool
        let replaced: String?
        let whisperPromptTokens: [Int]?
    }

    static let maxWhisperTokens = 64
    static let empty = DictationVocabulary("")
    private static let cache = OSAllocatedUnfairLock<(raw: String, parsed: DictationVocabulary)>(
        initialState: ("", .empty)
    )

    let rawSource: String
    let terms: [String]
    let replacements: [Replacement]
    let summary: String
    let glossaryPrompt: String
    let isEmpty: Bool

    static func cached(for raw: String) -> DictationVocabulary {
        if raw.isEmpty { return .empty }
        if let existing = cache.withLock({ $0.raw == raw ? $0.parsed : nil }) { return existing }
        let parsed = DictationVocabulary(raw)
        cache.withLock { $0 = (raw, parsed) }
        return parsed
    }

    init(_ raw: String) {
        rawSource = raw
        if !raw.isEmpty,
           let dto: VocabDTO = try? FFIBridge.callDict("dictation.vocabulary", ["raw": raw]) {
            terms = dto.terms
            replacements = dto.replacements
            summary = dto.summary
            glossaryPrompt = dto.glossaryPrompt
            isEmpty = dto.isEmpty
        } else {
            terms = []
            replacements = []
            summary = ""
            glossaryPrompt = ""
            isEmpty = true
        }
    }

    func whisperPromptTokens(using tokenizer: (any WhisperTokenizer)?) -> [Int]? {
        guard !glossaryPrompt.isEmpty, let tokenizer else { return nil }
        let limit = tokenizer.specialTokens.specialTokenBegin
        let encoded = tokenizer.encode(text: " " + glossaryPrompt)
        let dto: VocabDTO? = try? FFIBridge.callDict("dictation.vocabulary", [
            "raw": rawSource,
            "encodedWhisperTokens": encoded,
            "specialTokenBegin": limit
        ])
        return dto?.whisperPromptTokens
    }

    func applyReplacements(to text: String) -> String {
        guard !isEmpty, !text.isEmpty else { return text }
        let dto: VocabDTO? = try? FFIBridge.callDict("dictation.vocabulary", [
            "raw": rawSource,
            "applyTo": text
        ])
        return dto?.replaced ?? text
    }
}
