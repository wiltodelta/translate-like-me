import os
import SwiftUI

public extension Logger {
    // One subsystem for every log line: /usr/bin/log stream --predicate
    // 'subsystem == "com.wiltodelta.translatelikeme"'.
    static func app(_ category: String) -> Logger {
        Logger(subsystem: "com.wiltodelta.translatelikeme", category: category)
    }
}

public extension Color {
    // Secondary text the app draws, at 4.5:1 or more where `.secondary` is not
    // (CLAUDE.md, Interface; claude-config docs/macos-apps.md).
    static let secondaryText = Color.primary.opacity(0.66)
}

public enum ServiceLoginItem {
    private struct StatusReply: Decodable {
        let enabled: Bool
        let requiresApproval: Bool?
    }

    public static var isEnabled: Bool {
        let reply: StatusReply? = try? FFIBridge.call("platform.loginItem")
        return reply?.enabled ?? false
    }

    // Returns whether System Settings still requires manual user approval.
    public static func update(_ enabled: Bool) throws -> Bool {
        let reply: StatusReply = try FFIBridge.callDict("platform.loginItem", ["setEnabled": enabled])
        return reply.requiresApproval ?? false
    }
}
