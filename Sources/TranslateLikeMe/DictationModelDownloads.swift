import Foundation
import Observation
import os

@MainActor
@Observable
final class DictationModelDownloads {
    static let shared = DictationModelDownloads()
    private(set) var states: [DictationModel: ModelDownloadState] = [:]
    @ObservationIgnored private var task: (model: DictationModel, run: Task<Void, Never>)?
    @ObservationIgnored private var updating: DictationModel?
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

    func resumeUpdates(controller: DictationController) {
        Task {
            for model in DictationModel.allCases {
                await waitUntilIdle()
                guard files.updatePending(model) else {
                    do { try files.cleanUpUpdate(model) } catch { logUpdateError(error) }
                    continue
                }
                updating = model
                do {
                    let staged = try await files.prepareSnapshots(
                        model: model, download: true, stagingUpdate: true
                    ) { _ in }
                    try await controller.activateUpdate(model, staged: staged, files: files)
                    try files.cleanUpUpdate(model)
                } catch { logUpdateError(error) }
                updating = nil
                refresh()
            }
        }
    }

    private func logUpdateError(_ error: Error) {
        Logger.app("dictation").error("Speech model update failed: \(error, privacy: .public)")
    }

    func download(_ model: DictationModel, controller: DictationController) {
        guard !isBusy, updating != model, controller.operation == nil, !controller.isActive,
              controller.phase != .preparing else { return }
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
        guard !isBusy, updating != model, controller.operation == nil, !controller.isActive,
              controller.phase != .preparing, !controller.enabled || controller.model != model else { return }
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
    let folder: String?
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
        let folder: URL
        let tokenizer: URL?
        let detector: URL
    }

    func prepareSnapshots(
        model: DictationModel,
        download: Bool,
        availableStorageOverride: Int64? = nil,
        stagingUpdate: Bool = false,
        progress: @escaping @Sendable (Double) -> Void
    ) async throws -> PreparedSnapshots {
        var params = params(for: model)
        params["download"] = download
        params["component"] = stagingUpdate ? "update" : "all"
        if let availableStorageOverride { params["availableStorageOverride"] = availableStorageOverride }
        let reply: DictationPreparedPaths = try await FFIBridge.callAsyncDict(
            "dictationModels.prepareSnapshots",
            params,
            progress: progress
        )
        if let err = reply.dictationError {
            throw DictationError.fromRustCode(err, detail: reply.dictationErrorDetail)
        }
        guard let folder = reply.folder, let detPath = reply.detector else {
            throw DictationError.notReady
        }
        return PreparedSnapshots(
            folder: URL(fileURLWithPath: folder),
            tokenizer: reply.tokenizer.map { URL(fileURLWithPath: $0) },
            detector: URL(fileURLWithPath: detPath)
        )
    }

    func download(_ model: DictationModel, progress: @escaping @Sendable (Double) -> Void) async throws {
        _ = try await prepareSnapshots(model: model, download: true, progress: progress)
    }

    func updatePending(_ model: DictationModel) -> Bool {
        struct Reply: Decodable { let pending: Bool }
        let reply: Reply? = try? FFIBridge.callDict("dictationModels.updatePending", params(for: model))
        return reply?.pending ?? false
    }

    func activateUpdate(_ model: DictationModel) throws {
        try FFIBridge.callVoid("dictationModels.activateUpdate", params(for: model))
    }

    func cleanUpUpdate(_ model: DictationModel) throws {
        try FFIBridge.callVoid("dictationModels.cleanUpUpdate", params(for: model))
    }

    private func params(for model: DictationModel) -> [String: Any] {
        var params: [String: Any] = ["model": model.rawValue]
        if let base { params["base"] = base.path }
        return params
    }

    func remove(_ model: DictationModel) throws {
        try FFIBridge.callVoid("dictationModels.remove", params(for: model))
    }
}
