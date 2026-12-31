import CTlmFFI
import Foundation
import os
@preconcurrency import WhisperKit

private let recognitionLog = Logger.app("dictation")

protocol DictationRecognizing: Sendable {
    func prepare(model: DictationModel, download: Bool, progress: @escaping @Sendable (Double) -> Void) async throws
    func transcribeResult(_ audio: URL) async throws -> DictationResult
    func unload() async
}

extension DictationRecognizing {
    func transcribe(_ audio: URL) async throws -> String {
        try await transcribeResult(audio).text
    }
}

enum DictationAudioLoader {
    static func load(_ url: URL) throws -> [Float] {
        var outPtr: UnsafeMutablePointer<Float>?
        var outLen = 0
        let status = url.path.withCString { cPath in
            tlm_audio_load_16k(cPath, &outPtr, &outLen)
        }
        defer {
            if let outPtr { tlm_f32_free(outPtr, outLen) }
        }
        guard status == 0 else {
            throw DictationError.fromStatusCode(status)
        }
        guard let outPtr, outLen > 0 else { return [] }
        return Array(UnsafeBufferPointer(start: outPtr, count: outLen))
    }
}

actor DictationEngine: DictationRecognizing {
    private let directory: URL?
    private let waitForFiles: @Sendable () async -> Void
    private let availableStorageOverride: (@Sendable (URL) throws -> Int64)?
    private let languageIdentifiers: @Sendable () async -> [String]
    private let loadAudio: @Sendable (URL) throws -> [Float]
    private let destinationContext: @Sendable () async -> String
    private let vocabulary: @Sendable () -> DictationVocabulary
    private let corrections: @Sendable () -> [String: String]
    private let saveTrace: @Sendable (DictationTrace, URL) -> Void

    init(
        directory: URL? = nil,
        waitForFiles: @escaping @Sendable () async -> Void = {},
        languageIdentifiers: @escaping @Sendable () async -> [String] = {
            await DictationLanguagePreference.resolveConfiguredIdentifiers()
        },
        loadAudio: @escaping @Sendable (URL) throws -> [Float] = { try DictationAudioLoader.load($0) },
        availableStorage: (@Sendable (URL) throws -> Int64)? = nil,
        destinationContext: @escaping @Sendable () async -> String = { "" },
        vocabulary: @escaping @Sendable () -> DictationVocabulary = { .empty },
        corrections: @escaping @Sendable () -> [String: String] = { [:] },
        saveTrace: @escaping @Sendable (DictationTrace, URL) -> Void = { _, _ in }
    ) {
        self.directory = directory
        self.waitForFiles = waitForFiles
        self.languageIdentifiers = languageIdentifiers
        self.availableStorageOverride = availableStorage
        self.loadAudio = loadAudio
        self.destinationContext = destinationContext
        self.vocabulary = vocabulary
        self.corrections = corrections
        self.saveTrace = saveTrace
    }

    private enum Runtime {
        case fluidSpeech(DictationFluidSpeech)
        case whisper(DictationWhisper)
        // An installation from before Whisper moved to MLX, until its update is active.
        case whisperCoreML(WhisperKit)
        case qwen(DictationQwen)

        var model: DictationModel {
            switch self {
            case .fluidSpeech: .fluidSpeechPro
            case .whisper, .whisperCoreML: .turbo
            case .qwen: .qwen3ASR
            }
        }

        var isQwen: Bool {
            if case .qwen = self { return true }
            return false
        }
    }

    private var runtime: Runtime?
    var loadedModel: DictationModel? { runtime?.model }
    private var speechDetector: DictationSpeechDetector?
    private var working = false
    private var verifiedUpdate: (runtime: Runtime, detector: DictationSpeechDetector)?

    func prepare(
        model: DictationModel = .turbo,
        download: Bool = true,
        progress: @escaping @Sendable (Double) -> Void
    ) async throws {
        guard loadedModel != model else { return }
        await waitForFiles()
        try Task.checkCancellation()
        await unload()
        try Task.checkCancellation()
        working = true
        defer { working = false }
        let files = DictationModelFiles(base: directory)
        var storageOverride: Int64?
        if let availableStorageOverride {
            let checkDir = directory ?? FileManager.default.temporaryDirectory
            try? FileManager.default.createDirectory(at: checkDir, withIntermediateDirectories: true)
            storageOverride = try availableStorageOverride(checkDir)
        }
        let prepared = try await files.prepareSnapshots(
            model: model,
            download: download,
            availableStorageOverride: storageOverride,
            progress: progress
        )
        try Task.checkCancellation()
        let detector = try DictationSpeechDetector(directory: prepared.detector)
        runtime = try await loadRuntime(model: model, folder: prepared.folder, tokenizer: prepared.tokenizer)
        speechDetector = detector
    }

    private func loadRuntime(model: DictationModel, folder: URL, tokenizer: URL?) async throws -> Runtime {
        let loaded: Runtime
        switch model {
        case .fluidSpeechPro:
            loaded = .fluidSpeech(try await DictationFluidSpeech(root: folder))
        case .qwen3ASR:
            loaded = .qwen(try await DictationQwen(root: folder))
        case .turbo:
            guard let tokenizer else { throw DictationError.notReady }
            let coreML = folder.appendingPathComponent("AudioEncoder.mlmodelc")
            guard FileManager.default.fileExists(atPath: coreML.path) else {
                loaded = .whisper(try await DictationWhisper(root: folder, tokenizer: tokenizer))
                break
            }
            let kit = try await WhisperKit(WhisperKitConfig(
                modelFolder: folder.path,
                tokenizerFolder: tokenizer,
                computeOptions: ModelComputeOptions(
                    audioEncoderCompute: .cpuAndNeuralEngine,
                    textDecoderCompute: .cpuAndNeuralEngine
                ),
                verbose: false, logLevel: .none, prewarm: false, load: true, download: false
            ))
            loaded = .whisperCoreML(kit)
        }
        do { try Task.checkCancellation() } catch {
            await unload(loaded)
            throw error
        }
        return loaded
    }

    private static func validateAndNormalize(_ rawSamples: [Float]) throws -> [Float]? {
        var normPtr: UnsafeMutablePointer<Float>?
        var normLen = 0
        var normGain: Float = 1
        var isSilent = false
        let status = rawSamples.withUnsafeBufferPointer { buf in
            tlm_audio_validate_and_normalize(
                buf.baseAddress, buf.count, &normPtr, &normLen, &normGain, &isSilent
            )
        }
        defer {
            if let normPtr { tlm_f32_free(normPtr, normLen) }
        }
        guard status == 0 else { throw DictationError.fromStatusCode(status) }
        guard !isSilent, let normPtr, normLen > 0 else { return nil }
        return Array(UnsafeBufferPointer(start: normPtr, count: normLen))
    }

    private static func trimAndPad(
        _ normalized: [Float],
        bounds: Range<Int>,
        activeSamples: Int,
        isQwen: Bool
    ) -> (samples: [Float], isShort: Bool) {
        var trimPtr: UnsafeMutablePointer<Float>?
        var trimLen = 0
        var isShort = false
        normalized.withUnsafeBufferPointer { buf in
            tlm_audio_trim_and_pad(
                buf.baseAddress, buf.count, bounds.lowerBound, bounds.upperBound,
                activeSamples, isQwen, &trimPtr, &trimLen, &isShort
            )
        }
        defer {
            if let trimPtr { tlm_f32_free(trimPtr, trimLen) }
        }
        let samples = trimPtr.map { Array(UnsafeBufferPointer(start: $0, count: trimLen)) } ?? []
        return (samples, isShort)
    }

    func transcribeResult(_ audio: URL) async throws -> DictationResult {
        guard let runtime, let speechDetector else { throw DictationError.notReady }
        working = true
        defer { working = false }
        var trace = DictationTrace(model: runtime.model.rawValue)
        defer { saveTrace(trace, audio) }
        let rawSamples = try loadAudio(audio)
        guard let normalizedSamples = try Self.validateAndNormalize(rawSamples) else {
            trace.outcome = .silent
            return DictationResult(recognized: "", text: "")
        }
        let activeVocabulary = vocabulary()
        trace.vocabulary = activeVocabulary.rawSource
        let contextTask = runtime.isQwen ? Task.detached { [destinationContext] in await destinationContext() } : nil
        defer { contextTask?.cancel() }
        guard let speech = try speechDetector.detectSpeech(in: normalizedSamples) else {
            recognitionLog.notice("Dictation decoding skipped: speech detector rejected the audio")
            trace.outcome = .noSpeech
            return DictationResult(recognized: "", text: "")
        }
        trace.speechStart = speech.bounds.lowerBound
        trace.speechEnd = speech.bounds.upperBound
        trace.activeSamples = speech.activeSamples
        let trimmed = Self.trimAndPad(
            normalizedSamples,
            bounds: speech.bounds,
            activeSamples: speech.activeSamples,
            isQwen: runtime.isQwen
        )
        try Task.checkCancellation()
        let recognition = try await recognize(
            trimmed.samples,
            runtime: runtime,
            isShortUtterance: trimmed.isShort,
            contextTask: contextTask,
            vocabulary: activeVocabulary
        )
        let result = DictationCorrections.result(
            for: recognition.text, activeSamples: speech.activeSamples, corrections: corrections
        )
        trace.languages = recognition.languages
        trace.raw = recognition.raw
        trace.outcome = .recognized
        trace.recognized = result.recognized
        trace.text = result.text
        return result
    }

    private struct FinalizeReply: Decodable {
        let cleaned: String
        let text: String
    }

    private struct Recognition {
        let languages: [String]
        let raw: [String]
        let text: String
    }

    private func recognize(
        _ samples: [Float],
        runtime: Runtime,
        isShortUtterance: Bool,
        contextTask: Task<String, Never>?,
        vocabulary: DictationVocabulary
    ) async throws -> Recognition {
        let languages = await languageIdentifiers()
        let preference = DictationLanguagePreference(identifiers: languages)
        let raw: [String]
        switch runtime {
        case .qwen(let qwen):
            let context = await contextTask?.value ?? ""
            let hasContext = !context.isEmpty || !vocabulary.glossaryPrompt.isEmpty
            recognitionLog.notice(
                "Dictation Qwen decoding started: contextual=\(hasContext), short=\(isShortUtterance)"
            )
            raw = [try await qwen.transcribe(
                samples, preference: preference, context: context,
                vocabulary: vocabulary, isShortUtterance: isShortUtterance
            )]
        case .fluidSpeech(let fluid):
            recognitionLog.notice("Dictation Fluid Speech decoding started")
            raw = [try await fluid.transcribe(samples)]
        case .whisper(let whisper):
            recognitionLog.notice("Dictation Whisper decoding started: glossary=\(!vocabulary.glossaryPrompt.isEmpty)")
            raw = try await whisper.transcribe(samples, preference: preference, vocabulary: vocabulary,
                                               isShortUtterance: isShortUtterance)
        case .whisperCoreML(let kit):
            let decoder = (kit.textDecoder as? DictationWhisperLanguage)?.base ?? (kit.textDecoder as? TextDecoder)
            guard let decoder else { throw DictationError.notReady }
            kit.textDecoder = DictationWhisperLanguage(
                base: decoder, preference: preference, isShortUtterance: isShortUtterance
            )
            let promptTokens = vocabulary.whisperPromptTokens(using: kit.tokenizer)
            let options = DecodingOptions(
                task: .transcribe, language: nil, detectLanguage: true,
                skipSpecialTokens: true, promptTokens: promptTokens
            )
            recognitionLog.notice("Dictation Whisper decoding started: glossary=\(promptTokens != nil)")
            raw = try await kit.transcribe(audioArray: samples, decodeOptions: options).map(\.text)
        }
        try Task.checkCancellation()
        let reply: FinalizeReply = try FFIBridge.callDict("dictation.pipeline", [
            "op": "finalize", "chunks": raw, "vocabulary": vocabulary.rawSource
        ])
        return Recognition(languages: languages, raw: raw, text: reply.text)
    }
}

