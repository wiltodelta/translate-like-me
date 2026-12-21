import AppKit
import SwiftUI
import Observation

@MainActor
@Observable
final class PopupModel {
    var header: String = ""
    var body: String = ""
    // Optional trailing action (e.g. "Open Settings" on a limit error). Set and
    // cleared as one value so the title and handler cannot drift apart.
    var action: (title: String, handler: () -> Void)?
    // The body is taller than the capped popup, so part of it is below the fold.
    var overflows = false
    var resultKind: PopupController.ResultKind?
    var correction: PopupController.Correction?
    var copied = false
    var resultID = UUID()
}

// A floating, cursor-anchored popup for errors and for a translation that could
// not replace a selection. An opaque semantic backing keeps text readable
// across the full Liquid Glass tint range and arbitrary desktop content.
struct PopupView: View {
    let model: PopupModel
    let close: () -> Void

    var body: some View {
        if let kind = model.resultKind {
            ResultPopupView(model: model, kind: kind, close: close)
        } else if let correction = model.correction {
            CorrectionPopupView(correction: correction, action: model.action, close: close)
        } else {
            message
        }
    }

    private var message: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(model.header)
                .font(.caption.weight(.semibold))
                .foregroundStyle(Color.secondaryText)
            // A capped popup scrolls; with overlay scrollers hidden until scrolled, a
            // long translation read as complete at its seventh paragraph. The last
            // lines fade out when more is below (UX-T05).
            ScrollView {
                Text(model.body)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .mask {
                LinearGradient(
                    stops: [.init(color: .black, location: 0),
                            .init(color: .black, location: model.overflows ? 0.82 : 1),
                            .init(color: .black.opacity(model.overflows ? 0.15 : 1), location: 1)],
                    startPoint: .top, endPoint: .bottom)
            }
            if let action = model.action {
                Button(action: action.handler) {
                    Text(action.title).primaryActionText()
                }
                    .buttonStyle(.borderedProminent)
                    .primaryActionTint()
                    .controlSize(.small)
                    .accessibilityIdentifier("popup-action")
                    // The panel never becomes key (it must not take focus from the
                    // app being translated in), and an inactive window draws a
                    // prominent button gray: keep the one action looking like one.
                    .environment(\.appearsActive, true)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Color(nsColor: .windowBackgroundColor),
                    in: RoundedRectangle(cornerRadius: 20, style: .continuous))
    }
}

// A panel that can show without stealing focus from the app you're translating in.
private final class PopupPanel: NSPanel {
    override var canBecomeKey: Bool { false }
}

@MainActor
final class PopupController {
    static let shared = PopupController()

    let model = PopupModel()
    private let showsWindow: Bool
    private let openURL: @MainActor (URL) -> Void
    private let copyText: @MainActor (String) -> Void
    private var panel: PopupPanel?
    private var clickMonitor: Any?
    private var escapeShortcut: PopupEscapeShortcut?
    private var dismissalTask: Task<Void, Never>?

    private let width: CGFloat = 460
    private let maxHeight: CGFloat = 520
    // Vertical chrome around the body text, without / with the action row.
    private let bodyChrome: CGFloat = 44
    private let bodyChromeWithAction: CGFloat = 80

    init(showsWindow: Bool = true,
         openURL: @escaping @MainActor (URL) -> Void = { NSWorkspace.shared.open($0) },
         copyText: @escaping @MainActor (String) -> Void = { SelectionService.copyToClipboard($0) }) {
        self.showsWindow = showsWindow
        self.openURL = openURL
        self.copyText = copyText
    }

    func showError(_ message: String) {
        model.header = String(localized: "Error", comment: "Popup header")
        model.body = message
        model.action = nil
        present()
    }

    func showEmptyClipboardHelp() {
        model.header = String(localized: "Shortcut needs copied text", comment: "Popup header")
        model.body = String(localized: "Copy text first (⌘C) or use Services from the context menu.")
        model.action = (String(localized: "Replacing Text in Place"), { [weak self] in
            guard let self else { return }
            self.hide()
            self.openURL(AppEdition.supportURL)
        })
        present()
    }

