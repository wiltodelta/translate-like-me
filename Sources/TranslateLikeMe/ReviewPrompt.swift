import AppKit
import Foundation
import os
import StoreKit

private let log = Logger.app("review")

/// Decides when the Mac App Store edition should ask macOS to show a rating prompt.
/// Runs only when Settings is opened so background hotkeys never steal focus.
@MainActor
enum ReviewPrompt {
    static let threshold = 5
    static let cooldown: TimeInterval = 90 * 24 * 60 * 60

    private static let countKey = "reviewPromptCompletedActions"
    private static let lastVersionKey = "reviewPromptLastVersion"
    private static let lastDateKey = "reviewPromptLastDate"
    private static let previewKeys = [
        "dictationPreview", "lastResultsPreview", "activityPreview", "resultPopupPreview"
    ]

    static var currentVersion: String {
        Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? ""
    }

    static var isLaunchPreview: Bool {
        previewKeys.contains { UserDefaults.standard.string(forKey: $0) != nil }
    }

    static func recordCompletedAction(
        defaults: UserDefaults = .standard,
        edition: AppEdition = .current
    ) {
        guard edition == .appStore else { return }
        let completed = defaults.integer(forKey: countKey)
        guard completed < threshold else { return }
        defaults.set(completed + 1, forKey: countKey)
    }

    @discardableResult
    static func requestIfEligible(
        in viewController: NSViewController,
        defaults: UserDefaults = .standard,
        edition: AppEdition = .current,
        version: String = currentVersion,
        now: Date = Date(),
        isPreview: Bool = isLaunchPreview,
        requestReview: (NSViewController) -> Void = { AppStore.requestReview(in: $0) }
    ) -> Bool {
        guard edition == .appStore, !isPreview, !version.isEmpty else { return false }
        let completed = defaults.integer(forKey: countKey)
        guard completed >= threshold else { return false }
        if defaults.string(forKey: lastVersionKey) == version { return false }
        if let lastDate = defaults.object(forKey: lastDateKey) as? Date,
           now.timeIntervalSince(lastDate) < cooldown {
            return false
        }

        defaults.set(version, forKey: lastVersionKey)
        defaults.set(now, forKey: lastDateKey)
        log.info("Requesting App Store review for version \(version, privacy: .public)")
        requestReview(viewController)
        return true
    }
}
