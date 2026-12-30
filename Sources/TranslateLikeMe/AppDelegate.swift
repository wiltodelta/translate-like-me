import AppKit
import SwiftUI
import ApplicationServices

// Owns the AppKit pieces: the status-bar item and its menu (StatusMenu), global
// hotkeys (Carbon), the Accessibility prompt, and the onboarding and settings
// windows.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {

    private var statusItem: NSStatusItem!
    private let statusMenu = StatusMenu()
    // One model for both windows, so an edit in one shows in the other.
    private lazy var store = SettingsStore(localConfigurationChanged: { LocalPreparation.refreshSelected() })
    private var settingsWindow: NSWindow?
    private var settingsTabs: SettingsTabViewController?
    private var onboardingWindow: NSWindow?
    private var correctionWindow: NSWindow?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
        // Before anything reads the pairs, and before the first-run flag below,
        // which the migration reads as "an earlier version ran here".
        Settings.bootstrap()

        // Launch-only synthetic results for native captures; never read user text.
        if Bundle.main.bundleIdentifier == "com.wiltodelta.translatelikeme.dev",
           let preview = UserDefaults.standard.string(forKey: "lastResultsPreview") {
            LastResults.shared.record("The translation is ready.", kind: .translation)
            if preview == "all" {
                LastResults.shared.record("The rewritten message is ready.", kind: .message)
                LastResults.shared.record("These are spoken notes.", kind: .dictation)
            } else if preview == "correction" {
                DictationController.shared.previewCorrection(
                    DictationResult(recognized: "Комет и пуш.", text: "Комет и пуш.", correctable: true)
                )
            }
        }
        setUpStatusItem()

        // Swap the icon when a translation starts or finishes.
        NotificationCenter.default.addObserver(
            forName: .translationActivityChanged, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.updateStatusItem() }
        }

        // Posted by the status menu and the popup's Open Settings action.
        NotificationCenter.default.addObserver(
            forName: .openSettings, object: nil, queue: .main
        ) { [weak self] note in
            let pane = note.object as? SettingsPane
            MainActor.assumeIsolated { self?.showSettings(pane: pane) }
        }
        observeLastDictationCommand()

        NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.willSleepNotification, object: nil, queue: .main
        ) { _ in
            MainActor.assumeIsolated { DictationController.shared.systemWillSleep() }
        }
        NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification, object: nil, queue: .main
        ) { _ in
            MainActor.assumeIsolated { DictationController.shared.systemDidWake() }
        }
        // Render enabled settings for native capture without loading a model or
        // requesting microphone access. This launch-only fixture never records.
        let dictationPreview = UserDefaults.standard.string(forKey: "dictationPreview")
        configureSystemIntegration()
        restoreLocalModels(preview: dictationPreview)
        registerHotKeys()
        if Settings.didCompleteFirstRun && AppEdition.current.requiresOwnAccessibility {
            ensureAccessibilityPermission()
        }
        showOnboardingOnFirstRun()
        AppUpdater.shared.start()
        applyLaunchPreviews(dictationPreview: dictationPreview)
    }

    private func configureSystemIntegration() {
        NSApp.servicesProvider = SystemServicesProvider.shared
        guard AppEdition.current == .appStore else { return }
        BridgeClient.shared.onAvailabilityChanged = { HotKeyManager.shared.reload() }
        BridgeClient.shared.onOptionAction = { HotKeyManager.shared.handleBridgeOptionAction($0) }
        BridgeClient.shared.startIfNeeded()
    }

    private func applyLaunchPreviews(dictationPreview: String?) {
        if Bundle.main.bundleIdentifier == "com.wiltodelta.translatelikeme.dev",
           let preview = UserDefaults.standard.string(forKey: "activityPreview") {
            ActivityIndicator.translation.show(kind: preview == "rewrite" ? .message : .translation) {
                ActivityIndicator.translation.hide()
            }
            if preview == "polishing" { ActivityIndicator.translation.showPolishing() }
        }
        if Bundle.main.bundleIdentifier == "com.wiltodelta.translatelikeme.dev",
           let preview = UserDefaults.standard.string(forKey: "resultPopupPreview") {
            previewPopup(preview)
        }
        previewAutomaticCorrection()
        if let preview = dictationPreview, preview != "settings" {
            let phase: DictationSession.Phase = switch preview {
            case "preparing": .preparing
            case "recording": .recording
            default: .recognizing
            }
            DictationIndicator.shared.preview(phase)
        }
    }

    private func previewPopup(_ preview: String) {
        switch preview {
        case "error":
            PopupController.shared.showError(LocalModelError.notDownloaded(.gemma4E2B).localizedDescription,
                                             settings: .translation)
            return
        case "limit":
            PopupController.shared.showLimitReached("Usage limit reached. Resets at 18:00.")
            return
        default: break
        }
        let kind: PopupController.ResultKind = switch preview {
        case "translation": .translation
        case "rewrite": .message
        default: .dictation
        }
        let sample = "Коммит готов. Проверь, пожалуйста, тесты и отправь изменения в основную ветку."
        let text = preview == "long" ? Array(repeating: sample, count: 30).joined(separator: "\n\n") : sample
        PopupController.shared.showResult(text, kind: kind)
    }

    private func restoreLocalModels(preview: String?) {
        if preview != "settings" { DictationController.shared.restore() }
        if preview == nil {
            LocalPreparation.refreshSelected()
            LocalModelDownloads.shared.resumeUpdates()
            DictationModelDownloads.shared.resumeUpdates(controller: .shared)
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        DictationController.shared.shutdown()
    }

    // Until onboarding has been finished, it opens at launch: a
    // new profile has recommendations, but setup is not complete yet.
    private func showOnboardingOnFirstRun() {
        guard !Settings.didCompleteFirstRun else { return }
        DispatchQueue.main.async { [weak self] in self?.showOnboarding() }
    }

    private func showOnboarding() {
        let window = Onboarding.makeWindow(store: store) { [weak self] in
            self?.onboardingWindow?.close()
        }
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()
        onboardingWindow = window
        show(window)
    }

    // MARK: - Status item

    private func setUpStatusItem() {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        statusItem.button?.setAccessibilityLabel("Translate Like Me")
        statusItem.menu = statusMenu.menu
        updateStatusItem()
    }

    // Template images tint themselves for the light/dark menu bar.
    private func updateStatusItem() {
        statusItem.button?.image = TranslationActivity.shared.isBusy
            ? MenuBarIcon.busyImage
            : MenuBarIcon.image
    }

    // MARK: - Hotkeys

    private func registerHotKeys() {
        HotKeyManager.shared.reload()
    }

    // MARK: - Settings window

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if let onboardingWindow, onboardingWindow.isVisible {
            show(onboardingWindow)
        } else {
            showSettings()
        }
        return false
    }

    // `pane` is the pane to show, or nil for the last viewed one.
    func showSettings(pane: SettingsPane? = nil) {
        if settingsWindow == nil {
            let (window, tabs) = SettingsTabViewController.makeWindow(store: store)
            window.isReleasedWhenClosed = false
            window.delegate = self
            window.center()
            settingsWindow = window
            settingsTabs = tabs
        }
        settingsTabs?.select(pane)
        settingsWindow.map(show)
        // A caller that picks the pane is fixing a problem or finishing setup: no time to ask.
        if pane == nil, let tabs = settingsTabs {
            ReviewPrompt.requestIfEligible(in: tabs)
        }
    }

    private func previewAutomaticCorrection() {
        guard Bundle.main.bundleIdentifier == "com.wiltodelta.translatelikeme.dev",
              UserDefaults.standard.string(forKey: "lastResultsPreview") == "automaticCorrection"
        else { return }
        let result = DictationResult(recognized: "Комет и пуш.", text: "Комет и пуш.", correctable: true)
        DictationController.shared.previewCorrection(result)
        Task { _ = try? await DictationInteraction.deliverAndObserve(result) }
    }

    private func observeLastDictationCommand() {
        NotificationCenter.default.addObserver(
            forName: .editLastDictation, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.showLastDictationEditor() }
        }
    }

    private func showLastDictationEditor() {
        if let correctionWindow {
            show(correctionWindow)
            return
        }
        let dictation = DictationController.shared
        guard !dictation.isActive, let result = dictation.lastCorrectableResult else { return }
        DictationEditMonitor.shared.stop()
        PopupController.shared.dismissAutomaticCorrection()
        let window = NSWindow(contentViewController: NSHostingController(rootView:
            LastDictationEditor(result: result, close: { [weak self] in self?.correctionWindow?.close() })
        ))
        window.styleMask = [.titled, .closable]
        window.title = String(localized: "Correct Last Dictation")
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()
        correctionWindow = window
        show(window)
    }

    // An accessory app must briefly become regular to show and focus a window.
    private func show(_ window: NSWindow) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }

    // Only the final onboarding action marks completion. Closing keeps setup resumable.
    func windowWillClose(_ notification: Notification) {
        let closing = notification.object as? NSWindow
        if closing === onboardingWindow {
            onboardingWindow = nil
        }
        if closing === correctionWindow { correctionWindow = nil }
        let stillOpen = [settingsWindow, onboardingWindow, correctionWindow].contains {
            $0 !== closing && $0?.isVisible == true
        }
        if !stillOpen { NSApp.setActivationPolicy(.accessory) }
    }

    // MARK: - Accessibility

    private func ensureAccessibilityPermission() {
        // Triggers the system Accessibility prompt when not yet trusted. Kept
        // non-blocking: a modal here would stall app launch (and the status item)
        // until dismissed. Onboarding asks for it as well.
        SelectionService.promptForAccessibility()
    }
}
