import Foundation

enum Provider: String, CaseIterable, Codable, Sendable {
    case anthropic
    case openai
    case grok
    case antigravity
    case local

    private struct MetadataReply: Decodable {
        let productName: String
        let usesCli: Bool
        let cliBinaryName: String
        let loginCommand: String
        let probeReportsModels: Bool
        let statusArguments: [String]
        let cliEnvironment: [String: String]
    }

    private static let metadataCache: [Provider: MetadataReply] = {
        var map: [Provider: MetadataReply] = [:]
        for provider in Provider.allCases {
            if let dto: MetadataReply = try? FFIBridge.callDict(
                "provider.info",
                ["provider": provider.rawValue]
            ) {
                map[provider] = dto
            }
        }
        return map
    }()

    private var meta: MetadataReply? { Self.metadataCache[self] }

    var name: String {
        if self == .local {
            return String(localized: "Local model", comment: "The translation engine that runs on this Mac")
        }
        return meta?.productName ?? rawValue
    }

    var usesCLI: Bool { meta?.usesCli ?? (self != .local) }

    var historySummary: String {
        switch self {
        case .anthropic, .openai:
            String(localized: "Translation and Rewrite use this engine. Session history is disabled.")
        case .grok:
            String(localized: "Translation and Rewrite use this engine. Grok Build may save text in its history.")
        case .antigravity:
            String(localized: "Translation and Rewrite use this engine. Antigravity saves text in its history.")
        case .local: ""
        }
    }

    var cliBinaryName: String { meta?.cliBinaryName ?? "" }

    var modelSummary: String {
        switch self {
        case .anthropic: return String(localized: """
            Default reads the model and effort in your Claude Code settings. Custom providers are not inherited.
            """)
        case .openai: return String(localized: """
            Default reads the top-level model and effort in your Codex config. \
            Profiles and custom providers are not inherited.
            """)
        case .grok: return String(localized: "Default uses the model and effort from your Grok Build config.")
        case .antigravity: return String(localized: "Default uses the model selected in Antigravity.")
        case .local: return ""
        }
    }

    var loginCommand: String { meta?.loginCommand ?? "" }

    var notSignedInHint: String {
        String(localized: "Not signed in to \(name). Run \(loginCommand) in Terminal.",
               comment: "The first placeholder is a command-line tool (Claude Code), the second a command to type")
    }

    var notInstalledHint: String {
        guard usesCLI else { return LocalModelError.notDownloaded(Settings.localModel).localizedDescription }
        return String(localized: "The \(cliBinaryName) command-line tool (\(name)) was not found.",
                      comment: "The first placeholder is a command (claude), the second its product (Claude Code)")
    }

    var cliEnvironment: [String: String] { meta?.cliEnvironment ?? [:] }
    var statusArguments: [String] { meta?.statusArguments ?? [] }
    var probeReportsModels: Bool { meta?.probeReportsModels ?? false }

    func isSignedIn(statusOutput output: String, exitCode: Int32) -> Bool {
        struct Reply: Decodable { let signedIn: Bool }
        let reply: Reply? = try? FFIBridge.callDict("provider.isSignedIn", [
            "provider": rawValue, "output": output, "exitCode": Int(exitCode)
        ])
        return reply?.signedIn ?? false
    }
}

enum Settings {
    static let dictationID = UUID(uuidString: "0452A428-00E5-4A44-9CB9-CEED213CC9DC")!

    private static var editionTag: String { AppEdition.current.rawValue }

    static func withDefaultsPtr<R>(for store: UserDefaults, _ body: (UInt64?) -> R) -> R {
        withExtendedLifetime(store) {
            let ptr: UInt64? = store === UserDefaults.standard
                ? nil
                : UInt64(UInt(bitPattern: Unmanaged.passUnretained(store).toOpaque()))
            return body(ptr)
        }
    }

    static func withDefaultsParams<R>(for store: UserDefaults, _ body: ([String: Any]) -> R) -> R {
        withDefaultsPtr(for: store) { ptr in
            var params: [String: Any] = [:]
            if let ptr { params["defaultsPtr"] = ptr }
            return body(params)
        }
    }

    private static func get<T: Decodable>(_ field: String, store: UserDefaults = .standard) -> T? {
        withDefaultsParams(for: store) { base in
            var params = base
            params["field"] = field
            params["edition"] = editionTag
            return try? FFIBridge.callDict("settings.get", params)
        }
    }

    private struct SetPayload<V: Encodable>: Encodable {
        let field: String
        let value: V
        let provider: String?
        let defaultsPtr: UInt64?
    }

    private struct SetAck: Decodable {}

    private static func setEncodable<T: Encodable>(
        _ field: String,
        value: T,
        provider: Provider? = nil,
        store: UserDefaults = .standard
    ) {
        withDefaultsPtr(for: store) { ptr in
            let payload = SetPayload(field: field, value: value, provider: provider?.rawValue, defaultsPtr: ptr)
            _ = try? FFIBridge.call("settings.set", params: payload) as SetAck
        }
    }

