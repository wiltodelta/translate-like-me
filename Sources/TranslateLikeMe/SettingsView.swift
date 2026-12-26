import AppKit
import SwiftUI

// The settings panes. HIG (Settings, macOS): a toolbar switches between panes,
// the window title follows the visible pane, and the window fits the pane, so
// nothing scrolls (short screens aside, see settingsPane). Changes apply
// immediately (SettingsStore).
struct GeneralSettingsView: View {
    @Bindable var store: SettingsStore
    @State private var launchAtLogin = LoginItem.isEnabled
    @State private var loginItemError: String?
    @State private var updater = AppUpdater.shared
    @State private var bridge = BridgeClient.shared

    var body: some View {
        Form {
            languagesSection
            ResultPolishingSection(isEnabled: $store.resultPolishingEnabled)
            if AppEdition.current == .appStore && bridge.isConnected {
                BridgeIntegrationSection(bridge: bridge)
            }
            startupSection
            updatesSection
        }
        .settingsPane()
    }

    // MARK: - Languages

    private var languagesSection: some View {
        Section {
            LanguagePairList(store: store)
        } header: {
            Text("Languages")
        } footer: {
            if AppEdition.current.requiresOwnAccessibility {
                Text("\(LanguagePairList.explanation) Needs Accessibility permission (macOS will ask).",
                     comment: "The placeholder is the explanation of language pairs, a few sentences")
                    .foregroundStyle(Color.secondaryText)
            } else if AppEdition.current.showsDirectInsertionHelp(canInsertDirectly: bridge.canInsertDirectly) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("""
                        Use Services in the context menu to replace selected text, or copy text and press a pair's \
                        shortcut. The source language is detected automatically; text in neither language is \
                        translated into the first one. A pair's writing style makes its translations sound like you; \
                        two pairs can share languages, one with your style and one without, for someone else's text.
                        """)
                        .foregroundStyle(Color.secondaryText)
                    Link("Replacing Text in Place", destination: AppEdition.supportURL)
                }
            } else {
                Text(LanguagePairList.explanation)
                    .foregroundStyle(Color.secondaryText)
            }
        }
    }

    // MARK: - Startup

    private var startupSection: some View {
        Section {
            // HIG (Toggles, macOS): a mini switch for a single-row setting in a
            // grouped form keeps the row height consistent with other controls.
            // Shows what macOS actually did: a refused change flips back and says why.
            Toggle("Launch at login", isOn: Binding(
                get: { launchAtLogin },
                set: {
                    loginItemError = LoginItem.set($0)
                    launchAtLogin = LoginItem.isEnabled
                }
            ))
                .toggleStyle(.switch)
                .controlSize(.mini)
        } header: {
            Text("Startup")
        } footer: {
            if let loginItemError {
                WarningLabel(loginItemError)
            } else {
                Text("Start Translate Like Me automatically when you log in to your Mac.")
                    .foregroundStyle(Color.secondaryText)
            }
        }
    }

    // MARK: - Updates

    private var updatesSection: some View {
        Section {
            LabeledContent("Version") {
                Text(updater.version).foregroundStyle(Color.secondaryText)
            }
            if updater.isAvailable {
                Toggle("Check for updates automatically", isOn: Binding(
                    get: { updater.automaticallyChecks },
                    set: { updater.automaticallyChecks = $0 }
                ))
                .toggleStyle(.switch)
                .controlSize(.mini)
                Button("Check for Updates…") { updater.checkForUpdates() }
            } else {
                Link("Support", destination: AppEdition.supportURL)
                Link("Privacy Policy", destination: AppEdition.privacyURL)
            }
        } header: {
            if updater.isAvailable {
                Text("Updates")
            } else {
                Text("About")
            }
        } footer: {
            if updater.isAvailable {
                Text("Checks once a day and installs a new version when you choose to.")
                    .foregroundStyle(Color.secondaryText)
            }
        }
    }
}

struct TranslationSettingsView: View {
    @Bindable var store: SettingsStore
    // Why the selected CLI cannot run, checked when the pane opens, the service
    // changes, or the user comes back after fixing it.
    @State private var engineProblem: String?
    @State private var engineCheck = 0

