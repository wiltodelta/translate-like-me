import AppKit
import Carbon

enum Shortcut {
    private struct MenuEquivalentDTO: Decodable {
        let key: String
        let flags: UInt64
    }
    private struct InfoReply: Decodable {
        let isOptionOnly: Bool
        let modifierPrefix: String
        let fixedKeyLabel: String?
        let nseventFlags: UInt64
        let menuEquivalent: MenuEquivalentDTO?
    }
    private struct ModsReply: Decodable {
        let modifiers: UInt32
    }

    private static func info(keyCode: Int, modifiers: Int) -> InfoReply? {
        try? FFIBridge.callDict("shortcut.info", ["keyCode": keyCode, "modifiers": modifiers])
    }

    static func carbonModifiers(from flags: NSEvent.ModifierFlags) -> UInt32 {
        let reply: ModsReply? = try? FFIBridge.callDict("shortcut.carbonModifiers", ["flags": flags.rawValue])
        return reply?.modifiers ?? 0
    }

    static func display(keyCode: Int, modifiers: Int) -> String {
        let queried = info(keyCode: keyCode, modifiers: modifiers)
        if queried?.isOptionOnly == true {
            return keyCode == 58 ? String(localized: "Left Option", comment: "Key name")
                : String(localized: "Right Option", comment: "Key name")
        }
        let prefix = queried?.modifierPrefix ?? ""
        return prefix + keyName(keyCode, fixedLabel: queried?.fixedKeyLabel)
    }

    static func display(_ combo: KeyCombo) -> String {
        display(keyCode: combo.keyCode, modifiers: combo.modifiers)
    }

    static func isOptionOnly(_ combo: KeyCombo) -> Bool {
        info(keyCode: combo.keyCode, modifiers: combo.modifiers)?.isOptionOnly ?? false
    }

    static func menuKeyEquivalent(_ combo: KeyCombo) -> (key: String, flags: NSEvent.ModifierFlags)? {
        menuKeyEquivalent(keyCode: combo.keyCode, modifiers: combo.modifiers)
    }

    static func keyName(_ code: Int, fixedLabel: String? = nil) -> String {
        switch code {
        case 49: String(localized: "Space", comment: "Key name")
        case 36: String(localized: "Return", comment: "Key name")
        case 48: String(localized: "Tab", comment: "Key name")
        case 51: String(localized: "Delete", comment: "Key name")
        case 53: String(localized: "Esc", comment: "Key name")
        default:
            fixedLabel
                ?? info(keyCode: code, modifiers: 0)?.fixedKeyLabel
                ?? String(localized: "Key \(code)", comment: "An unnamed key, by its key code")
        }
    }

    static func menuKeyEquivalent(keyCode: Int, modifiers: Int) -> (key: String, flags: NSEvent.ModifierFlags)? {
        guard let menu = info(keyCode: keyCode, modifiers: modifiers)?.menuEquivalent else { return nil }
        return (menu.key, NSEvent.ModifierFlags(rawValue: UInt(menu.flags)))
    }

    static func modifierFlags(fromCarbon modifiers: Int) -> NSEvent.ModifierFlags {
        let raw = info(keyCode: 0, modifiers: modifiers)?.nseventFlags ?? 0
        return NSEvent.ModifierFlags(rawValue: UInt(raw))
    }
}