extension DictationEngine {
    static var detectorModel: String {
        DictationModel.turbo.staticInfo?.detectorModel ?? "silero-vad-unified-256ms-v6.2.1.mlmodelc"
    }

    static var detectorSource: ModelDownloadConfig {
        let info = DictationModel.turbo.staticInfo
        return ModelDownloadConfig(
            modelRepo: info?.detectorRepository ?? "FluidInference/silero-vad-coreml",
            revision: info?.detectorRevision ?? "b419383c55c110e2c9271fa6ee0ea83d03c70d96"
        )
    }

    static func requiredFiles(for model: DictationModel) -> [String] {
        model.staticInfo?.requiredFiles ?? []
    }

    func prepareModels(
        model: DictationModel = .turbo,
        in base: URL,
        download: Bool,
        progress: @escaping @Sendable (Double) -> Void
    ) async throws -> URL {
        let reply: DictationPreparedPaths = try await FFIBridge.callAsyncDict(
            "dictationModels.prepareSnapshots",
            ["model": model.rawValue, "base": base.path, "download": download, "component": "models"],
            progress: progress
        )
        if let err = reply.dictationError {
            throw DictationError.fromRustCode(err, detail: reply.dictationErrorDetail)
        }
        guard let root = reply.root else { throw DictationError.notReady }
        return URL(fileURLWithPath: root, isDirectory: false)
    }