    // A dedicated presentation for exhausted engine limits: the reset time
    // from the engine, plus a direct route to Settings where the engine can
    // be switched to the other provider or auth mode.
    func showLimitReached(_ message: String) {
        model.header = String(localized: "Limit reached", comment: "Popup header")
        model.body = message + "\n\n" + String(localized: "Switch engines in Settings, or wait for the limit to reset.")
        model.action = (String(localized: "Open Settings"), { [weak self] in
            self?.hide()
            NotificationCenter.default.post(name: .openSettings, object: nil)
        })
        present()
    }

    // What a result is, for the popup's header: whole sentences, since many
    // languages agree the verb ("copied") with the noun.
    enum ResultKind: CaseIterable, Hashable, Sendable {
        case translation
        case message
        case dictation

        var copyTitle: String {
            switch self {
            case .translation: String(localized: "Translation")
            case .message: String(localized: "Rewrite")
            case .dictation: String(localized: "Dictation")
            }
        }

        var header: String {
            switch self {
            case .translation: String(localized: "Translation result")
            case .message: String(localized: "Rewrite result")
            case .dictation: String(localized: "Dictation result")
            }
        }

        var symbol: String {
            switch self {
            case .translation: "character.bubble"
            case .message: "square.and.pencil"
            case .dictation: "waveform"
            }
        }
    }

    // Skipped insertion leaves the clipboard as the user had it; Copy is an
    // explicit user action.
    func showResult(_ text: String, kind: ResultKind) {
        model.body = text
        model.action = (String(localized: "Copy", comment: "Button that copies the result"), { [weak self] in
            self?.copyText(text)
            self?.model.copied = true
        })
        present(result: kind)
    }

    enum Correction: Equatable {
        case review(recognized: String, written: String, automatic: Bool)
        case saved
    }

    func suggestDictationCorrection(_ result: DictationResult, written: String) {
        guard panel?.isVisible != true else { return }
        showDictationCorrection(result, written: written, automatic: true)
    }

    func dismissAutomaticCorrection() {
        if case .review(_, _, true) = model.correction { hide() }
    }

    func showDictationCorrection(_ result: DictationResult, written: String, automatic: Bool = false) {
        let correction = Correction.review(recognized: automatic ? result.text : result.recognized,
                                           written: written, automatic: automatic)
        model.action = (String(localized: "Remember Correction"), { [weak self] in
            guard let self, self.model.correction == correction else { return }
            DictationCorrectionStore.shared.remember(written, for: result)
            self.model.action = nil
            self.present(correction: .saved)
            self.dismissAfter(.seconds(3))
        })
        present(correction: correction)
        if automatic { dismissAfter(.seconds(10)) }
    }

