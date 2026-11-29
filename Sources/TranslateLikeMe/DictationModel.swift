import Foundation

struct DictationTokenizerInfo: Decodable, Equatable, Sendable {
    let repository: String
    let revision: String
}

struct DictationModelInfoDTO: Decodable, Sendable {
    let title: String
    let repository: String
    let revision: String
    let variant: String
    let requiredFiles: [String]
    let isDownloaded: Bool
    let root: String
    let folder: String
    let tokenizerRoot: String?
    let tokenizer: DictationTokenizerInfo?
    let detectorRoot: String
    let detectorModel: String
    let detectorRepository: String
    let detectorRevision: String
    let fluidSpeechCodes: [String]
    let qwenLanguages: [String]
}

enum DictationModel: String, CaseIterable, Codable, Identifiable, Sendable {
    case fluidSpeechPro = "fluid-speech-pro"
    case turbo
    case qwen3ASR

    var id: String { rawValue }

    var title: String {
        switch self {
        case .fluidSpeechPro: "Fluid Speech Pro (8-bit)"
        case .turbo: "Whisper large-v3-turbo"
        case .qwen3ASR: "Qwen3-ASR 1.7B (8-bit)"
        }
    }

    var summary: String {
        switch self {
        case .fluidSpeechPro:
            String(localized: "Fast dictation in 25 European languages. About 751 MB to download.")
        case .turbo:
            String(localized: "For everyday dictation. About 627 MB to download.")
        case .qwen3ASR:
            String(localized: "Supports 30 languages. About 2.5 GB to download.")
        }
    }

    var variant: String {
        switch self {
        case .fluidSpeechPro, .qwen3ASR: ""
        case .turbo: "openai_whisper-large-v3-v20240930_626MB"
        }
    }

    private static let staticInfoCache: [DictationModel: DictationModelInfoDTO] = {
        var map: [DictationModel: DictationModelInfoDTO] = [:]
        for model in DictationModel.allCases {
            if let dto: DictationModelInfoDTO = try? FFIBridge.callDict(
                "dictationModels.info",
                ["model": model.rawValue, "staticOnly": true]
            ) {
                map[model] = dto
            }
        }
        return map
    }()

    var staticInfo: DictationModelInfoDTO? { Self.staticInfoCache[self] }

    func queryInfo(base: URL? = nil) -> DictationModelInfoDTO? {
        var params: [String: Any] = ["model": rawValue]
        if let base { params["base"] = base.path }
        return try? FFIBridge.callDict("dictationModels.info", params)
    }

    var tokenizer: DictationTokenizerInfo? { staticInfo?.tokenizer }
    static let fluidSpeechCodes: Set<String> = Set(Self.fluidSpeechPro.staticInfo?.fluidSpeechCodes ?? [])
    static let qwenLanguages: [String] = Self.qwen3ASR.staticInfo?.qwenLanguages ?? []

    func unsupported(_ identifiers: [String]) -> [String] {
        struct Reply: Decodable { let unsupported: [String] }
        let reply: Reply? = try? FFIBridge.callDict("dictationModels.unsupported", [
            "model": rawValue,
            "identifiers": identifiers
        ])
        return reply?.unsupported ?? []
    }

    static func covering(_ identifiers: [String], preferring preferred: DictationModel) -> DictationModel {
        struct Reply: Decodable { let model: DictationModel }
        let reply: Reply? = try? FFIBridge.callDict("dictationModels.covering", [
            "preferring": preferred.rawValue,
            "identifiers": identifiers
        ])
        return reply?.model ?? preferred
    }
}
