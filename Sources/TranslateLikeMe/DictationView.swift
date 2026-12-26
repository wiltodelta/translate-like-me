import AppKit
import SwiftUI

struct DictationSettingsView: View {
    @Bindable var store: SettingsStore
    @State private var dictation = DictationController.shared
    @State private var correctionStore = DictationCorrectionStore.shared
    @State private var correctionSession: CorrectionSession?

    var body: some View {
        @Bindable var correctionStore = correctionStore
        Form {
            DictationSetupSections(store: store, dictation: dictation)
            DictationVocabularySection(vocabulary: $store.dictationVocabulary)
            Section {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    let count = correctionStore.corrections.count
                    (count == 0 ? Text("No saved corrections") : Text("Saved corrections: \(count)"))
                        .foregroundStyle(Color.secondaryText)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Button("Edit Corrections…") {
                        correctionSession = CorrectionSession(result: dictation.lastCorrectableResult)
                    }
                    .disabled(dictation.lastCorrectableResult == nil && correctionStore.corrections.isEmpty)
                    .accessibilityIdentifier("edit-dictation-corrections")
                }
            } header: {
                Text("Short phrase corrections")
            } footer: {
                Text("Correct your latest short dictation to remember it on this Mac.")
                    .foregroundStyle(Color.secondaryText)
            }
        }
        .settingsPane()
        // The item carries the result: `isPresented` would build the sheet with the state from before the click.
        .sheet(item: $correctionSession) { session in
            DictationCorrectionsEditor(result: session.result, store: correctionStore)
        }
    }
}

private struct CorrectionSession: Identifiable {
    let id = UUID()
    let result: DictationResult?
}

// Settings and first-run setup share the same enable, shortcut and model flow.
struct DictationSetupSections: View {
    let store: SettingsStore
    let dictation: DictationController
    var introductory = false

    var body: some View {
        DictationControlsSection(store: store, dictation: dictation, introductory: introductory)
        DictationModelSection(store: store, dictation: dictation)
    }
}

private struct DictationControlsSection: View {
    let store: SettingsStore
    let dictation: DictationController
    let introductory: Bool
    @State private var bridge = BridgeClient.shared

    var body: some View {
        let directEdition = AppEdition.current == .direct
        let activeCombo = store.dictationShortcut.map { combo in
            !directEdition && Shortcut.isOptionOnly(combo) && !bridge.canInsertDirectly
                ? AppEdition.appStoreDefaultDictationShortcut
                : combo
        }
        let shortcutMode: ShortcutField.Mode = directEdition ? .optionOnly
            : (bridge.canInsertDirectly ? .chordOrOption : .chordOnly)
        Section {
            Toggle("Enable dictation", isOn: Binding(get: { dictation.enabled }, set: { dictation.setEnabled($0) }))
                .toggleStyle(.switch)
                .controlSize(.mini)
            LabeledContent("Hold key") {
                ShortcutField(combo: Binding(get: { activeCombo },
                                             set: { store.dictationShortcut = $0 }),
                              usedBy: { store.owner(of: $0, except: Settings.dictationID) },
                              owner: .dictation,
                              mode: shortcutMode)
                    .disabled(!dictation.enabled || dictation.isActive)
            }
            DictationMicrophonePicker(dictation: dictation)
        } header: {
            if introductory {
                Text("Set up dictation").font(.title2.bold())
            } else {
                Text("Dictation")
            }
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                if introductory {
                    Text("""
                        Enable dictation to allow microphone access and download a speech model. You can also set it \
                        up later in Settings.
                        """)
                        .foregroundStyle(Color.secondaryText)
                }
                if activeCombo.map(Shortcut.isOptionOnly) ?? directEdition {
                    Text("Hold Option while speaking, then release to insert. Languages are detected automatically.")
                        .foregroundStyle(Color.secondaryText)
                } else {
                    Text("Hold your shortcut while speaking, then release. Languages are detected automatically.")
                        .foregroundStyle(Color.secondaryText)
                }
                if !introductory && AppEdition.current.showsDirectInsertionHelp(
                    canInsertDirectly: bridge.canInsertDirectly
                ) {
                    Link("Inserting Text in Place", destination: AppEdition.supportURL)
                }
            }
        }
    }
}