    private func dismissAfter(_ delay: Duration) {
        guard showsWindow else { return }
        dismissalTask = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            self?.hide()
        }
    }

    func hide() {
        escapeShortcut = nil
        dismissalTask?.cancel()
        dismissalTask = nil
        if model.correction != nil {
            model.action = nil
            model.correction = nil
        }
        if let clickMonitor {
            NSEvent.removeMonitor(clickMonitor)
            self.clickMonitor = nil
        }
        panel?.orderOut(nil)
    }

    private func present(result: ResultKind? = nil, correction: Correction? = nil) {
        dismissalTask?.cancel()
        dismissalTask = nil
        model.resultKind = result
        model.correction = correction
        if result != nil { model.resultID = UUID() }
        model.copied = false
        guard showsWindow else { return }
        let panel = ensurePanel()
        let mouse = NSEvent.mouseLocation
        let visibleFrame = (NSScreen.screens.first { $0.frame.contains(mouse) } ?? NSScreen.main)?.visibleFrame
        let preferredWidth = result == nil && correction == nil ? width : ResultPopupView.preferredWidth
        let panelWidth = min(preferredWidth, (visibleFrame?.width ?? preferredWidth + 16) - 16)
        let heightLimit = min(maxHeight, (visibleFrame?.height ?? maxHeight + 16) - 16)
        let naturalHeight: CGFloat
        switch correction {
        case .review(let recognized, let written, _):
            naturalHeight = CorrectionPopupView.reviewChrome
                + measuredBodyHeight(recognized, width: panelWidth, result: true)
                + measuredBodyHeight(written, width: panelWidth, result: true)
        case .saved:
            naturalHeight = CorrectionPopupView.savedHeight
        case nil:
            let chrome = result == nil ? (model.action == nil ? bodyChrome : bodyChromeWithAction)
                : ResultPopupView.chromeHeight
            naturalHeight = measuredBodyHeight(model.body, width: panelWidth, result: result != nil) + chrome
        }
        // Only as tall as the content (HIG Popovers: "Avoid making a popover too
        // big"), capped so a long translation scrolls.
        let total = min(naturalHeight, heightLimit)
        model.overflows = naturalHeight > heightLimit
        let previousFrame = panel.frame
        panel.setContentSize(NSSize(width: panelWidth, height: total))

        if correction == .saved {
            panel.setFrameTopLeftPoint(NSPoint(x: previousFrame.minX, y: previousFrame.maxY))
        } else if case .review(_, _, true) = correction, let visibleFrame {
            panel.setFrameOrigin(NSPoint(x: visibleFrame.midX - panelWidth / 2, y: visibleFrame.minY + 24))
        } else {
            position(panel, near: mouse, in: visibleFrame)
        }
        panel.orderFrontRegardless()
        installClickMonitor()
        if result != nil || correction != nil {
            if escapeShortcut == nil {
                escapeShortcut = PopupEscapeShortcut { [weak self] in self?.hide() }
            }
        } else {
            escapeShortcut = nil
        }
    }

    private func ensurePanel() -> PopupPanel {
        if let panel { return panel }

        let panel = PopupPanel(
            contentRect: NSRect(x: 0, y: 0, width: width, height: 120),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        panel.isFloatingPanel = true
        panel.level = .floating
        panel.hidesOnDeactivate = false
        panel.backgroundColor = .clear
        panel.isMovableByWindowBackground = true

        let hosting = NSHostingView(rootView: PopupView(model: model, close: { [weak self] in self?.hide() }))
        hosting.autoresizingMask = [.width, .height]
        hosting.frame = panel.contentView?.bounds ?? .zero
        panel.contentView = hosting

        self.panel = panel
        return panel
    }

    private func measuredBodyHeight(_ text: String, width: CGFloat, result: Bool) -> CGFloat {
        let font = NSFont.systemFont(ofSize: result ? ResultPopupView.textSize : NSFont.systemFontSize)
        let inset = result ? 2 * (ResultPopupView.panelPadding + ResultPopupView.bodyPadding) : 24
        let bounds = (text as NSString).boundingRect(
            with: NSSize(width: width - inset, height: .greatestFiniteMagnitude),
            options: [.usesLineFragmentOrigin, .usesFontLeading],
            attributes: [.font: font]
        )
        return ceil(bounds.height)
    }

    private func position(_ panel: NSPanel, near mouse: NSPoint, in visibleFrame: NSRect?) {
        let size = panel.frame.size
        var origin = NSPoint(x: mouse.x + 12, y: mouse.y - size.height - 12)

        if let visible = visibleFrame {
            if origin.x + size.width > visible.maxX { origin.x = visible.maxX - size.width - 8 }
            if origin.x < visible.minX { origin.x = visible.minX + 8 }
            if origin.y < visible.minY { origin.y = mouse.y + 12 }
            if origin.y + size.height > visible.maxY { origin.y = visible.maxY - size.height - 8 }
        }
        panel.setFrameOrigin(origin)
    }

    private func installClickMonitor() {
        if clickMonitor != nil { return }
        clickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
            Task { @MainActor in self?.hide() }
        }
    }
}
