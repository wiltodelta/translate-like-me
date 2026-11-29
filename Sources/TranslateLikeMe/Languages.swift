import Carbon
import Foundation

struct Language: Codable, Identifiable, Hashable {
    let code: String
    let name: String
    let displayName: String
    var id: String { code }
}

struct KeyCombo: Codable, Equatable, Hashable, Sendable {
    var keyCode: Int
    var modifiers: Int
}

struct LanguagePair: Codable, Equatable, Identifiable, Sendable {
    var id = UUID()
    var first: String
    var second: String
    var shortcut: KeyCombo?
    var style = ""

    var title: String {
        "\(Languages.displayName(for: first)) ↔ \(isComplete ? Languages.displayName(for: second) : "…")"
    }

    var isComplete: Bool { !first.isEmpty && !second.isEmpty && first.lowercased() != second.lowercased() }
    var trimmedStyle: String { style.trimmingCharacters(in: .whitespacesAndNewlines) }
}

extension LanguagePair {
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(UUID.self, forKey: .id)
        first = try container.decode(String.self, forKey: .first)
        second = try container.decode(String.self, forKey: .second)
        shortcut = try container.decodeIfPresent(KeyCombo.self, forKey: .shortcut)
        style = try container.decodeIfPresent(String.self, forKey: .style) ?? ""
    }
}

enum Languages {
    private struct CodeReply: Decodable { let code: String? }
    private struct CodesReply: Decodable { let codes: [String] }
    private struct DisplayReply: Decodable { let displayName: String }

    static let all: [Language] = (try? FFIBridge.call("languages.all")) ?? []
    private static let byCode = Dictionary(uniqueKeysWithValues: all.map { ($0.code.lowercased(), $0) })

    static let maxPairs = 3
    static let defaultShortcut = KeyCombo(keyCode: 3, modifiers: Int(cmdKey | optionKey))
    static var interfaceLocale: Locale { Locale(identifier: Bundle.main.preferredLocalizations.first ?? "en") }

    static func displayName(of code: String, in locale: Locale) -> String {
        let reply: DisplayReply? = try? FFIBridge.callDict(
            "languages.displayNameInLocale",
            ["code": code, "locale": locale.identifier]
        )
        return reply?.displayName ?? code
    }

    static func normalized(_ code: String) -> String {
        let reply: CodeReply? = try? FFIBridge.callDict("languages.normalized", ["code": code])
        return reply?.code ?? code
    }

    static func name(for code: String) -> String {
        byCode[code.lowercased()]?.name ?? code
    }

    static func displayName(for code: String) -> String {
        byCode[code.lowercased()]?.displayName ?? code
    }

    static func code(forPreferred identifier: String) -> String? {
        let reply: CodeReply? = try? FFIBridge.callDict("languages.codeForPreferred", ["identifier": identifier])
        return reply?.code
    }

    static func suggestions(preferred: [String], keyboards: [String]) -> [String] {
        let reply: CodesReply? = try? FFIBridge.callDict(
            "languages.suggestions",
            ["preferred": preferred, "keyboards": keyboards]
        )
        return reply?.codes ?? []
    }

    @MainActor
    static var systemSuggestions: [String] {
        let reply: CodesReply? = try? FFIBridge.callDict("languages.suggestions", ["system": true])
        return reply?.codes ?? []
    }

    @MainActor
    static func newPair(
        after pairs: [LanguagePair],
        suggestions: [String] = systemSuggestions
    ) -> LanguagePair {
        struct Params: Encodable {
            let after: [LanguagePair]
            let suggestions: [String]
        }
        return (try? FFIBridge.call("languages.newPair", params: Params(after: pairs, suggestions: suggestions)))
            ?? LanguagePair(first: "en", second: "", shortcut: pairs.isEmpty ? defaultShortcut : nil)
    }

    static func setting(_ pair: LanguagePair, first isFirst: Bool, to code: String) -> LanguagePair {
        struct Params: Encodable {
            let pair: LanguagePair
            let isFirst: Bool
            let code: String
        }
        return (try? FFIBridge.call("languages.setting", params: Params(pair: pair, isFirst: isFirst, code: code)))
            ?? pair
    }
}