    var body: some View {
        Form {
            engineSection
        }
        .settingsPane()
        .task(id: [store.provider.rawValue, String(engineCheck)]) { await checkEngine() }
        .onChange(of: store.provider) { engineProblem = nil }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            if engineProblem != nil { engineCheck += 1 }
        }
    }

    private func checkEngine() async {
        let provider = store.provider
        guard provider.usesCLI else { return }
        let readiness = await EngineStatus.check(provider: provider)
        guard !Task.isCancelled else { return }
        engineProblem = switch readiness {
        case .ready: nil
        case .notInstalled: TranslatorError.binaryNotFound(provider.cliBinaryName).localizedDescription
        case .notLoggedIn: provider.notSignedInHint
        case .failed(let message): message
        }
    }

    // MARK: - Engine

    private var engineSection: some View {
        Section {
            if AppEdition.current.supportsCLIEngines {
                Picker("Service", selection: $store.provider) {
                    ForEach(Provider.allCases, id: \.self) { Text($0.name).tag($0) }
                }
                .accessibilityIdentifier("translation-service")
            }
            if let engineProblem {
                WarningLabel(engineProblem)
                    .accessibilityIdentifier("translation-engine-problem")
            }
            if store.provider.usesCLI {
                modelPickers
            } else {
                LocalModelControls(store: store)
            }
        } header: {
            Text("Translation engine")
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                Text(engineFooter)
                if store.provider.usesCLI {
                    Text(store.provider.historySummary)
                    if store.provider == .openai {
                        Text("Global Codex instructions may still affect the result.")
                    }
                    if store.resolution.rejectedEffort != nil {
                        Text("The saved effort is unavailable for this model. The CLI default will be used.")
                    } else if store.resolution.efforts == nil && store.resolution.choice.effort != nil {
                        Text("The CLI catalog does not report effort support for this model.")
                    }
                }
            }
            .foregroundStyle(Color.secondaryText)
        }
    }

    // The CLI's own models and efforts (HarnessModels); "Default" keeps the CLI
    // config default and names it when the app can read it.
    @ViewBuilder private var modelPickers: some View {
        Picker("Model", selection: $store.pick.model) {
            Text(Self.defaultLabel(store.defaultModel.map(modelName))).tag(String?.none)
            ForEach(store.modelOptions, id: \.id) { Text($0.name).tag(Optional($0.id)) }
        }
        .accessibilityIdentifier("translation-model")
        if store.showsEffortPicker {
            Picker("Effort", selection: $store.displayedEffort) {
                Text(Self.defaultLabel(store.defaultEffort.map(effortName))).tag(String?.none)
                ForEach(store.effortOptions, id: \.id) { Text($0.name).tag(Optional($0.id)) }
                if store.resolution.efforts == nil, let saved = store.pick.effort {
                    Text(effortName(saved)).tag(Optional(saved))
                }
            }
            .accessibilityIdentifier("translation-effort")
        }
    }

    private func modelName(_ id: String) -> String {
        store.catalog.model(id)?.name ?? id
    }

    private func effortName(_ id: String) -> String {
        store.effortOptions.first { $0.id == id }?.name ?? id.capitalized
    }

    private static func defaultLabel(_ value: String?) -> String {
        value.map { String(localized: "Default (\($0))", comment: "Picker item; the placeholder is a model or effort")
        } ?? String(localized: "Default", comment: "Picker item for the CLI's own default model or effort")
    }

    private var engineFooter: String {
        let provider = store.provider
        guard provider.usesCLI else { return LocalModelControls.footer }
        return String(localized: """
            Runs the \(provider.name) command-line tool you are signed in to (not the desktop app). \
            No extra cost beyond your plan. \(provider.modelSummary)
            """, comment: "The first placeholder is a product (Claude Code), the second a sentence about its model")
    }
}

// The pair rows, one per pair with its own shortcut (up to Languages.maxPairs),
// and the Add Pair button; General > Languages and onboarding both show it.
struct LanguagePairList: View {
    @Bindable var store: SettingsStore

    static let explanation = String(localized: """
        Select text in any app and press a pair's shortcut to replace it with the translation. The source \
        language is detected automatically; text in neither language is translated into the first one. A \
        pair's writing style makes its translations sound like you; two pairs can share languages, one with \
        your style and one without, for someone else's text.
        """)

    var body: some View {
        if store.pairs.isEmpty {
            Text("No language pairs yet. Add one to get a translation shortcut.")
                .foregroundStyle(Color.secondaryText)
        }
        ForEach($store.pairs) { $pair in
            LanguagePairRow(pair: $pair,
                            remove: { store.removePair(id: pair.id) },
                            usedBy: { store.owner(of: $0, except: pair.id) })
        }
        // At the limit the button stays, disabled, and says why: a button
        // that silently vanished left people looking for it.
        HStack(spacing: 8) {
            Button("Add Pair") { store.addPair() }
                .disabled(!store.canAddPair)
            if !store.canAddPair {
                Text("Up to \(Languages.maxPairs) pairs")
                    .foregroundStyle(Color.secondaryText)
            }
        }
    }
}

// A language pair: two language pickers, the pair's shortcut, a
// remove button, and below them the pair's writing style as a one-line preview.
// The style is edited in a sheet, so a long voice guide never grows the pane
// (the settings window fits its pane and does not scroll).
private struct LanguagePairRow: View {
    @Binding var pair: LanguagePair
    let remove: () -> Void
    let usedBy: (KeyCombo) -> ShortcutOwner?
    @State private var editingStyle = false

