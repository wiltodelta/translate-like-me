import Foundation
import Observation

struct RustHealthDTO: Decodable, Sendable {
    let kind: String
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
        case "working":
            self = .working
        default:
            self = .failed(String(localized: """
                The engine responded, but the test translation was incorrect. Choose another model and try again.
                """))
        }
    }
}

enum EngineProbe {
    static let sample = "Hello"
    static let samplePair = LanguagePair(first: "en", second: "es", shortcut: nil)

    static func run(_ provider: Provider) async -> EngineHealth {
        let readiness = await EngineStatus.check(provider: provider)
        if let health = EngineHealth(readiness) { return health }
        let health: EngineHealth
        do {
            let response = try await Translator.translate(sample, pair: samplePair, provider: provider)
            health = translationHealth(response)
        } catch {
            health = EngineHealth(error)
        }
        if !provider.usesCLI {
            await LocalEngine.shared.releaseIfIdle(reason: "check")
        }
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
