import Foundation

struct LocalModelFileSpec: Decodable, Equatable, Sendable {
    let name: String
    let bytes: Int64
}

struct LocalModelRepository: Decodable, Equatable, Sendable {
    let repository: String
    let revision: String
    let files: [LocalModelFileSpec]
}

struct LocalModelInfoDTO: Decodable, Sendable {
    let title: String
    let repository: String
    let revision: String
    let downloadBytes: Int64
    let loadsThroughVlm: Bool
    let minimumMemory: UInt64
    let installedMinimumMemory: UInt64
    let installedUsesLegacyQwen: Bool
    let fits: Bool
    let maskedTokens: [String]
    let stopTokens: [String]
    let isInstalled: Bool
    let remainingBytes: Int64
    let root: String
    let drafterRoot: String?
    let repositories: [LocalModelRepository]
    let verifiedRevisions: String
}

enum LocalModel: String, CaseIterable, Codable, Identifiable, Sendable {
    case gemma4Model12B = "gemma-4-12b"
    case gemma4E2B = "gemma-4-e2b"
    // Existing installations keep this storage identifier across revisions.
    case raiwTextRewriter = "raiw-text-rewriter-9b"

    static let primaryModels = allCases.filter { $0 != .raiwTextRewriter }

    struct PreparedPrompt: Decodable, Sendable {
        let prompt: String
        let head: String
        let maxTokens: Int
    }
    private struct DefaultReply: Decodable { let model: LocalModel }
    private struct TextReply: Decodable { let text: String }

    private static let staticInfoCache: [LocalModel: LocalModelInfoDTO] = {
        var map: [LocalModel: LocalModelInfoDTO] = [:]
        for model in LocalModel.allCases {
            if let dto: LocalModelInfoDTO = try? FFIBridge.callDict(
                "localModels.info",
                ["model": model.rawValue, "staticOnly": true]
            ) {
                map[model] = dto
            }
        }
        return map
    }()

    static var `default`: LocalModel { defaultModel() }

    static func defaultModel(physicalMemory: UInt64 = ProcessInfo.processInfo.physicalMemory) -> LocalModel {
        let reply: DefaultReply? = try? FFIBridge.callDict(
            "localModels.default",
            ["physicalMemory": physicalMemory]
        )
        return reply?.model ?? .gemma4E2B
    }

    func queryInfo(
        base: URL? = nil,
        physicalMemory: UInt64 = ProcessInfo.processInfo.physicalMemory
    ) -> LocalModelInfoDTO? {
        var params: [String: Any] = ["model": rawValue, "physicalMemory": physicalMemory]
        if let base { params["base"] = base.path }
        return try? FFIBridge.callDict("localModels.info", params)
    }

    private var staticInfo: LocalModelInfoDTO? { Self.staticInfoCache[self] }

    var id: String { rawValue }

    var title: String {
        switch self {
        case .gemma4Model12B: "Gemma 4 12B"
        case .gemma4E2B: "Gemma 4 E2B"
        case .raiwTextRewriter: "RAIW Factual Text Rewriter 4B"
        }
    }

    var summary: String {
        switch self {
        case .gemma4Model12B:
            String(localized: """
                The most accurate, writing styles and Rewrite included. About 7 GB to download, \
                needs 16 GB of memory.
                """)
        case .gemma4E2B:
            String(localized: """
                About three times faster, and lighter. About 3.6 GB to download. Less accurate: it can \
                translate a third language into the wrong one of your pair, and in Rewrite keep a detail \
                you corrected while speaking.
                """)
        case .raiwTextRewriter:
            downloadSummary
        }
    }

    var downloadSummary: String {
        let size = ByteCountFormatter.string(fromByteCount: downloadBytes, countStyle: .file)
        return String(localized: "Download: \(size)", comment: "The placeholder is the model download size")
    }

    var repository: String { staticInfo?.repository ?? "" }
    var revision: String { staticInfo?.revision ?? "" }
    var downloadBytes: Int64 { staticInfo?.downloadBytes ?? 0 }
    var loadsThroughVLM: Bool { staticInfo?.loadsThroughVlm ?? (self == .gemma4Model12B) }
    var minimumMemory: UInt64 { staticInfo?.minimumMemory ?? (16 << 30) }
    var maskedTokens: [String] { staticInfo?.maskedTokens ?? [] }
    var repositories: [LocalModelRepository] { staticInfo?.repositories ?? [] }
    var files: [LocalModelFileSpec] { repositories.first?.files ?? [] }
    var drafter: LocalModelRepository? { repositories.count > 1 ? repositories[1] : nil }
    var verifiedRevisions: String { staticInfo?.verifiedRevisions ?? revision }
    var stopTokens: Set<String> { Set(staticInfo?.stopTokens ?? []) }

    func fits(physicalMemory: UInt64) -> Bool {
        physicalMemory >= minimumMemory
    }

    func preparedPrompt(system: String, text: String, legacyQwen: Bool = false) -> PreparedPrompt {
        if let reply: PreparedPrompt = try? FFIBridge.callDict("localModels.prompt", [
            "model": rawValue, "system": system, "text": text, "legacyQwen": legacyQwen
        ]) {
            return reply
        }
        return PreparedPrompt(prompt: "", head: "", maxTokens: Self.maxTokens(inputCharacters: text.count))
    }

    func prompt(system: String, text: String, legacyQwen: Bool = false) -> String {
        preparedPrompt(system: system, text: text, legacyQwen: legacyQwen).prompt
    }

    func promptHead(system: String, legacyQwen: Bool = false) -> String {
        preparedPrompt(system: system, text: "", legacyQwen: legacyQwen).head
    }

    static func removingControlTokens(from text: String) -> String {
        let reply: TextReply? = try? FFIBridge.callDict("localModels.removeControlTokens", ["text": text])
        return reply?.text ?? text
    }

    static func maxTokens(inputCharacters: Int) -> Int {
        min(8192, max(256, inputCharacters * 2))
    }
}
