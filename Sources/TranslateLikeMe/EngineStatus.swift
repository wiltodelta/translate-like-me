import Foundation

struct RustReadinessDTO: Decodable, Sendable {
    let kind: String
    let model: LocalModel?
    let error: RustTranslatorErrorDTO?
    let message: String?
}

enum EngineStatus {
    static var readyText: String { String(localized: "Ready", comment: "Engine or dictation status") }

    enum Readiness: Equatable {
        case ready
        case notInstalled
        case notLoggedIn
        case failed(String)

        init(dto: RustReadinessDTO) {
            switch dto.kind {
            case "ready":
                self = .ready
            case "notInstalled":
                self = .notInstalled
            case "notLoggedIn":
                self = .notLoggedIn
            case "insufficientMemory":
                let model = dto.model ?? .gemma4Model12B
                self = .failed(LocalModelError.insufficientMemory(model).localizedDescription)
            case "translatorFailure":
                let mapped = dto.error.map(TranslatorError.decode(from:))
                self = .failed(mapped?.localizedDescription ?? "")
            default:
                self = .failed(dto.message ?? "")
            }
        }
    }

    private struct CheckReply: Decodable, Sendable {
        let readiness: RustReadinessDTO
        let recordedModels: Bool
    }

    static func check(provider: Provider, binary: String? = nil) async -> Readiness {
        do {
            var params: [String: Any] = ["provider": provider.rawValue]
            if let binary { params["binary"] = binary }
            let reply: CheckReply = try await FFIBridge.callAsyncDict("engine.checkStatus", params)
            if reply.recordedModels {
                await MainActor.run {
                    NotificationCenter.default.post(name: .harnessModelsChanged, object: provider)
                }
            }
            return Readiness(dto: reply.readiness)
        } catch {
            return .failed(error.localizedDescription)
        }
    }

    static func localReadiness(model: LocalModel, installed: Bool, physicalMemory: UInt64) -> Readiness {
        struct LocalReply: Decodable { let readiness: RustReadinessDTO }
        if let reply: LocalReply = try? FFIBridge.callDict("engine.localReadiness", [
            "model": model.rawValue,
            "installed": installed,
            "physicalMemory": physicalMemory
        ]) {
            return Readiness(dto: reply.readiness)
        }
        return installed ? .ready : .notInstalled
    }

    static func refreshModels(for provider: Provider) async {
        guard provider.usesCLI else { return }
        _ = await check(provider: provider)
    }

    static func readiness(binary: String, provider: Provider) async -> Readiness {
        await check(provider: provider, binary: binary)
    }
}

extension Notification.Name {
    static let harnessModelsChanged = Notification.Name("harnessModelsChanged")
}
