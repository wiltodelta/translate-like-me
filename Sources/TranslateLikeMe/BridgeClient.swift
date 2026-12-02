import AppKit
import CTlmFFI
import Foundation
import Observation
import SwiftUI

private final class BridgeClientCallbackBox: @unchecked Sendable {
    weak var owner: BridgeClient?
    init(_ owner: BridgeClient) { self.owner = owner }
}

private final class BridgeClientHandleBox: @unchecked Sendable {
    let ptr: UnsafeMutableRawPointer
    init(_ ptr: UnsafeMutableRawPointer) { self.ptr = ptr }
    deinit {
        tlm_bridge_client_stop(ptr)
        tlm_bridge_client_free(ptr)
    }
}

private let bridgeClientStateTrampoline: TlmBridgeStateFn = { rawCtx, connected, trusted, rawVer in
    guard rawCtx != 0 else { return }
    let box = Unmanaged<BridgeClientCallbackBox>.fromOpaque(UnsafeMutableRawPointer(bitPattern: rawCtx)!)
        .takeUnretainedValue()
    let version = rawVer.map { String(cString: $0) }
    Task { @MainActor in
        box.owner?.applyState(connected: connected, trusted: trusted, version: version)
    }
}

private let bridgeClientOptionTrampoline: TlmBridgeOptionFn = { rawCtx, code in
    guard rawCtx != 0 else { return }
    let box = Unmanaged<BridgeClientCallbackBox>.fromOpaque(UnsafeMutableRawPointer(bitPattern: rawCtx)!)
        .takeUnretainedValue()
    let action: OptionKeyGesture.Action = switch code {
    case 0: .press
    case 1: .release
    default: .cancel
    }
    Task { @MainActor in
        box.owner?.onOptionAction?(action)
    }
}

@MainActor
@Observable
final class BridgeClient {
    enum ConnectionState: Equatable, Sendable {
        case disconnected
        case connected(accessibilityTrusted: Bool, version: String)
    }

    static let shared = BridgeClient()

    private(set) var state: ConnectionState = .disconnected

    var isConnected: Bool {
        if case .connected = state { return true }
        return false
    }

    var isAccessibilityTrusted: Bool {
        if case .connected(let trusted, _) = state { return trusted }
        return false
    }

    var bridgeVersion: String? {
        if case .connected(_, let version) = state { return version }
        return nil
    }

    var canInsertDirectly: Bool { isAccessibilityTrusted }

    @ObservationIgnored private var handleBox: BridgeClientHandleBox?
    @ObservationIgnored private let explicitSocketURL: URL?
    @ObservationIgnored private let sameUserOnly: Bool
    @ObservationIgnored private let readClipboardText: @MainActor () -> String?
    @ObservationIgnored var onAvailabilityChanged: (@MainActor () -> Void)?
    @ObservationIgnored var onOptionAction: (@MainActor (OptionKeyGesture.Action) -> Void)?

    var rawHandle: UnsafeMutableRawPointer? { handleBox?.ptr }

    init(
        socketURL: URL? = nil,
        sameUserOnly: Bool = false,
        autoStart: Bool = false,
        readClipboardText: @escaping @MainActor () -> String? = { SelectionService.clipboardString() }
    ) {
        self.explicitSocketURL = socketURL
        self.sameUserOnly = sameUserOnly
        self.readClipboardText = readClipboardText
        if autoStart { startTransport() }
    }

    func startIfNeeded() {
        guard AppEdition.current == .appStore else { return }
        startTransport()
    }

    func ensureHandle() -> UnsafeMutableRawPointer? {
        if let ptr = handleBox?.ptr { return ptr }
        let url = explicitSocketURL ?? BridgeConfig.defaultSocketURL()
        let retained = Unmanaged.passRetained(BridgeClientCallbackBox(self))
        let ctx = UInt(bitPattern: retained.toOpaque())
        let ptr = url.path.withCString { cPath in
            tlm_bridge_client_create(
                cPath, sameUserOnly, ctx,
                bridgeClientStateTrampoline, bridgeClientOptionTrampoline, ffiReleaseObjectTrampoline
            )
        }
        guard let ptr else { return nil }
        handleBox = BridgeClientHandleBox(ptr)
        return ptr
    }

    private func startTransport() {
        if let ptr = ensureHandle() {
            tlm_bridge_client_start(ptr)
        }
    }

    func stop() {
        if let ptr = rawHandle {
            tlm_bridge_client_stop(ptr)
        }
        state = .disconnected
    }

    func openBridgeApp() {
        struct Reply: Decodable { let opened: Bool }
        _ = try? FFIBridge.call("bridge.openApp") as Reply
    }

    func setOptionHoldKey(_ keyCode: Int?) {
        guard canInsertDirectly, let ptr = rawHandle else { return }
        tlm_bridge_client_set_option_key(ptr, keyCode != nil, Int32(keyCode ?? 0))
    }

    func setOutputMuted(_ muted: Bool) {
        guard isConnected, let ptr = rawHandle else { return }
        tlm_bridge_client_set_muted(ptr, muted)
    }

