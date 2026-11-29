import Foundation
import Observation

struct RustHealthDTO: Decodable, Sendable {
    let kind: String
    let message: String?
    let model: LocalModel?
    let error: RustTranslatorErrorDTO?
}

enum EngineHealth: Equatable {
    case checking
    case working
    case notInstalled
    case notSignedIn
    case limitReached(String)
    case failed(String)

    init?(_ readiness: EngineStatus.Readiness) {
        switch readiness {
        case .ready: return nil
        case .notInstalled: self = .notInstalled
        case .notLoggedIn: self = .notSignedIn
        case .failed(let message): self = .failed(message)
        }
    }

    init(_ error: Error) {
        switch error {
        case let limit as LimitReachedError: self = .limitReached(limit.message)
        case TranslatorError.notSignedIn: self = .notSignedIn
        case TranslatorError.binaryNotFound, LocalModelError.notDownloaded: self = .notInstalled
        default: self = .failed(error.localizedDescription)
        }
    }

    init(dto: RustHealthDTO) {
        switch dto.kind {
        case "checking":
            self = .checking
        case "working":
            self = .working
        case "notInstalled":
            self = .notInstalled
        case "notSignedIn":
            self = .notSignedIn
        case "limitReached":
            self = .limitReached(dto.message ?? "")
        case "incorrectTranslation":
            self = .failed(String(localized: """
                The engine responded, but the test translation was incorrect. Choose another model and try again.
                """))
        case "insufficientMemory":
            let model = dto.model ?? .gemma4Model12B
            self = .failed(LocalModelError.insufficientMemory(model).localizedDescription)
        case "translatorFailure":
            if let errDTO = dto.error {
                self.init(TranslatorError.decode(from: errDTO))
            } else {
                self = .failed("")
            }
        default:
            self = .failed(dto.message ?? "")
        }
    }
}

enum EngineProbe {
    static let sample = "Hello"
    static let samplePair = LanguagePair(first: "en", second: "es", shortcut: nil)

    private struct ProbeReply: Decodable, Sendable {
        let health: RustHealthDTO
        let recordedModels: Bool
    }

    static func run(_ provider: Provider) async -> EngineHealth {
        if provider.usesCLI {
            do {
                let reply: ProbeReply = try await FFIBridge.callAsyncDict(
                    "engine.probeCli",
                    ["provider": provider.rawValue]
                )
                if reply.recordedModels {
                    await MainActor.run {
                        NotificationCenter.default.post(name: .harnessModelsChanged, object: provider)
                    }
                }
                return EngineHealth(dto: reply.health)
            } catch {
                return .failed(error.localizedDescription)
            }
        }
        let readiness = await EngineStatus.check(provider: provider)
        if let health = EngineHealth(readiness) { return health }
        let health: EngineHealth
        do {
            let response = try await Translator.translate(sample, pair: samplePair, provider: provider)
            health = translationHealth(response)
        } catch {
            health = EngineHealth(error)
        }
        await LocalEngine.shared.releaseIfIdle(reason: "check")
        return health
    }

    static func translationHealth(_ response: String) -> EngineHealth {
        struct HealthReply: Decodable { let health: RustHealthDTO }
        if let reply: HealthReply = try? FFIBridge.callDict(
            "engine.translationHealth",
            ["response": response]
        ) {
            return EngineHealth(dto: reply.health)
        }
        return .failed("")
    }
}

@MainActor
@Observable
final class EngineChecks {
    private(set) var health: [Provider: EngineHealth] = [:]
    @ObservationIgnored private var runs: [Provider: Task<Void, Never>] = [:]
    @ObservationIgnored private let probe: @Sendable (Provider) async -> EngineHealth

    init(probe: @escaping @Sendable (Provider) async -> EngineHealth = { await EngineProbe.run($0) }) {
        self.probe = probe
    }

    func check(_ provider: Provider) {
        runs[provider]?.cancel()
        health[provider] = .checking
        let probe = probe
        runs[provider] = Task {
            let result = await probe(provider)
            guard !Task.isCancelled else { return }
            health[provider] = result
        }
    }

    func cancelAll() {
        runs.values.forEach { $0.cancel() }
        runs.removeAll()
        health = health.filter { $0.value != .checking }
    }
}