    func prepareSpeechDetector(
        in base: URL,
        download: Bool,
        progress: @escaping @Sendable (Double) -> Void
    ) async throws -> URL {
        let reply: DictationPreparedPaths = try await FFIBridge.callAsyncDict(
            "dictationModels.prepareSnapshots",
            ["model": DictationModel.turbo.rawValue, "base": base.path, "download": download, "component": "detector"],
            progress: progress
        )
        if let err = reply.dictationError {
            throw DictationError.fromRustCode(err, detail: reply.dictationErrorDetail)
        }
        guard let det = reply.detector else { throw DictationError.notReady }
        return URL(fileURLWithPath: det, isDirectory: false)
    }

    static func transcript(from results: [TranscriptionResult]) -> String {
        let reply: FinalizeReply? = try? FFIBridge.callDict("dictation.pipeline", [
            "op": "finalize",
            "chunks": results.map(\.text),
            "cleanOnly": true
        ])
        return reply?.cleaned ?? ""
    }

    func unload() async {
        guard !working else { return }
        let previous = runtime
        runtime = nil
        speechDetector = nil
        await unload(previous)
    }

    private func unload(_ target: Runtime?) async {
        switch target {
        case .fluidSpeech(let fluid): await fluid.unload()
        case .whisper(let whisper): await whisper.unload()
        case .whisperCoreML(let kit): await kit.unloadModels()
        case .qwen(let qwen): await qwen.unload()
        case nil: break
        }
    }
}

