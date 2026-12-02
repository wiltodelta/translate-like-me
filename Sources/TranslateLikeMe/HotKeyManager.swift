import CTlmFFI
import Foundation

private let hotKeyTrampoline: TlmHotkeyEventFn = { _, kindCode, rawID in
    let idString = rawID.map { String(cString: $0) }
    Task { @MainActor in
        HotKeyManager.shared.dispatchEvent(kind: kindCode, idString: idString)
    }
}

@MainActor
final class HotKeyManager {
    static let shared = HotKeyManager()

    private struct BridgeOptionUpdate: Decodable {
        let active: Bool
        let keyCode: Int?
    }
    private struct ReloadReply: Decodable {
        let bridgeOptionUpdate: BridgeOptionUpdate?
    }

    private init() {
        tlm_hotkeys_set_callback(0, hotKeyTrampoline)
    }

    func reload(
        pairs: [LanguagePair] = Settings.languagePairs,
        presets: [RewritePreset] = Settings.rewritePresets
    ) {
        var specs: [[String: Any]] = []
        if Settings.dictationEnabled, let combo = Settings.activeDictationShortcut {
            specs.append([
                "keyCode": combo.keyCode,
                "modifiers": combo.modifiers,
                "isOptionOnly": Shortcut.isOptionOnly(combo),
                "kind": "dictation",
                "useBridgeOption": AppEdition.current == .appStore
            ])
        }
        for pair in pairs {
            guard let combo = pair.shortcut else { continue }
            specs.append([
                "keyCode": combo.keyCode,
                "modifiers": combo.modifiers,
                "isOptionOnly": false,
                "kind": "pair",
                "id": pair.id.uuidString
            ])
        }
        for preset in presets {
            guard let combo = preset.shortcut else { continue }
            specs.append([
                "keyCode": combo.keyCode,
                "modifiers": combo.modifiers,
                "isOptionOnly": false,
                "kind": "preset",
                "id": preset.id.uuidString
            ])
        }
        if let reply: ReloadReply = try? FFIBridge.callDict("platform.hotkeysReload", ["specs": specs]),
           let update = reply.bridgeOptionUpdate {
            BridgeClient.shared.setOptionHoldKey(update.keyCode)
        }
    }

    func handleBridgeOptionAction(_ action: OptionKeyGesture.Action) {
        let code: Int = switch action {
        case .press: 0
        case .release: 1
        case .cancel: 2
        }
        try? FFIBridge.callVoid("platform.hotkeysForwardBridgeOption", ["action": code])
    }

    func pause() {
        struct PauseReply: Decodable {
            let active: Bool
            let keyCode: Int?
        }
        if let reply: PauseReply = try? FFIBridge.callDict("platform.hotkeysPause", ["paused": true]),
           reply.active {
            BridgeClient.shared.setOptionHoldKey(reply.keyCode)
        }
    }

    func resume() {
        try? FFIBridge.callVoid("platform.hotkeysPause", ["paused": false])
        reload()
    }

    fileprivate func dispatchEvent(kind: Int32, idString: String?) {
        switch kind {
        case 0:
            if let idString, let id = UUID(uuidString: idString), let pair = Settings.languagePair(id: id) {
                TranslationController.shared.run(pair: pair)
            }
        case 1:
            if let idString, let id = UUID(uuidString: idString), let preset = Settings.rewritePreset(id: id) {
                TranslationController.shared.rewrite(preset: preset)
            }
        case 2:
            DictationController.shared.shortcutPressed()
        case 3:
            DictationController.shared.shortcutReleased()
        case 4:
            DictationController.shared.shortcutCancelled()
        default:
            break
        }
    }
}
