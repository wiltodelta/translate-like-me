import SwiftUI

struct DictationCorrectionsEditor: View {
    let result: DictationResult?
    let store: DictationCorrectionStore
    @State private var phrase: String
    @Environment(\.dismiss) private var dismiss

    init(result: DictationResult?, store: DictationCorrectionStore) {
        self.result = result
        self.store = store
        _phrase = State(initialValue: result?.text ?? "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Short phrase corrections").font(.headline)
            if let result {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Recognized").foregroundStyle(Color.secondaryText)
                    Text(verbatim: result.recognized).textSelection(.enabled)
                }
                let key = DictationCorrections.key(for: result.recognized)
                let written = phrase.trimmingCharacters(in: .whitespacesAndNewlines)
                let canRemember = !written.isEmpty && written != (store.corrections[key] ?? result.recognized)
                HStack {
                    TextField("Corrected phrase", text: $phrase)
                        .accessibilityIdentifier("corrected-phrase")
                    Button {
                        store.remember(written, for: result)
                    } label: {
                        Text("Remember Correction").primaryActionText(enabled: canRemember)
                    }
                    .keyboardShortcut(.defaultAction)
                    .primaryActionTint()
                    .disabled(!canRemember)
                    .accessibilityIdentifier("remember-correction")
                }
            }
            if !store.corrections.isEmpty {
                List(store.corrections.keys.sorted(), id: \.self) { key in
                    HStack {
                        Text(verbatim: key).foregroundStyle(Color.secondaryText)
                        Image(systemName: "arrow.right").accessibilityHidden(true)
                        Text(verbatim: store.corrections[key] ?? "")
                        Spacer()
                        Button("Remove") { store.corrections.removeValue(forKey: key) }
                            .accessibilityLabel(Text("\(String(localized: "Remove")): \(key)"))
                    }
                }
                .frame(height: 144)
            } else if result == nil {
                Text("No saved corrections").foregroundStyle(Color.secondaryText)
            }
            HStack {
                Spacer()
                Button("Done") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
        }
        .padding(20)
        .frame(width: 460)
    }
}
