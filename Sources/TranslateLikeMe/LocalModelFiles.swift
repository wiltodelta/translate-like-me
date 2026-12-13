import Foundation

struct RustLocalModelErrorDTO: Decodable, Sendable {
    let kind: String
    let model: LocalModel?
    let bytes: Int64?
    let message: String?
}

struct LocalModelFiles: Sendable {
    let base: URL?
    let availableStorage: (@Sendable (URL) throws -> Int64)?

    static let live = LocalModelFiles(base: nil)
    static let storageMargin: Int64 = 2_000_000_000

    init(base: URL? = nil, availableStorage: (@Sendable (URL) throws -> Int64)? = nil) {
        self.base = base
        self.availableStorage = availableStorage
    }

    static func verifiedRevisions(_ model: LocalModel) -> String {
        model.verifiedRevisions
    }

    private func info(for model: LocalModel) -> LocalModelInfoDTO? {
        model.queryInfo(base: base)
    }

    func root(for model: LocalModel) -> URL {
        if let path = info(for: model)?.root {
            return URL(fileURLWithPath: path)
        }
        return FileManager.default.temporaryDirectory
    }

    func drafterRoot(for model: LocalModel) -> URL? {
        info(for: model)?.drafterRoot.map { URL(fileURLWithPath: $0) }
    }

    func installedInfo(for model: LocalModel) -> LocalModelInfoDTO? {
        guard let info = info(for: model), info.isInstalled else { return nil }
        return info
    }

    func isInstalled(_ model: LocalModel) -> Bool {
        installedInfo(for: model) != nil
    }

    func remainingBytes(_ model: LocalModel) -> Int64 {
        info(for: model)?.remainingBytes ?? model.downloadBytes
    }

    func download(_ model: LocalModel, progress: @escaping @Sendable (Double) -> Void) async throws {
        struct DownloadReply: Decodable, Sendable {
            let ok: Bool?
            let localModelError: RustLocalModelErrorDTO?
        }
        var params = params(for: model)
        if let availableStorage {
            let probe = base ?? FileManager.default.temporaryDirectory
            params["availableStorageOverride"] = try availableStorage(probe)
        }
        let reply: DownloadReply = try await FFIBridge.callAsyncDict(
            "localModels.download",
            params,
            progress: progress
        )
        if let errDTO = reply.localModelError {
            throw LocalModelError.decode(from: errDTO)
        }
    }

    struct Update: Decodable, Sendable {
        let pending: Bool
        let stagedRoot: String?
        let stagedDrafter: String?
    }

    func update(for model: LocalModel) throws -> Update {
        try FFIBridge.callDict("localModels.update", params(for: model))
    }

    func activate(_ model: LocalModel) throws {
        try FFIBridge.callVoid("localModels.activate", params(for: model))
    }

    func cleanUp(_ model: LocalModel) throws {
        try FFIBridge.callVoid("localModels.cleanUp", params(for: model))
    }

    private func params(for model: LocalModel) -> [String: Any] {
        var params: [String: Any] = ["model": model.rawValue]
        if let base { params["base"] = base.path }
        return params
    }

    func remove(_ model: LocalModel) throws {
        try FFIBridge.callVoid("localModels.remove", params(for: model))
    }
}

enum LocalModelError: LocalizedError, Equatable {
    case notDownloaded(LocalModel)
    case insufficientMemory(LocalModel)
    case insufficientStorage(Int64)
    case incomplete
    case outputLimit
    case downloadFailed(String)

    var errorDescription: String? {
        switch self {
        case .downloadFailed(let message): message
        case .notDownloaded(let model):
            String(localized: "\(model.title) is not downloaded yet. Download it in Settings > Translation.",
                   comment: "The placeholder is a model name, such as TranslateGemma 12B")
        case .insufficientMemory(let model):
            String(localized: """
                \(model.title) needs a Mac with at least \(Int(model.minimumMemory >> 30)) GB of memory. \
                Choose a smaller model in Settings > Translation.
                """, comment: "The first placeholder is a model name, the second a number of gigabytes")
        case .insufficientStorage(let bytes):
            String(localized: "Free at least \(Self.gigabytes(bytes)) of disk space, then download again.",
                   comment: "The placeholder is an amount of disk space, such as 8.7 GB")
        case .outputLimit:
            String(localized: "The local model did not finish its answer. Select less text and try again.")
        case .incomplete:
            String(localized: "The download was incomplete or damaged. Download it again.")
        }
    }

    static func decode(from dto: RustLocalModelErrorDTO) -> Error {
        switch dto.kind {
        case "notDownloaded":
            LocalModelError.notDownloaded(dto.model ?? .gemma4Model12B)
        case "insufficientMemory":
            LocalModelError.insufficientMemory(dto.model ?? .gemma4Model12B)
        case "insufficientStorage":
            LocalModelError.insufficientStorage(dto.bytes ?? 0)
        case "incomplete":
            LocalModelError.incomplete
        case "outputLimit":
            LocalModelError.outputLimit
        case "cancelled":
            CancellationError()
        default:
            LocalModelError.downloadFailed(dto.message ?? "")
        }
    }

    private static func gigabytes(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }
}