// Automatic choice first; a chosen device that is disconnected stays listed so
// the choice is visible, and recording uses the automatic input until it returns.
private struct DictationMicrophonePicker: View {
    let dictation: DictationController
    private let microphones = DictationMicrophones.shared

    var body: some View {
        Picker("Microphone", selection: Binding(get: { dictation.microphone?.uid }, set: { uid in
            dictation.selectMicrophone(uid.flatMap { uid in
                microphones.available.first { $0.uid == uid } ?? dictation.microphone
            })
        })) {
            if let name = microphones.automaticName {
                Text("Automatic (\(name))").tag(String?.none)
            } else {
                Text("Automatic").tag(String?.none)
            }
            ForEach(microphones.available, id: \.uid) { Text($0.name).tag(Optional($0.uid)) }
            if let chosen = dictation.microphone, !microphones.available.contains(where: { $0.uid == chosen.uid }) {
                Text("\(chosen.name) (not connected)").tag(Optional(chosen.uid))
            }
        }
        .disabled(!dictation.enabled || dictation.isActive)
        // AirPods recordings stayed unrecognizable through every capture path,
        // QuickTime's included; vendors agree (docs/dictation-device-compatibility.md).
        Text("Dictation from any Bluetooth microphone is much less accurate than from your Mac's built-in microphone.")
            .foregroundStyle(Color.secondaryText)
            .fixedSize(horizontal: false, vertical: true)
    }
}

private struct DictationModelSection: View {
    let store: SettingsStore
    let dictation: DictationController
    @State private var managingModels = false
    private let downloads = DictationModelDownloads.shared

    var body: some View {
        Section {
            Picker("Model", selection: Binding(get: { dictation.model }, set: { dictation.selectModel($0) })) {
                ForEach(DictationModel.allCases) { model in
                    Text(model.title).tag(model)
                }
            }
            .disabled(dictation.isActive)
            Text(dictation.model.summary)
                .foregroundStyle(Color.secondaryText)
                .fixedSize(horizontal: false, vertical: true)
            DictationLanguageCoverage(store: store, dictation: dictation)
            HStack {
                VStack(alignment: .leading, spacing: 6) {
                    if !dictation.enabled || dictation.phase == .disabled {
                        ModelDownloadStatus(state: downloads.state(of: dictation.model))
                    } else {
                        DictationPreparationStatus(dictation: dictation)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Button("Manage Models…") { managingModels = true }
                    .accessibilityIdentifier("manage-models")
            }
        } header: {
            Text("Speech model")
        } footer: {
            Text("""
                While dictation is enabled, the selected model downloads once and runs on your Mac. Downloaded \
                models are kept for later use.
                """)
                .foregroundStyle(Color.secondaryText)
        }
        .onAppear { downloads.refresh() }
        .onChange(of: dictation.phase) { downloads.refresh() }
        .sheet(isPresented: $managingModels) {
            ModelManagementView(title: String(localized: "Speech models"),
                footer: String(localized: """
                    To remove the selected model, choose another model or turn off dictation first.
                    """),
                models: DictationModel.allCases,
                name: { $0.title }, summary: { $0.summary }, selected: { $0 == dictation.model },
                state: { model in
                    if dictation.enabled && dictation.model == model && dictation.phase == .preparing {
                        return .preparing(dictation.progress)
                    }
                    return downloads.state(of: model)
                },
                canDownload: { _ in !downloads.isBusy && dictation.operation == nil && !dictation.isActive &&
                    dictation.phase != .preparing },
                canRemove: { !downloads.isBusy && dictation.operation == nil && !dictation.isActive &&
                    dictation.phase != .preparing &&
                    (!dictation.enabled || dictation.model != $0) },
                download: { downloads.download($0, controller: dictation) }, cancel: { downloads.cancel() },
                remove: { downloads.remove($0, controller: dictation) })
                .onAppear { downloads.refresh() }
        }
    }
}

private struct DictationVocabularySection: View {
    @Binding var vocabulary: String
    @State private var editingVocabulary = false

    var body: some View {
        Section {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                let summary = DictationVocabulary.cached(for: vocabulary).summary
                (summary.isEmpty ? Text("No custom words or replacements") : Text(summary))
                    .foregroundStyle(Color.secondaryText)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button("Edit Vocabulary…") { editingVocabulary = true }
                    .accessibilityIdentifier("edit-vocabulary")
            }
        } header: {
            Text("Vocabulary")
        } footer: {
            Text("Custom names, technical terms, and spoken shortcuts used by all speech models.")
                .foregroundStyle(Color.secondaryText)
        }
        .sheet(isPresented: $editingVocabulary) {
            StyleEditor(
                title: "Custom vocabulary",
                style: $vocabulary,
                hint: """
                    List names or technical terms separated by commas or new lines. Write spoken -> written on its own \
                    line to replace a spoken phrase automatically.
                    """,
                starterTemplate: nil,
                doneIdentifier: "vocabulary-done"
            )
        }
    }
}

// Names pair languages the selected speech model cannot recognize, and offers
// the model that recognizes more of them.
private struct DictationLanguageCoverage: View {
    let store: SettingsStore
    let dictation: DictationController

