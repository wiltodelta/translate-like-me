import Foundation

struct HarnessChoice: Codable, Equatable, Sendable {
    var model: String?
    var effort: String?
}

struct HarnessEffort: Codable, Equatable, Sendable {
    let id: String
    let name: String
}

struct HarnessModel: Codable, Equatable, Sendable {
    let id: String
    let name: String
    var efforts: [HarnessEffort]?
    var alias: String?
}

struct HarnessCatalog: Codable, Equatable, Sendable {
    var models: [HarnessModel] = []
    var defaultModel: String?

    func model(_ id: String?) -> HarnessModel? {
        guard let id else { return nil }
        let alias = id.lowercased()
        return models.first { $0.id == id } ?? models.first { $0.alias == alias }
    }

    func efforts(for model: String?) -> [HarnessEffort]? {
        self.model(model)?.efforts
    }
}

enum HarnessModels {
    private struct ParseReply: Decodable { let catalog: HarnessCatalog? }
    private struct GrokModelReply: Decodable { let model: String? }

    static var claudeAliases: HarnessCatalog {
        (try? FFIBridge.callDict("harness.catalog", ["claudeAliasesOnly": true])) ?? HarnessCatalog()
    }

    static func catalog(for provider: Provider) -> HarnessCatalog {
        (try? FFIBridge.callDict("harness.catalog", ["provider": provider.rawValue])) ?? HarnessCatalog()
    }

    static func parseClaude(_ data: Data) -> HarnessCatalog? {
        guard let text = String(data: data, encoding: .utf8) else { return nil }
        let reply: ParseReply? = try? FFIBridge.callDict(
            "harness.parseCatalog",
            ["format": "claude", "payload": text]
        )
        return reply?.catalog
    }

    static func parseCodex(_ data: Data) -> HarnessCatalog {
        guard let text = String(data: data, encoding: .utf8) else { return HarnessCatalog() }
        let reply: ParseReply? = try? FFIBridge.callDict(
            "harness.parseCatalog",
            ["format": "codex", "payload": text]
        )
        return reply?.catalog ?? HarnessCatalog()
    }

    static func parseGrok(_ data: Data) -> HarnessCatalog {
        guard let text = String(data: data, encoding: .utf8) else { return HarnessCatalog() }
        let reply: ParseReply? = try? FFIBridge.callDict(
            "harness.parseCatalog",
            ["format": "grok", "payload": text]
        )
        return reply?.catalog ?? HarnessCatalog()
    }

    static func parseAntigravity(_ text: String) -> HarnessCatalog {
        let reply: ParseReply? = try? FFIBridge.callDict(
            "harness.parseCatalog",
            ["format": "antigravity", "payload": text]
        )
        return reply?.catalog ?? HarnessCatalog()
    }

    static func grokDefaultModel(in output: String) -> String? {
        let reply: GrokModelReply? = try? FFIBridge.callDict("harness.grokDefaultModel", ["output": output])
        return reply?.model
    }
}

enum HarnessDefaults {
    static func configured(for provider: Provider) -> HarnessChoice {
        (try? FFIBridge.callDict("harness.defaults", ["provider": provider.rawValue])) ?? HarnessChoice()
    }

    static func parseClaudeSettings(_ data: Data) -> HarnessChoice {
        guard let text = String(data: data, encoding: .utf8) else { return HarnessChoice() }
        return (try? FFIBridge.callDict("harness.defaults", ["claudeSettings": text])) ?? HarnessChoice()
    }

    static func parseCodexConfig(_ text: String) -> HarnessChoice {
        (try? FFIBridge.callDict("harness.defaults", ["codexToml": text])) ?? HarnessChoice()
    }
}

struct HarnessResolution: Codable, Equatable, Sendable {
    enum Source: String, Codable, Equatable, Sendable {
        case application
        case configuration
        case catalog
        case cli
    }

    var choice: HarnessChoice
    var model: String?
    var modelSource: Source
    var effortSource: Source
    var efforts: [HarnessEffort]?
    var rejectedEffort: String?

    static func current(for provider: Provider) -> Self {
        (try? FFIBridge.callDict("harness.resolve", ["currentForProvider": provider.rawValue]))
            ?? Self(choice: .init(), model: nil, modelSource: .cli, effortSource: .cli)
    }

    static func resolve(
        picked: HarnessChoice,
        configured: HarnessChoice,
        catalog: HarnessCatalog,
        requiresModelForEffort: Bool = false
    ) -> Self {
        struct Params: Encodable {
            let picked: HarnessChoice
            let configured: HarnessChoice
            let catalog: HarnessCatalog
            let requiresModelForEffort: Bool
        }
        return (try? FFIBridge.call(
            "harness.resolve",
            params: Params(
                picked: picked,
                configured: configured,
                catalog: catalog,
                requiresModelForEffort: requiresModelForEffort
            )
        )) ?? Self(choice: .init(), model: nil, modelSource: .cli, effortSource: .cli)
    }
}