    @MainActor
    static func bootstrap() {
        try? FFIBridge.callVoid(
            "settings.bootstrap",
            ["defaultPresetName": String(localized: "Improve Text")]
        )
    }

    static var dictationModel: DictationModel {
        get { get("dictationModel") ?? .turbo }
        set { setEncodable("dictationModel", value: newValue.rawValue) }
    }

    static var dictationMicrophone: DictationMicrophone? {
        get { (get("dictationMicrophone") as DictationMicrophone??) ?? nil }
        set { setEncodable("dictationMicrophone", value: newValue) }
    }

    static var localModel: LocalModel {
        get { get("localModel") ?? .default }
        set { setEncodable("localModel", value: newValue.rawValue) }
    }

    static var resultPolishingEnabled: Bool {
        get { get("resultPolishingEnabled") ?? false }
        set { setEncodable("resultPolishingEnabled", value: newValue) }
    }

    static var dictationEnabled: Bool {
        get { get("dictationEnabled") ?? false }
        set { setEncodable("dictationEnabled", value: newValue) }
    }

    static var dictationShortcut: KeyCombo? {
        get { (get("dictationShortcut") as KeyCombo??) ?? AppEdition.current.defaultDictationShortcut }
        set { setEncodable("dictationShortcut", value: newValue) }
    }

    @MainActor
    static var activeDictationShortcut: KeyCombo? {
        AppEdition.current.activeDictationShortcut(
            for: dictationShortcut,
            canInsertDirectly: BridgeClient.shared.canInsertDirectly
        )
    }

    static var dictationVocabulary: String {
        get { get("dictationVocabulary") ?? "" }
        set { setEncodable("dictationVocabulary", value: newValue) }
    }

    static var languagePairs: [LanguagePair] {
        get { get("languagePairs") ?? [] }
        set { setEncodable("languagePairs", value: newValue) }
    }

    static func storedPairs(in store: UserDefaults) -> [LanguagePair]? {
        (get("storedPairs", store: store) as [LanguagePair]??) ?? nil
    }

    static func initialPairs(in store: UserDefaults = .standard) -> [LanguagePair] {
        get("initialPairs", store: store) ?? []
    }

    static func storePairs(_ pairs: [LanguagePair], in store: UserDefaults) {
        setEncodable("languagePairs", value: pairs, store: store)
    }

    static var rewritePresets: [RewritePreset] {
        get { get("rewritePresets") ?? [] }
        set { setEncodable("rewritePresets", value: newValue) }
    }

    static func rewritePreset(id: RewritePreset.ID) -> RewritePreset? {
        rewritePresets.first { $0.id == id }
    }

    static var grokDefaultModel: String? {
        get { (get("grokDefaultModel") as String??) ?? nil }
        set { setEncodable("grokDefaultModel", value: newValue) }
    }

    static var antigravityModels: String? {
        get { (get("antigravityModels") as String??) ?? nil }
        set { setEncodable("antigravityModels", value: newValue) }
    }

    static func languagePair(id: LanguagePair.ID) -> LanguagePair? {
        languagePairs.first { $0.id == id }
    }

    static var didCompleteFirstRun: Bool {
        get { get("didCompleteFirstRun") ?? false }
        set { setEncodable("didCompleteFirstRun", value: newValue) }
    }

    static func persistLanguagePairs() {
        try? FFIBridge.callVoid("settings.persistLanguagePairs")
    }

    static func moveStyleIntoPairs(in store: UserDefaults = .standard) {
        withDefaultsParams(for: store) { params in
            try? FFIBridge.callVoid("settings.moveStyleIntoPairs", params)
        }
    }

    static func legacyPair(in store: UserDefaults = .standard) -> LanguagePair? {
        (get("legacyPair", store: store) as LanguagePair??) ?? nil
    }

    static var provider: Provider {
        get { get("provider") ?? .anthropic }
        set { setEncodable("provider", value: newValue.rawValue) }
    }

    static func canRecommendProvider(in store: UserDefaults = .standard) -> Bool {
        get("canRecommendProvider", store: store) ?? false
    }

    static func storeRecommendedProvider(_ provider: Provider, in store: UserDefaults = .standard) {
        setEncodable("recommendedProvider", value: provider.rawValue, store: store)
    }

    static func removeAPIKeys(
        from store: UserDefaults = .standard,
        service: String = Bundle.main.bundleIdentifier ?? "com.wiltodelta.translatelikeme"
    ) {
        withDefaultsParams(for: store) { base in
            var params = base
            params["service"] = service
            try? FFIBridge.callVoid("settings.removeApiKeys", params)
        }
    }

    static func harnessPick(for provider: Provider) -> HarnessChoice {
        let reply: HarnessChoice? = try? FFIBridge.callDict(
            "settings.get",
            ["field": "harnessPick", "provider": provider.rawValue]
        )
        return reply ?? HarnessChoice()
    }

    static func setHarnessPick(_ pick: HarnessChoice, for provider: Provider) {
        setEncodable("harnessPick", value: pick, provider: provider)
    }
}
