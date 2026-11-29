import Foundation

struct DictationLanguagePreference: Sendable {
    static let logWeight = log(Float(4))
    static let shortWhisperLogWeight = log(Float(20))
    static let shortQwenLogWeight = log(Float(64))
    static let shortSpeechSamples = 18_432

    private struct IdsReply: Decodable { let identifiers: [String] }
    private struct PrefReply: Decodable {
        let codes: [String]
        let resolvedCodes: [String]?
        let resolvedNames: [String]?
    }

    @MainActor
    static var configuredIdentifiers: [String] {
        let reply: IdsReply? = try? FFIBridge.call("dictation.configuredLanguages")
        return reply?.identifiers ?? []
    }

    static func resolveConfiguredIdentifiers() async -> [String] {
        await MainActor.run { configuredIdentifiers }
    }

    static func identifiers(
        in pairs: [LanguagePair],
        fallbackSuggestions: @autoclosure () -> [String] = []
    ) -> [String] {
        struct Params: Encodable {
            let pairs: [LanguagePair]
            let fallback: [String]
        }
        let fallback = pairs.allSatisfy { $0.first.isEmpty && $0.second.isEmpty } ? fallbackSuggestions() : []
        let reply: IdsReply? = try? FFIBridge.call(
            "dictation.identifiersForPairs",
            params: Params(pairs: pairs, fallback: fallback)
        )
        return reply?.identifiers ?? []
    }

    let rawIdentifiers: [String]
    let codes: Set<String>

    init(identifiers: [String]) {
        rawIdentifiers = identifiers
        let reply: PrefReply? = try? FFIBridge.callDict("dictation.languagePref", ["identifiers": identifiers])
        codes = Set(reply?.codes ?? [])
    }

    func resolvedCodes(supported: Set<String>) -> Set<String> {
        let reply: PrefReply? = try? FFIBridge.callDict("dictation.languagePref", [
            "identifiers": rawIdentifiers,
            "supportedCodes": Array(supported)
        ])
        return Set(reply?.resolvedCodes ?? [])
    }

    func resolvedNames(supported: [String]) -> Set<String> {
        let reply: PrefReply? = try? FFIBridge.callDict("dictation.languagePref", [
            "identifiers": rawIdentifiers,
            "supportedNames": supported
        ])
        return Set(reply?.resolvedNames ?? [])
    }
}

struct DictationLanguagePrefix: Codable, Sendable {
    private struct StepReply: Decodable {
        let nextTokens: [Int]
        let noSpeechToken: Int?
    }

    enum CodingKeys: String, CodingKey {
        case start, preferred, noSpeech, logWeight
    }

    let start: [Int]
    let preferred: [[Int]]
    let noSpeech: [Int]
    let logWeight: Float
    let noSpeechBoost: Float
    let reach: Int

    init(
        start: [Int],
        preferred: [[Int]],
        noSpeech: [Int] = [],
        logWeight: Float = DictationLanguagePreference.logWeight
    ) {
        self.start = start
        self.preferred = preferred
        self.noSpeech = noSpeech
        self.logWeight = logWeight
        let boost = (!preferred.isEmpty && !noSpeech.isEmpty && logWeight > DictationLanguagePreference.logWeight)
            ? (logWeight - DictationLanguagePreference.logWeight)
            : 0
        self.noSpeechBoost = boost
        let prefReach = preferred.map(\.count).max() ?? 0
        self.reach = boost > 0 ? max(prefReach, noSpeech.count) : prefReach
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            start: try container.decode([Int].self, forKey: .start),
            preferred: try container.decode([[Int]].self, forKey: .preferred),
            noSpeech: try container.decode([Int].self, forKey: .noSpeech),
            logWeight: try container.decode(Float.self, forKey: .logWeight)
        )
    }

    func step(after generated: [Int]) -> (nextTokens: Set<Int>, noSpeechToken: Int?) {
        guard generated.count < reach else { return ([], nil) }
        struct Params: Encodable {
            let prefix: DictationLanguagePrefix
            let generated: [Int]
        }
        guard let reply: StepReply = try? FFIBridge.call(
            "dictation.languagePrefixStep",
            params: Params(prefix: self, generated: generated)
        ) else {
            return ([], nil)
        }
        return (Set(reply.nextTokens), reply.noSpeechToken)
    }

    func nextTokens(after generated: [Int]) -> Set<Int> {
        step(after: generated).nextTokens
    }

    func noSpeechToken(after generated: [Int]) -> Int? {
        step(after: generated).noSpeechToken
    }
}
