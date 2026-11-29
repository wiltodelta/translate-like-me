import AppKit
import CTlmFFI
import Foundation

public struct DictationInsertionContext: Codable, Sendable, Equatable {
    public static let sliceLimit = 24

    public var beforeSlice: String?
    public var afterSlice: String?
    public var hasCompleteLinePrefix: Bool

    public var beforeCaret: Character? { beforeSlice?.last }
    public var afterCaret: Character? { afterSlice?.first }

    public init(beforeSlice: String? = nil, afterSlice: String? = nil, hasCompleteLinePrefix: Bool = true) {
        self.beforeSlice = beforeSlice
        self.afterSlice = afterSlice
        self.hasCompleteLinePrefix = hasCompleteLinePrefix
    }

    public init(beforeCaret: Character?) {
        self.beforeSlice = beforeCaret.map(String.init)
        self.afterSlice = nil
        self.hasCompleteLinePrefix = false
    }
}

public struct DictationInsertionTarget: Codable, Sendable, Equatable {
    public let pid: pid_t
    public let context: DictationInsertionContext

    public var beforeCaret: Character? { context.beforeCaret }

    public init(pid: pid_t, context: DictationInsertionContext = DictationInsertionContext()) {
        self.pid = pid
        self.context = context
    }
}

public struct DictationDestinationSnapshot: Codable, Sendable, Equatable {
    public var appName: String?
    public var windowTitle: String?
    public var surroundingText: String?

    public init(appName: String? = nil, windowTitle: String? = nil, surroundingText: String? = nil) {
        self.appName = appName
        self.windowTitle = windowTitle
        self.surroundingText = surroundingText
    }
}

public enum TextCaretSlices {
    public static let beforeCaretLimit = 180
    public static let afterCaretLimit = 60

    private struct TextReply: Decodable { let text: String }
    private struct SlicesReply: Decodable {
        let insertionContext: DictationInsertionContext
        let surroundingText: String?
    }

    public static func sanitized(_ text: String) -> String {
        let reply: TextReply? = try? FFIBridge.callDict("dictation.context", ["op": "sanitized", "text": text])
        return reply?.text ?? text
    }

    public static func insertionContext(
        in value: String, selection: NSRange, limit: Int = DictationInsertionContext.sliceLimit
    ) -> DictationInsertionContext {
        guard selection.location >= 0, selection.length >= 0 else { return DictationInsertionContext() }
        let reply: SlicesReply? = try? FFIBridge.callDict("dictation.context", [
            "op": "caretSlices", "value": value,
            "location": selection.location, "length": selection.length, "limit": limit
        ])
        return reply?.insertionContext ?? DictationInsertionContext()
    }

    public static func surroundingText(in value: String, selection: NSRange) -> String? {
        guard selection.location >= 0, selection.length >= 0 else { return nil }
        let reply: SlicesReply? = try? FFIBridge.callDict("dictation.context", [
            "op": "caretSlices", "value": value,
            "location": selection.location, "length": selection.length
        ])
        return reply?.surroundingText
    }
}

public enum SelectionOutcome: Equatable, Sendable {
    case noSelection
    case emptyClipboard
    case pasted
    case result(String)
}

public enum KeyboardLayout {
    private struct KeysReply: Decodable {
        let copyKey: UInt16
        let pasteKey: UInt16
    }

    @MainActor
    public static var copyAndPasteKeys: (copy: CGKeyCode, paste: CGKeyCode) {
        let reply: KeysReply? = try? FFIBridge.call("platform.keyCodes")
        return (reply?.copyKey ?? 8, reply?.pasteKey ?? 9)
    }

    @MainActor
    public static var copyKey: CGKeyCode { copyAndPasteKeys.copy }

    @MainActor
    public static var pasteKey: CGKeyCode {
        let reply: KeysReply? = try? FFIBridge.callDict("platform.keyCodes", ["onlyPaste": true])
        return reply?.pasteKey ?? 9
    }
}

public enum SelectionService {
    private struct ClipboardReply: Decodable { let text: String? }

    public static func promptForAccessibility() {
        try? FFIBridge.callVoid("platform.promptAccessibility")
    }

    public static func openPrivacySettings(_ pane: String) {
        try? FFIBridge.callVoid("platform.openPrivacySettings", ["pane": pane])
    }

    public static func openAccessibilitySettings() {
        try? FFIBridge.callVoid("platform.openAccessibilitySettings")
    }

    public static func copyToClipboard(_ text: String) {
        try? FFIBridge.callVoid("platform.clipboard", ["setText": text])
    }

    public static func clipboardString() -> String? {
        let reply: ClipboardReply? = try? FFIBridge.call("platform.clipboard")
        return reply?.text
    }
}

public enum SelectionTarget {
    private struct TargetReply: Decodable {
        let target: DictationInsertionTarget?
    }

    public static func dictationSnapshot(pid: pid_t? = nil) -> DictationDestinationSnapshot {
        var params: [String: Any] = [:]
        if let pid { params["pid"] = Int(pid) }
        return (try? FFIBridge.callDict("selection.liveSnapshot", params)) ?? DictationDestinationSnapshot()
    }

    public static func dictationTarget(pid: pid_t? = nil) -> DictationInsertionTarget? {
        var params: [String: Any] = [:]
        if let pid { params["pid"] = Int(pid) }
        let reply: TargetReply? = try? FFIBridge.callDict("selection.liveTarget", params)
        return reply?.target
    }
}

private struct OptionGestureState: Codable, Sendable, Equatable {
    let keyCode: UInt16
    var held: Bool
    var blocked: Bool

