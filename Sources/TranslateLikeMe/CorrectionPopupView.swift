import SwiftUI

struct CorrectionPopupView: View {
    // Header, labels, phrase card padding, and footer.
    static let reviewChrome: CGFloat = 192
    static let savedHeight: CGFloat = 64

    let correction: PopupController.Correction
    let action: (title: String, handler: () -> Void)?
    let close: () -> Void

    var body: some View {
        Group {
            switch correction {
            case .review(let recognized, let written, let automatic):
                review(recognized: recognized, written: written, automatic: automatic)
            case .saved:
                HStack(spacing: 10) {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 20))
                        .foregroundStyle(Color.accentColor)
                        .accessibilityHidden(true)
                    Text("Correction saved")
                        .font(.system(size: 15, weight: .semibold))
                        .accessibilityIdentifier("correction-popup-saved")
                    Spacer()
                    PopupCloseButton(action: close)
                }
            }
        }
        .padding(ResultPopupView.panelPadding)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color(nsColor: .windowBackgroundColor), in: RoundedRectangle(cornerRadius: 20))
    }

    private func review(recognized: String, written: String, automatic: Bool) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Group {
                if automatic { Text("Remember this correction?") } else { Text("Short phrase corrections") }
            }
                .font(.system(size: 15, weight: .semibold))
                .accessibilityAddTraits(.isHeader)
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    phrase(Text("Recognized"), text: recognized)
                    phrase(Text("Correction"), text: written)
                }
                .padding(ResultPopupView.bodyPadding)
            }
            .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 10))
            HStack {
                Spacer()
                Button(action: close) {
                    if automatic { Text("Skip") } else { Text("Cancel") }
                }
                .accessibilityIdentifier("correction-popup-cancel")
                if let action {
                    Button(action: action.handler) {
                        Text(action.title).primaryActionText()
                    }
                    .buttonStyle(.borderedProminent)
                    .primaryActionTint()
                    .accessibilityIdentifier("popup-action")
                }
            }
            .controlSize(.large)
            .environment(\.appearsActive, true)
        }
    }

    private func phrase(_ label: Text, text: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            label
                .font(.callout.weight(.medium))
                .foregroundStyle(Color.secondaryText)
            Text(text)
                .font(.system(size: ResultPopupView.textSize))
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

struct LastDictationEditor: View {
    let result: DictationResult
    let close: () -> Void
    @State private var phrase: String
    @FocusState private var focused: Bool

    init(result: DictationResult, close: @escaping () -> Void) {
        self.result = result
        self.close = close
        _phrase = State(initialValue: result.text)
    }

    var body: some View {
        let correction = DictationCorrections.selectedCorrection(phrase, for: result)
        VStack(alignment: .leading, spacing: 12) {
            Text("Recognized").foregroundStyle(Color.secondaryText)
            Text(verbatim: result.recognized).textSelection(.enabled)
            TextField("Corrected phrase", text: $phrase)
                .focused($focused)
                .accessibilityIdentifier("corrected-phrase")
            HStack {
                Spacer()
                Button("Cancel", action: close).keyboardShortcut(.cancelAction)
                Button {
                    guard let correction else { return }
                    DictationCorrectionStore.shared.remember(correction, for: result)
                    close()
                } label: {
                    Text("Remember Correction").primaryActionText(enabled: correction != nil)
                }
                .buttonStyle(.borderedProminent)
                .primaryActionTint()
                .keyboardShortcut(.defaultAction)
                .disabled(correction == nil)
                .accessibilityIdentifier("remember-correction")
            }
        }
        .padding(20)
        .frame(width: 420)
        .onAppear { focused = true }
    }
}
