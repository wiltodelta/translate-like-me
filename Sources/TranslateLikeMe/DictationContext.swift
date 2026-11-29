import CTlmFFI
import Foundation
import NaturalLanguage

enum DictationContext {
    static let beforeCaretLimit = TextCaretSlices.beforeCaretLimit
    static let afterCaretLimit = TextCaretSlices.afterCaretLimit

    private struct SummaryReply: Decodable { let summary: String }
    private struct ContextReply: Decodable { let context: String }
    private struct BodyReply: Decodable { let body: String? }

    static func insertionContext(in value: String, selection: NSRange) -> DictationInsertionContext {
        TextCaretSlices.insertionContext(in: value, selection: selection)
    }

    static func characterBeforeCaret(in value: String, selection: NSRange) -> Character? {
        guard selection.length == 0 else { return nil }
        return TextCaretSlices.insertionContext(in: value, selection: selection).beforeCaret
    }

    static func surroundingText(in value: String, selection: NSRange) -> String? {
        TextCaretSlices.surroundingText(in: value, selection: selection)
    }

    static func live() async -> String {
        if AppEdition.current == .appStore {
            return summary(destination: await BridgeClient.shared.fetchDictationSnapshot())
        }
        return summary(destination: SelectionTarget.dictationSnapshot())
    }

    static func sanitized(_ text: String) -> String {
        TextCaretSlices.sanitized(text)
    }

    static func combined(
        vocabulary: DictationVocabulary = .empty,
        destination: String,
        limit: Int = 360
    ) -> String {
        let reply: ContextReply? = try? FFIBridge.callDict("dictation.context", [
            "op": "combined",
            "vocabulary": vocabulary.rawSource,
            "destination": destination,
            "limit": limit
        ])
        return reply?.context ?? ""
    }

    static func summary(destination: DictationDestinationSnapshot) -> String {
        struct Params: Encodable {
            let op = "summary"
            let destination: DictationDestinationSnapshot
        }
        let reply: SummaryReply? = try? FFIBridge.call("dictation.context", params: Params(destination: destination))
        return reply?.summary ?? ""
    }

    static func chunkContext(
        base: String,
        vocabulary: DictationVocabulary = .empty,
        previousChunks: [String]
    ) -> String {
        let reply: ContextReply? = try? FFIBridge.callDict("dictation.context", [
            "op": "chunk",
            "base": base,
            "vocabulary": vocabulary.rawSource,
            "previousChunks": previousChunks
        ])
        return reply?.context ?? ""
    }

    static func editorBody(from context: String) -> String? {
        let reply: BodyReply? = try? FFIBridge.callDict("dictation.context", [
            "op": "editorBody",
            "context": context
        ])
        return reply?.body
    }
}

enum DictationTextSpacing {
    private struct TextReply: Decodable { let text: String }

    static func joinChunks(_ chunks: [String]) -> String {
        let reply: TextReply? = try? FFIBridge.callDict("dictation.context", [
            "op": "joinChunks",
            "chunks": chunks
        ])
        return reply?.text ?? chunks.joined(separator: " ")
    }

    static func formatForInsertion(_ text: String, beforeCaret: Character?) -> String {
        DictationInsertion.format(text, context: DictationInsertionContext(beforeCaret: beforeCaret))
    }
}

enum DictationAudioGain {
    struct GainResult: Equatable, Sendable {
        let samples: [Float]
        let gain: Float
    }

    static func normalize(_ samples: [Float]) -> GainResult {
        var outPtr: UnsafeMutablePointer<Float>?
        var outLen = 0
        var outGain: Float = 1
        samples.withUnsafeBufferPointer { buf in
            tlm_audio_normalize_gain(buf.baseAddress, buf.count, &outPtr, &outLen, &outGain)
        }
        defer {
            if let outPtr { tlm_f32_free(outPtr, outLen) }
        }
        let scaled = outPtr.map { Array(UnsafeBufferPointer(start: $0, count: outLen)) } ?? []
        return GainResult(samples: scaled, gain: outGain)
    }
}

private enum EncodedOptionalLexicalTag: Encodable {
    case tag(String)
    case explicitNull

    func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .tag(let value): try container.encode(value)
        case .explicitNull: try container.encodeNil()
        }
    }
}

enum DictationInsertion {
    private struct TextReply: Decodable { let text: String }
    private struct FormatParams: Encodable {
        let op = "format"
        let text: String
        let context: DictationInsertionContext
        let vocabulary: String
        let languageIdentifiers: [String]
        let forcedLexicalTag: EncodedOptionalLexicalTag?
    }

    static func format(
        _ text: String,
        context: DictationInsertionContext,
        vocabulary: DictationVocabulary = .empty,
        languageIdentifiers: [String] = [],
        lexicalTag: ((String, NLLanguage) -> NLTag?)? = nil
    ) -> String {
        var forced: EncodedOptionalLexicalTag?
        if let lexicalTag {
            let codes = DictationLanguagePreference(identifiers: languageIdentifiers).codes
            let rec = NLLanguageRecognizer()
            if !codes.isEmpty {
                rec.languageHints = Dictionary(uniqueKeysWithValues: codes.map { (NLLanguage(rawValue: $0), 0.15) })
            }
            rec.processString(text)
            let lang = rec.dominantLanguage ?? .english
            if let resolvedTag = lexicalTag(text, lang) {
                forced = .tag(resolvedTag.rawValue)
            } else {
                forced = .explicitNull
            }
        }
        let params = FormatParams(
            text: text,
            context: context,
            vocabulary: vocabulary.rawSource,
            languageIdentifiers: languageIdentifiers,
            forcedLexicalTag: forced
        )
        let reply: TextReply? = try? FFIBridge.call("dictation.insertion", params: params)
        return reply?.text ?? text
    }
}