extension DictationEngine {
    func withVerifiedUpdate(
        _ model: DictationModel, staged: DictationModelFiles.PreparedSnapshots,
        activate: @MainActor @Sendable () async throws -> Void
    ) async throws {
        try await verifyUpdate(model, staged: staged)
        do {
            try await activate()
        } catch {
            await discardVerifiedUpdate()
            throw error
        }
    }

    private func verifyUpdate(_ model: DictationModel, staged: DictationModelFiles.PreparedSnapshots) async throws {
        let detector = try DictationSpeechDetector(directory: staged.detector)
        let candidate = try await loadRuntime(model: model, folder: staged.folder, tokenizer: staged.tokenizer)
        do {
            let silence = [Float](repeating: 0, count: 16_000)
            _ = try detector.detectSpeech(in: silence)
            _ = try await recognize(
                silence, runtime: candidate, isShortUtterance: true, contextTask: nil, vocabulary: .empty
            )
            try Task.checkCancellation()
            verifiedUpdate = (candidate, detector)
        } catch {
            await unload(candidate)
            throw error
        }
    }

    func commitUpdate(_ model: DictationModel, files: DictationModelFiles) async throws {
        guard !working, let candidate = verifiedUpdate, candidate.runtime.model == model else {
            throw DictationError.notReady
        }
        try Task.checkCancellation()
        try files.activateUpdate(model)
        verifiedUpdate = nil
        if loadedModel == model {
            let previous = runtime
            runtime = candidate.runtime
            speechDetector = candidate.detector
            await unload(previous)
        } else {
            await unload(candidate.runtime)
        }
    }

    private func discardVerifiedUpdate() async {
        let candidate = verifiedUpdate
        verifiedUpdate = nil
        await unload(candidate?.runtime)
    }
}

enum DictationError: LocalizedError, Equatable {
    case notReady, microphone, insufficientStorage, recognitionLimit
    case downloadFailed(String)

    var errorDescription: String? {
        switch self {
        case .recognitionLimit:
            String(localized: "Speech recognition reached its limit. Try a shorter recording.")
        case .notReady:
            String(localized: "Dictation isn't ready. Open Settings and try preparing it again.")
        case .microphone:
            String(localized: "The microphone couldn't start. Check your system input device, then try again.")
        case .insufficientStorage:
            String(localized: "Free at least 8 GB of disk space, then prepare dictation again in Settings.")
        case .downloadFailed(let detail):
            detail
        }
    }

    static func fromStatusCode(_ code: Int32) -> Error {
        switch code {
        case 2: DictationError.microphone
        case 3: DictationError.insufficientStorage
        case 4: DictationError.recognitionLimit
        case 5: CancellationError()
        default: DictationError.notReady
        }
    }

    static func fromRustCode(_ code: String, detail: String? = nil) -> Error {
        switch code {
        case "microphone": DictationError.microphone
        case "insufficientStorage": DictationError.insufficientStorage
        case "recognitionLimit": DictationError.recognitionLimit
        case "cancelled": CancellationError()
        case "downloadFailed":
            if let detail, !detail.isEmpty {
                DictationError.downloadFailed(detail)
            } else {
                DictationError.notReady
            }
        default: DictationError.notReady
        }
    }
}
