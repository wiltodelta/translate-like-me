import Foundation

struct RewritePreset: Codable, Equatable, Identifiable, Sendable {
    var id = UUID()
    var name: String
    var shortcut: KeyCombo?
    var style = ""

    var title: String {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? String(localized: "Untitled Preset") : trimmed
    }

    var trimmedStyle: String { style.trimmingCharacters(in: .whitespacesAndNewlines) }
}

extension RewritePreset {
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(UUID.self, forKey: .id)
        name = try container.decode(String.self, forKey: .name)
        shortcut = try container.decodeIfPresent(KeyCombo.self, forKey: .shortcut)
        style = try container.decodeIfPresent(String.self, forKey: .style) ?? ""
    }
}

enum Rewrite {
    static let maxPresets = 3

    static func newPreset(after presets: [RewritePreset]) -> RewritePreset {
        let names = Set(presets.map(\.title))
        let name = { (number: Int) in String(localized: "Preset \(number)", comment: "A new preset's name") }
        let number = (1...).first { !names.contains(name($0)) } ?? 1
        return RewritePreset(name: name(number), shortcut: nil)
    }

    static func systemPrompt(preset: RewritePreset) -> String {
        struct Params: Encodable { let preset: RewritePreset }
        struct Reply: Decodable { let prompt: String }
        return (try? FFIBridge.call("rewrite.systemPrompt", params: Params(preset: preset)) as Reply)?.prompt ?? ""
    }
}