    var body: some View {
        let style = pair.trimmedStyle
        VStack(alignment: .leading, spacing: 6) {
            languagesRow
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Group {
                    if pair.isComplete {
                        (style.isEmpty ? Text("Plain translation, no writing style") : Text(style))
                            .foregroundStyle(Color.secondaryText)
                    } else {
                        Text("Choose the second language to use this pair.")
                    }
                }
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button("Edit Style…") { editingStyle = true }
                    .accessibilityLabel("Edit the writing style for \(pair.title)")
            }
        }
        .sheet(isPresented: $editingStyle) {
            StyleEditor(title: "Writing style for \(pair.title)", style: $pair.style,
                        hint: """
                            Makes this pair's translations sound like you. Describe the tone, for example: \
                            "Casual and friendly, short sentences." Leave empty for a plain translation, for \
                            example for someone else's text.
                            """)
        }
    }

    private var languagesRow: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                languagePicker(isFirst: true)
                direction
                languagePicker(isFirst: false)
                Spacer(minLength: 8)
                shortcutControls
            }
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                VStack(alignment: .leading, spacing: 6) {
                    languagePicker(isFirst: true)
                    HStack(spacing: 6) {
                        direction
                        languagePicker(isFirst: false)
                    }
                }
                Spacer(minLength: 8)
                shortcutControls
            }
        }
    }

    private var direction: some View {
        // Direction is detected per translation.
        Text(verbatim: "↔").foregroundStyle(Color.secondaryText).accessibilityHidden(true)
    }

    private var shortcutControls: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            ShortcutField(combo: $pair.shortcut, usedBy: usedBy, owner: .pair(pair.title))
            RemoveButton(help: "Remove this pair", label: "Remove \(pair.title)",
                         question: "Remove \(pair.title)?", action: remove)
        }
    }

    private func languagePicker(isFirst: Bool) -> some View {
        LanguagePicker(label: isFirst ? String(localized: "First language") : String(localized: "Second language"),
                       code: isFirst ? pair.first : pair.second) {
            pair = Languages.setting(pair, first: isFirst, to: $0)
        }
        .equatable()
    }
}

// One side of a pair. Equatable on its code, so editing the pair's style does
// not rebuild a menu of every macOS language (300+ items) per keystroke.
private struct LanguagePicker: View, Equatable {
    let label: String
    let code: String
    let pick: @MainActor (String) -> Void

    var body: some View {
        Picker(label, selection: Binding(get: { code }, set: { pick($0) })) {
            // A second language the Mac could not suggest waits for a pick.
            if code.isEmpty {
                Text("Choose a Language").tag("")
            }
            ForEach(Languages.all) { Text($0.displayName).tag($0.code) }
        }
        .labelsHidden()
        .fixedSize()
    }

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool { lhs.label == rhs.label && lhs.code == rhs.code }
}

// A pair's writing style, Rewrite preset style, or dictation vocabulary in a
// sheet; edits apply as typed, like the rest of Settings. HIG (Sheets): a sheet
// for a focused task, dismissed with Done.
struct StyleEditor: View {
    let title: LocalizedStringKey
    @Binding var style: String
    let hint: LocalizedStringKey
    var starterTemplate: String? = Self.template
    var doneIdentifier = "style-editor-done"
    @Environment(\.dismiss) private var dismiss

    // A simple, neutral starter so the box isn't empty. Intentionally generic -
    // the user edits it into their own voice, in the app's language.
    private static let template = String(localized: """
    Friendly and casual, like a message to a colleague. Short, clear sentences. \
    Plain everyday words, no jargon or filler.
    """, comment: "A starter writing style the user edits; the translation engine reads it as instructions")

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(title)
                .font(.headline)
            // A visible field in both appearances: in light the editor's white
            // matched the sheet's, so an empty style showed only a caret.
            TextEditor(text: $style)
                .accessibilityLabel(title)
                .font(.body)
                .scrollContentBackground(.hidden)
                .padding(4)
                .background(Color(nsColor: .textBackgroundColor), in: .rect(cornerRadius: 6))
                .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Color(nsColor: .separatorColor)))
                .frame(height: 220)
            Text(hint)
                .font(.callout)
                .foregroundStyle(Color.secondaryText)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                if let starterTemplate, style.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    Button("Insert Starter Template") { style = starterTemplate }
                }
                Spacer()
                Button { dismiss() } label: {
                    Text("Done").primaryActionText()
                }
                    .keyboardShortcut(.defaultAction)
                    .primaryActionTint()
                    .accessibilityIdentifier(doneIdentifier)
            }
        }
        .padding(20)
        .frame(width: 460)
    }
}
