import Foundation
import Observation
import os

@MainActor
@Observable
final class DictationModelDownloads {
    static let shared = DictationModelDownloads()
    private(set) var states: [DictationModel: ModelDownloadState] = [:]
    @ObservationIgnored private var task: (model: DictationModel, run: Task<Void, Never>)?
    @ObservationIgnored private let files: DictationModelFiles

    init(files: DictationModelFiles = .live) { self.files = files }

    var isBusy: Bool { task != nil }
    func state(of model: DictationModel) -> ModelDownloadState { states[model] ?? .notDownloaded }

    func refresh() {
        for model in DictationModel.allCases where task?.model != model {
            states[model] = files.isDownloaded(model) ? .ready : .notDownloaded
        }
    }

    func waitUntilIdle() async { await task?.run.value }
    func cancel() { task?.run.cancel() }

    func download(_ model: DictationModel, controller: DictationController) {
        guard !isBusy, controller.operation == nil, !controller.isActive, controller.phase != .preparing else { return }
        states[model] = .downloading(0)
        let files = files
        let run = Task {
            defer { task = nil }
            do {
                try await files.download(model) { value in
                    Task { @MainActor in
                        guard self.task?.model == model else { return }
                        self.states[model] = .downloading(value)
                    }
                }
                states[model] = .ready
            } catch let error where error is CancellationError || Task.isCancelled {
                states[model] = files.isDownloaded(model) ? .ready : .notDownloaded
            } catch {
                states[model] = .failed(error.localizedDescription)
                Logger.app("dictation").error("Model download failed: \(error, privacy: .public)")
            }
        }
        task = (model, run)
    }

    func remove(_ model: DictationModel, controller: DictationController) {
        guard !isBusy, controller.operation == nil, !controller.isActive, controller.phase != .preparing,
              !controller.enabled || controller.model != model else { return }
        states[model] = .removing
        let files = files
        let run = Task {
            defer { task = nil }
            await controller.unloadForModelRemoval()
            do {
                try files.remove(model)
                states[model] = .notDownloaded
            } catch {
                states[model] = .failed(error.localizedDescription)
                Logger.app("dictation").error("Model removal failed: \(error, privacy: .public)")
            }
        }
        task = (model, run)
    }
}

struct DictationPreparedPaths: Decodable, Sendable {
    let root: String?
    let tokenizer: String?
    let detector: String?
    let dictationError: String?
    let dictationErrorDetail: String?
}

struct DictationModelFiles: Sendable {
    let base: URL?
    static let live = DictationModelFiles(base: nil)

    init(base: URL? = nil) {
        self.base = base
    }

    private func info(for model: DictationModel) -> DictationModelInfoDTO? {
        model.queryInfo(base: base)
    }

    func isDownloaded(_ model: DictationModel) -> Bool {
        info(for: model)?.isDownloaded ?? false
    }

    func root(for model: DictationModel) -> URL {
        info(for: model).map { URL(fileURLWithPath: $0.root) } ?? FileManager.default.temporaryDirectory
    }

    func folder(for model: DictationModel) -> URL {
        info(for: model).map { URL(fileURLWithPath: $0.folder) } ?? FileManager.default.temporaryDirectory
    }

    struct PreparedSnapshots: Sendable {
        let root: URL
        let tokenizer: URL?
        let detector: URL
    }

    func prepareSnapshots(
        model: DictationModel,
        download: Bool,
        availableStorageOverride: Int64? = nil,
        progress: @escaping @Sendable (Double) -> Void
    ) async throws -> PreparedSnapshots {
        var params: [String: Any] = [
            "model": model.rawValue,
            "download": download
        ]
        if let base { params["base"] = base.path }
        if let availableStorageOverride { params["availableStorageOverride"] = availableStorageOverride }
        let reply: DictationPreparedPaths = try await FFIBridge.callAsyncDict(
            "dictationModels.prepareSnapshots",
            params,
            progress: progress
        )
        if let err = reply.dictationError {
            throw DictationError.fromRustCode(err, detail: reply.dictationErrorDetail)
        }
        guard let rootPath = reply.root, let detPath = reply.detector else {
            throw DictationError.notReady
        }
        return PreparedSnapshots(
            root: URL(fileURLWithPath: rootPath),
            tokenizer: reply.tokenizer.map { URL(fileURLWithPath: $0) },
            detector: URL(fileURLWithPath: detPath)
        )
    }

    func download(_ model: DictationModel, progress: @escaping @Sendable (Double) -> Void) async throws {
        _ = try await prepareSnapshots(model: model, download: true, progress: progress)
    }

    func remove(_ model: DictationModel) throws {
        var params: [String: Any] = ["model": model.rawValue]
        if let base { params["base"] = base.path }
        try FFIBridge.callVoid("dictationModels.remove", params)
    }
}
