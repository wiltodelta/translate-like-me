import Foundation

enum FirstRunRecommendations {
    static let marker = "didApplyFirstRunRecommendations"

    private struct FallbackReply: Decodable { let model: LocalModel? }

    @MainActor
    static func apply(
        in defaults: UserDefaults = .standard,
        suggestions: [String]? = nil,
        physicalMemory: UInt64 = ProcessInfo.processInfo.physicalMemory
    ) {
        Settings.withDefaultsParams(for: defaults) { base in
            var params = base
            params["defaultPresetName"] = String(localized: "Improve Text")
            params["physicalMemory"] = physicalMemory
            if let suggestions { params["suggestions"] = suggestions }
            try? FFIBridge.callVoid("settings.firstRunApply", params)
        }
    }

    static func checksComplete(_ health: [Provider: EngineHealth]) -> Bool {
        Provider.allCases.allSatisfy { health[$0] != nil && health[$0] != .checking }
    }

    static func workingEngine(current: Provider, health: [Provider: EngineHealth]) -> Provider? {
        guard checksComplete(health) else { return nil }
        if health[current] == .working { return current }
        return Provider.allCases.first { health[$0] == .working }
    }

    static func localModel(physicalMemory: UInt64) -> LocalModel {
        physicalMemory <= 16 << 30 ? .gemma4E2B : .gemma4Model12B
    }

    static func localFallback(
        languages: [String],
        physicalMemory: UInt64,
        availableStorage: Int64?,
        installed: Bool = false
    ) -> LocalModel? {
        var params: [String: Any] = [
            "languages": languages,
            "physicalMemory": physicalMemory,
            "installed": installed
        ]
        if let availableStorage { params["availableStorage"] = availableStorage }
        let reply: FallbackReply? = try? FFIBridge.callDict("settings.localFallback", params)
        return reply?.model
    }

    static func availableLocalFallback(languages: [String]) -> LocalModel? {
        let reply: FallbackReply? = try? FFIBridge.callDict("settings.localFallback", [
            "languages": languages,
            "useLiveStorage": true
        ])
        return reply?.model
    }
}
