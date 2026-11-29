import Foundation
import os

@MainActor
final class LocalPreparation {
    static let shared = LocalPreparation()
    private(set) var operation: Task<Void, Never>?
    private let prepare: @Sendable (LocalModel, [String]) async throws -> Void
    private let release: @Sendable () async -> Void
    private let sleep: @Sendable () async throws -> Void

    init(
        prepare: @escaping @Sendable (LocalModel, [String]) async throws -> Void = {
            try await LocalEngine.shared.prepare(model: $0, systems: $1)
        },
        release: @escaping @Sendable () async -> Void = {
            await LocalEngine.shared.releaseIfIdle(reason: "engine changed")
        },
        sleep: @escaping @Sendable () async throws -> Void = { try await Task.sleep(for: .milliseconds(300)) }
    ) {
        self.prepare = prepare
        self.release = release
        self.sleep = sleep
    }

    static func refreshSelected() {
        let model = Settings.didCompleteFirstRun && Settings.provider == .local ? Settings.localModel : nil
        shared.update(model: model, pairs: Settings.languagePairs, presets: Settings.rewritePresets)
    }

    private static func computeSystems(pairs: [LanguagePair], presets: [RewritePreset]) -> [String] {
        struct Params: Encodable {
            let pairs: [LanguagePair]
            let presets: [RewritePreset]
        }
        struct Reply: Decodable { let systems: [String] }
        let reply: Reply? = try? FFIBridge.call(
            "translator.preparationSystems",
            params: Params(pairs: pairs, presets: presets)
        )
        return reply?.systems ?? []
    }

    func update(model: LocalModel?, pairs: [LanguagePair], presets: [RewritePreset]) {
        let previous = operation
        previous?.cancel()
        let prepare = prepare
        let release = release
        let sleep = sleep
        operation = Task {
            await previous?.value
            do {
                try Task.checkCancellation()
                guard let model else { await release(); return }
                try await sleep()
                try Task.checkCancellation()
                let systems = Self.computeSystems(pairs: pairs, presets: presets)
                let started = ContinuousClock.now
                try await prepare(model, systems)
                try Task.checkCancellation()
                let elapsed = started.duration(to: .now)
                Logger.app("local").notice("Local translation prepared in \(elapsed, privacy: .public)")
            } catch is CancellationError {
                return
            } catch LocalModelError.notDownloaded {
                return
            } catch {
                Logger.app("local").warning("Local preparation failed: \(error, privacy: .public)")
            }
        }
    }
}