    enum CodingKeys: String, CodingKey {
        case keyCode = "key_code"
        case held
        case blocked
    }
}

public struct OptionKeyGesture: Sendable {
    public enum Action: String, Codable, Sendable, Equatable {
        case press
        case release
        case cancel
    }

    private struct InitReply: Decodable { let state: OptionGestureState }
    private struct StepParams: Encodable {
        let op: String
        let state: OptionGestureState
        var eventType: UInt?
        var keyCode: Int?
        var flags: UInt?
        var momentumPhase: UInt?
    }
    private struct StepReply: Decodable {
        let state: OptionGestureState
        let action: Action?
    }

    public static let events: NSEvent.EventTypeMask = [
        .flagsChanged, .keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown, .scrollWheel
    ]

    public let keyCode: Int
    private var state: OptionGestureState

    public init(keyCode: Int, initialFlags: NSEvent.ModifierFlags = []) {
        self.keyCode = keyCode
        let reply: InitReply? = try? FFIBridge.callDict("shortcut.optionGesture", [
            "op": "init", "keyCode": keyCode, "initialFlags": initialFlags.rawValue
        ])
        self.state = reply?.state ?? OptionGestureState(keyCode: UInt16(clamping: keyCode), held: false, blocked: false)
    }

    private mutating func step(_ params: StepParams) -> Action? {
        guard let reply: StepReply = try? FFIBridge.call("shortcut.optionGesture", params: params) else {
            return nil
        }
        state = reply.state
        return reply.action
    }

    public mutating func flagsChanged(keyCode eventKey: Int, flags: NSEvent.ModifierFlags) -> Action? {
        step(StepParams(op: "flagsChanged", state: state, keyCode: eventKey, flags: flags.rawValue))
    }

    @discardableResult
    public mutating func cancel() -> Action? {
        step(StepParams(op: "cancel", state: state))
    }

    public mutating func handle(
        type: NSEvent.EventType,
        keyCode eventKey: Int,
        flags: NSEvent.ModifierFlags,
        momentumPhase: NSEvent.Phase = []
    ) -> Action? {
        step(StepParams(
            op: "handleEvent",
            state: state,
            eventType: type.rawValue,
            keyCode: eventKey,
            flags: flags.rawValue,
            momentumPhase: momentumPhase.rawValue
        ))
    }
}

public enum BridgeConfig {
    public static let teamID = "K2GT9Q4S6U"
    public static let appGroup = "K2GT9Q4S6U.tlm"
    public static let devAppGroup = "K2GT9Q4S6U.tlm.dev"
    public static let directDevBundleID = "com.wiltodelta.translatelikeme.dev"
    public static let masBundleID = "com.wiltodelta.translatelikeme.mas"
    public static let masDevBundleID = "com.wiltodelta.translatelikeme.mas.dev"
    public static let bridgeBundleID = "com.wiltodelta.translatelikeme.bridge"
    public static let bridgeDevBundleID = "com.wiltodelta.translatelikeme.bridge.dev"

    private struct PathReply: Decodable { let path: String }

    public static func defaultSocketURL(forBundleID bundleID: String? = Bundle.main.bundleIdentifier) -> URL {
        var params: [String: Any] = [:]
        if let bundleID { params["bundleId"] = bundleID }
        if let reply: PathReply = try? FFIBridge.callDict("bridge.defaultSocketPath", params) {
            return URL(fileURLWithPath: reply.path)
        }
        return FileManager.default.temporaryDirectory.appendingPathComponent("tlm-bridge.sock")
    }
}

private final class BridgeServerCallbackBox: @unchecked Sendable {
    let onCount: @Sendable (Int) -> Void
    init(_ onCount: @escaping @Sendable (Int) -> Void) { self.onCount = onCount }
}

private let bridgeServerCountTrampoline: TlmBridgeClientCountFn = { rawCtx, count in
    guard rawCtx != 0 else { return }
    let box = Unmanaged<BridgeServerCallbackBox>.fromOpaque(UnsafeMutableRawPointer(bitPattern: rawCtx)!)
        .takeUnretainedValue()
    box.onCount(count)
}

public final class BridgeHostServer {
    private var handle: UnsafeMutableRawPointer?
    private var callbackBox: Unmanaged<BridgeServerCallbackBox>?
    private let socketURL: URL
    private let sameUserOnly: Bool
    private let onClientCountChanged: @Sendable (Int) -> Void

    public init(
        socketURL: URL,
        sameUserOnly: Bool = false,
        onClientCountChanged: @escaping @Sendable (Int) -> Void
    ) {
        self.socketURL = socketURL
        self.sameUserOnly = sameUserOnly
        self.onClientCountChanged = onClientCountChanged
    }

    @discardableResult
    public func start() -> Bool {
        guard handle == nil else { return true }
        let retained = Unmanaged.passRetained(BridgeServerCallbackBox(onClientCountChanged))
        let ctx = UInt(bitPattern: retained.toOpaque())
        let ptr = socketURL.path.withCString { cPath in
            tlm_bridge_server_start(cPath, sameUserOnly, ctx, bridgeServerCountTrampoline)
        }
        guard let ptr else {
            retained.release()
            return false
        }
        callbackBox = retained
        handle = ptr
        return true
    }

    public func broadcastTrustIfChanged(_ trusted: Bool) {
        if let handle {
            tlm_bridge_server_broadcast_trust(handle, trusted)
        }
    }

    public func stop() {
        if let ptr = handle {
            handle = nil
            tlm_bridge_server_stop_and_free(ptr)
        }
        if let box = callbackBox {
            callbackBox = nil
            box.release()
        }
    }

    deinit { stop() }
}