    var body: some View {
        let languages = DictationLanguagePreference.identifiers(in: store.pairs)
        let missing = dictation.model.unsupported(languages)
        if !missing.isEmpty {
            let names = missing.map(Languages.displayName(for:)).formatted(.list(type: .and))
            WarningLabel(String(localized: "This model does not recognize speech in: \(names)."))
            let better = DictationModel.covering(languages, preferring: dictation.model)
            if better != dictation.model {
                Button("Use \(better.title)") { dictation.selectModel(better) }
                    .disabled(dictation.isActive)
            }
        }
    }
}

struct DictationPreparationStatus: View {
    let dictation: DictationController

    var body: some View {
        if dictation.enabled {
            if dictation.phase == .preparing {
                if dictation.progress >= 1 {
                    HStack {
                        ProgressView().controlSize(.small)
                        Text("Preparing for your Mac…").foregroundStyle(Color.secondaryText)
                    }
                } else {
                    ProgressView("Downloading speech model…", value: dictation.progress)
                        .accessibilityValue(Text(dictation.progress, format: .percent.precision(.fractionLength(0))))
                }
            } else if let error = dictation.error {
                WarningLabel(error)
                Button("Try Again") { dictation.prepare() }
            } else if dictation.phase == .ready {
                Text("Ready").foregroundStyle(Color.secondaryText)
            } else if dictation.phase == .cancelling {
                Text("Stopping the previous operation…").foregroundStyle(Color.secondaryText)
            }
        }
    }
}

struct DictationIndicatorContent: View {
    let phase: DictationSession.Phase
    let level: Double
    let cancel: () -> Void

    private var listening: Bool { phase == .recording }
    private var symbol: String? {
        switch phase {
        case .preparing, .starting: nil
        case .recording: "mic.fill"
        default: "circle.dotted"
        }
    }
    private var title: LocalizedStringKey {
        switch phase {
        case .preparing, .starting: "Preparing dictation…\nWait to speak"
        case .recording: "Listening…"
        case .cancelling: "Cancelling…"
        default: "Recognizing…"
        }
    }

    var body: some View {
        ActivityIndicatorContent(title: title, symbol: symbol,
                                 level: listening ? level : nil,
                                 cancelTitle: "Cancel Dictation", cancel: cancel)
    }
}

private struct LiveDictationIndicator: View {
    let controller: DictationController
    var body: some View {
        DictationIndicatorContent(phase: controller.phase, level: controller.level,
                                 cancel: controller.cancelFromIndicator)
    }
}

@MainActor
final class DictationIndicator {
    static let shared = DictationIndicator()
    private let indicator = ActivityIndicator(title: String(localized: "Dictation"))

    func show() { indicator.show(LiveDictationIndicator(controller: .shared)) }
    func hide() { indicator.hide() }

    // Deterministic synthetic states for native capture, without opening a mic.
    func preview(_ phase: DictationSession.Phase) {
        indicator.show(DictationIndicatorContent(phase: phase, level: 0.55, cancel: { [weak self] in self?.hide() }))
    }
}
