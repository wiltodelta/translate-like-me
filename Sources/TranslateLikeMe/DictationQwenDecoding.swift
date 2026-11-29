import CTlmFFI
import Foundation

private final class QwenStepTrampolineBox {
    let next: (Int?) throws -> Int
    var capturedError: Error?

    init(_ next: @escaping (Int?) throws -> Int) {
        self.next = next
    }
}

private let qwenStepTrampoline: TlmQwenStepFn = { rawCtx, hasPrev, prevTok, outCancelled, outFailed in
    let box = Unmanaged<QwenStepTrampolineBox>.fromOpaque(UnsafeMutableRawPointer(bitPattern: rawCtx)!)
        .takeUnretainedValue()
    if Task.isCancelled {
        outCancelled?.pointee = true
        return 0
    }
    do {
        let tok = try box.next(hasPrev ? Int(prevTok) : nil)
        return Int32(tok)
    } catch is CancellationError {
        outCancelled?.pointee = true
        return 0
    } catch {
        box.capturedError = error
        outFailed?.pointee = true
        return 0
    }
}

enum DictationQwenDecoding {
    enum Failure: Error, Equatable { case tokenLimit(Int), repetition(Int) }
    enum HeaderOutcome: Equatable {
        case language(String)
        case noSpeech
        case fallback
    }

    struct ShortCandidate: Codable, Equatable, Sendable {
        let language: String
        let text: String
        let confidence: Float
    }

    private struct OutcomeDTO: Decodable {
        let kind: String
        let language: String?
    }
    private struct HeaderReply: Decodable {
        let transcript: String
        let outcome: OutcomeDTO
    }
    private struct ShortReply: Decodable {
        let needsRescore: Bool?
        let selected: ShortCandidate?
    }
    private struct VariantsReply: Decodable { let variants: [String] }
    private struct CognatesReply: Decodable { let areCognates: Bool }
    private struct AlphaReply: Decodable { let hasAlphanumeric: Bool }

    static let rescoreMarginLimit: Float = 8.0

    static func decode(
        endTokens: Set<Int>,
        maximumTokens: Int = 1024,
        next: (Int?) throws -> Int
    ) throws -> [Int] {
        return try withoutActuallyEscaping(next) { escapingNext in
            let box = QwenStepTrampolineBox(escapingNext)
            return try withExtendedLifetime(box) {
                let ctx = UInt(bitPattern: Unmanaged.passUnretained(box).toOpaque())
                let endArr = endTokens.map(Int32.init)
                var outTokens: UnsafeMutablePointer<Int32>?
                var outLen = 0
                var limitCount = 0
                let status = endArr.withUnsafeBufferPointer { buf in
                    tlm_qwen_greedy_decode(
                        buf.baseAddress, buf.count, maximumTokens, ctx,
                        qwenStepTrampoline, &outTokens, &outLen, &limitCount
                    )
                }
                defer {
                    if let outTokens { tlm_i32_free(outTokens, outLen) }
                }
                switch status {
                case 0:
                    guard let outTokens, outLen > 0 else { return [] }
                    return Array(UnsafeBufferPointer(start: outTokens, count: outLen)).map(Int.init)
                case 1:
                    throw Failure.tokenLimit(limitCount)
                case 2:
                    throw Failure.repetition(limitCount)
                case 3:
                    throw CancellationError()
                default:
                    throw box.capturedError ?? DictationError.notReady
                }
            }
        }
    }

    static func transcript(_ source: String) -> String {
        let reply: HeaderReply? = try? FFIBridge.callDict("dictation.qwen", [
            "op": "headerAndTranscript",
            "source": source
        ])
        return reply?.transcript ?? source.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func headerOutcome(_ source: String, supported: [String]) -> HeaderOutcome {
        guard let reply: HeaderReply = try? FFIBridge.callDict("dictation.qwen", [
            "op": "headerAndTranscript",
            "source": source,
            "supported": supported
        ]) else { return .fallback }
        switch reply.outcome.kind {
        case "language":
            return reply.outcome.language.map(HeaderOutcome.language) ?? .fallback
        case "noSpeech":
            return .noSpeech
        default:
            return .fallback
        }
    }

    static func needsChallengerRescore(primary: ShortCandidate) -> Bool {
        struct Params: Encodable {
            let op = "shortCandidate"
            let primary: ShortCandidate
        }
        let reply: ShortReply? = try? FFIBridge.call("dictation.qwen", params: Params(primary: primary))
        return reply?.needsRescore ?? true
    }

    static func selectShortCandidate(
        primary: ShortCandidate,
        challenger: ShortCandidate,
        context: String = ""
    ) -> ShortCandidate {
        struct Params: Encodable {
            let op = "shortCandidate"
            let primary: ShortCandidate
            let challenger: ShortCandidate
            let context: String
        }
        let reply: ShortReply? = try? FFIBridge.call(
            "dictation.qwen",
            params: Params(primary: primary, challenger: challenger, context: context)
        )
        return reply?.selected ?? primary
    }

    static func caseVariantStartTokens(
        for text: String,
        language: String = "",
        greedyFirstToken: Int,
        encode: (String) -> [Int]
    ) -> Set<Int> {
        let reply: VariantsReply? = try? FFIBridge.callDict("dictation.qwen", [
            "op": "caseVariants",
            "text": text,
            "language": language
        ])
        var ids: Set<Int> = [greedyFirstToken]
        for variant in reply?.variants ?? [] {
            if let token = encode(variant).first { ids.insert(token) }
        }
        return ids
    }

    static func arePhoneticCognates(_ lhs: String, _ rhs: String) -> Bool {
        let reply: CognatesReply? = try? FFIBridge.callDict("dictation.qwen", [
            "op": "cognates", "lhs": lhs, "rhs": rhs
        ])
        return reply?.areCognates ?? false
    }

    static func hasAlphanumeric(_ text: String) -> Bool {
        let reply: AlphaReply? = try? FFIBridge.callDict("dictation.qwen", [
            "op": "hasAlphanumeric", "text": text
        ])
        return reply?.hasAlphanumeric ?? false
    }
}
