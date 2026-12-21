import Carbon

// A nonactivating panel cannot receive Escape in the responder chain. Register
// only that key, only while the panel is visible, without monitoring other input.
final class PopupEscapeShortcut {
    private static let signature: OSType = 0x544c4d50 // TLMP
    private var handler: EventHandlerRef?
    private var hotKey: EventHotKeyRef?
    private let dismiss: @MainActor () -> Void

    @MainActor
    init?(dismiss: @escaping @MainActor () -> Void) {
        self.dismiss = dismiss
        let target = GetApplicationEventTarget()
        var eventType = EventTypeSpec(
            eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed)
        )
        let status = InstallEventHandler(target, { _, event, context in
            var key = EventHotKeyID()
            let status = GetEventParameter(
                event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                nil, MemoryLayout<EventHotKeyID>.size, nil, &key
            )
            guard status == noErr, key.signature == PopupEscapeShortcut.signature, let context else {
                return OSStatus(eventNotHandledErr)
            }
            let shortcut = Unmanaged<PopupEscapeShortcut>.fromOpaque(context).takeUnretainedValue()
            MainActor.assumeIsolated { shortcut.dismiss() }
            return noErr
        }, 1, &eventType, Unmanaged.passUnretained(self).toOpaque(), &handler)
        guard status == noErr,
              RegisterEventHotKey(UInt32(kVK_Escape), 0, EventHotKeyID(signature: Self.signature, id: 1),
                                  target, 0, &hotKey) == noErr else { return nil }
    }

    deinit {
        if let hotKey { UnregisterEventHotKey(hotKey) }
        if let handler { RemoveEventHandler(handler) }
    }
}