    func fetchDictationSnapshot() async -> DictationDestinationSnapshot {
        guard canInsertDirectly, let ptr = rawHandle else {
            return DictationDestinationSnapshot(appName: NSWorkspace.shared.frontmostApplication?.localizedName)
        }
        let addr = UInt(bitPattern: ptr)
        return await Task.detached(priority: .userInitiated) {
            guard let raw = tlm_bridge_client_snapshot_json(UnsafeMutableRawPointer(bitPattern: addr)) else {
                return DictationDestinationSnapshot()
            }
            defer { tlm_string_free(raw) }
            let data = Data(String(cString: raw).utf8)
            return (try? JSONDecoder().decode(DictationDestinationSnapshot.self, from: data))
                ?? DictationDestinationSnapshot()
        }.value
    }

    func runSelection(
        recordResult: @escaping @Sendable (String) async -> Void,
        transform: SelectionTransform
    ) async throws -> SelectionOutcome {
        if canInsertDirectly, let ptr = rawHandle {
            return try await runBridgedSelection(
                addr: UInt(bitPattern: ptr), recordResult: recordResult, transform: transform
            )
        }
        return try await runClipboardFallback(recordResult: recordResult, transform: transform)
    }

    func deliverDictation(
        _ text: String,
        vocabulary: DictationVocabulary,
        languageIdentifiers: [String]
    ) async throws -> Bool {
        guard canInsertDirectly, let ptr = rawHandle else { return false }
        let addr = UInt(bitPattern: ptr)
        let langsData = (try? JSONEncoder().encode(languageIdentifiers)) ?? Data("[]".utf8)
        let langsJSON = String(data: langsData, encoding: .utf8) ?? "[]"
        let vocabRaw = vocabulary.rawSource
        let reply = try await FFIBridge.runCancellableCompletion { ctx, doneCb in
            let handle = UnsafeMutableRawPointer(bitPattern: addr)
            return text.withCString { cText in
                vocabRaw.withCString { cVocab in
                    langsJSON.withCString { cLangs in
                        tlm_bridge_client_deliver_dictation_async(handle, cText, cVocab, cLangs, ctx, doneCb)
                    }
                }
            }
        }
        if reply["cancelled"] as? Bool == true { throw CancellationError() }
        return reply["delivered"] as? Bool == true
    }

    private func runBridgedSelection(
        addr: UInt,
        recordResult: @escaping @Sendable (String) async -> Void,
        transform: SelectionTransform
    ) async throws -> SelectionOutcome {
        let started: (id: String, text: String)? = await Task.detached(priority: .userInitiated) {
            var idPtr: UnsafeMutablePointer<CChar>?
            var textPtr: UnsafeMutablePointer<CChar>?
            let ok = tlm_bridge_client_begin_selection(UnsafeMutableRawPointer(bitPattern: addr), &idPtr, &textPtr)
            defer {
                if let idPtr { tlm_string_free(idPtr) }
                if let textPtr { tlm_string_free(textPtr) }
            }
            guard ok, let idPtr, let textPtr else { return nil }
            return (String(cString: idPtr), String(cString: textPtr))
        }.value
        guard let started else { return .noSelection }
        let selectionID = started.id
        do {
            let result = try await transform(started.text)
            try Task.checkCancellation()
            await recordResult(result)
            let reply = try await FFIBridge.runCancellableCompletion { ctx, doneCb in
                let handle = UnsafeMutableRawPointer(bitPattern: addr)
                return selectionID.withCString { cID in
                    result.withCString { cRep in
                        tlm_bridge_client_finish_selection_async(handle, cID, cRep, ctx, doneCb)
                    }
                }
            }
            if reply["cancelled"] as? Bool == true { throw CancellationError() }
            return (reply["delivered"] as? Bool == true) ? .pasted : .result(result)
        } catch {
            let handle = UnsafeMutableRawPointer(bitPattern: addr)
            selectionID.withCString { cID in
                tlm_bridge_client_abort_selection(handle, cID)
            }
            throw error
        }
    }

    private func runClipboardFallback(
        recordResult: @escaping @Sendable (String) async -> Void,
        transform: SelectionTransform
    ) async throws -> SelectionOutcome {
        guard let copied = readClipboardText(),
              !copied.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return .emptyClipboard
        }
        let result = try await transform(copied)
        try Task.checkCancellation()
        await recordResult(result)
        return .result(result)
    }

    fileprivate func applyState(connected: Bool, trusted: Bool, version: String?) {
        let previousDirect = canInsertDirectly
        state = connected
            ? .connected(accessibilityTrusted: trusted, version: version ?? "dev")
            : .disconnected
        if previousDirect != canInsertDirectly {
            onAvailabilityChanged?()
        }
    }
}

struct BridgeIntegrationSection: View {
    let bridge: BridgeClient

    var body: some View {
        Section {
            LabeledContent("Direct insertion") {
                if bridge.isAccessibilityTrusted {
                    Text("Connected")
                        .foregroundStyle(Color.secondaryText)
                } else {
                    HStack(spacing: 8) {
                        Text("Needs Accessibility")
                            .foregroundStyle(Color.secondaryText)
                        Button("Open Bridge…") { bridge.openBridgeApp() }
                    }
                }
            }
        } header: {
            Text("System integration")
        }
    }
}
