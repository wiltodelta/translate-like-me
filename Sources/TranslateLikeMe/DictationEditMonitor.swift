import AppKit
import ApplicationServices

// The text before and after the insertion identify one span in one field.
struct DictationEditSpan {
    let prefix: String
    let suffix: String

    func replacement(in value: String) -> String? {
        guard let endOfPrefix = value.utf16.index(value.utf16.startIndex,
                                                offsetBy: prefix.utf16.count, limitedBy: value.utf16.endIndex),
              let startOfSuffix = value.utf16.index(value.utf16.endIndex,
                                                  offsetBy: -suffix.utf16.count, limitedBy: value.utf16.startIndex),
              endOfPrefix <= startOfSuffix,
              value.utf16.starts(with: prefix.utf16),
              value.utf16.suffix(suffix.utf16.count).elementsEqual(suffix.utf16),
              let start = String.Index(endOfPrefix, within: value),
              let end = String.Index(startOfSuffix, within: value) else { return nil }
        return String(value[start..<end]).trimmingCharacters(in: .whitespaces)
    }

    func correction(from written: String?, for result: DictationResult) -> String? {
        guard let written, !written.hasPrefix(result.text), !written.hasSuffix(result.text),
              DictationCorrections.key(for: written) != DictationCorrections.key(for: result.text)
        else { return nil }
        return DictationCorrections.selectedCorrection(written, for: result)
    }
}

@MainActor
final class DictationEditMonitor {
    static let shared = DictationEditMonitor()
    private var observation: Task<Void, Never>?

    struct Destination {
        let pid: pid_t
        let element: AXUIElement
        let span: DictationEditSpan
    }

    func stop() {
        observation?.cancel()
        observation = nil
    }

    func destination() -> Destination? {
        guard AXIsProcessTrusted(), let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier,
              pid != ProcessInfo.processInfo.processIdentifier, let element = focusedField(pid),
              let role = attribute(element, kAXRoleAttribute) as? String,
              role == kAXTextAreaRole || role == kAXTextFieldRole,
              isNonsecure(element),
              let value = fieldValue(element),
              let selection = attribute(element, kAXSelectedTextRangeAttribute),
              CFGetTypeID(selection) == AXValueGetTypeID() else { return nil }
        var range = CFRange()
        // swiftlint:disable:next force_cast
        let selectedRange = selection as! AXValue
        let count = value.utf16.count
        guard AXValueGetValue(selectedRange, .cfRange, &range),
              (0...count).contains(range.location),
              (0...(count - range.location)).contains(range.length),
              let bounds = Range(NSRange(location: range.location, length: range.length), in: value)
        else { return nil }
        return Destination(pid: pid, element: element, span: DictationEditSpan(
            prefix: String(value[..<bounds.lowerBound]), suffix: String(value[bounds.upperBound...])
        ))
    }

    func observe(_ destination: Destination, result: DictationResult) {
        guard let inserted = currentValue(at: destination),
              let displayed = destination.span.replacement(in: inserted),
              DictationCorrections.key(for: displayed) == DictationCorrections.key(for: result.text)
        else { return }
        let span = destination.span
        let displayedResult = DictationResult(recognized: result.recognized, text: displayed, correctable: true)
        observation = Task {
            let clock = ContinuousClock()
            let deadline = clock.now + .seconds(20)
            var lastValue = inserted
            var changedAt = clock.now
            var candidate: String?
            while clock.now < deadline {
                try? await Task.sleep(for: .milliseconds(350))
                guard !Task.isCancelled, let value = currentValue(at: destination) else { return }
                if value != lastValue {
                    guard let phrase = span.replacement(in: value) else { return }
                    // Typing additional text is normal continuation, not a correction.
                    if phrase != displayed && (phrase.hasPrefix(displayed) || phrase.hasSuffix(displayed)) {
                        return
                    }
                    candidate = span.correction(from: phrase, for: displayedResult)
                    lastValue = value
                    changedAt = clock.now
                }
                if let candidate, clock.now - changedAt >= .milliseconds(750) {
                    PopupController.shared.suggestDictationCorrection(displayedResult, written: candidate)
                    return
                }
            }
        }
    }

    private func currentValue(at destination: Destination) -> String? {
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == destination.pid,
              let focused = focusedField(destination.pid), CFEqual(focused, destination.element)
        else { return nil }
        return fieldValue(destination.element)
    }

    private func focusedField(_ pid: pid_t) -> AXUIElement? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.08)
        guard let focused = attribute(app, kAXFocusedUIElementAttribute),
              CFGetTypeID(focused) == AXUIElementGetTypeID() else { return nil }
        // swiftlint:disable:next force_cast
        let element = focused as! AXUIElement
        AXUIElementSetMessagingTimeout(element, 0.08)
        return element
    }

    private func fieldValue(_ element: AXUIElement) -> String? {
        guard let value = attribute(element, kAXValueAttribute) as? String, value.utf16.count <= 16_384,
              !value.contains("\u{FFFC}") else { return nil }
        return value
    }

    private func isNonsecure(_ element: AXUIElement) -> Bool {
        var subrole: CFTypeRef?
        switch AXUIElementCopyAttributeValue(element, kAXSubroleAttribute as CFString, &subrole) {
        case .success: return (subrole as? String) != kAXSecureTextFieldSubrole
        case .attributeUnsupported, .noValue: return true
        default: return false
        }
    }

    private func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
        var value: CFTypeRef?
        return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
    }
}
