import SwiftUI

struct ResultPopupView: View {
    static let preferredWidth: CGFloat = 418
    static let panelPadding: CGFloat = 16
    static let bodyPadding: CGFloat = 12
    static let textSize: CGFloat = 15
    // Header, footer, spacing, and the padding around the measured text.
    static let chromeHeight: CGFloat = 152

    let model: PopupModel
    let kind: PopupController.ResultKind
    let close: () -> Void

    // The App Store edition without Bridge always hands the result over here.
    private var insertionWasPossible: Bool {
        !AppEdition.current.showsDirectInsertionHelp(canInsertDirectly: BridgeClient.shared.canInsertDirectly)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            PopupHeader(symbol: kind.symbol, color: .secondaryText, title: kind.header,
                        subtitle: insertionWasPossible ? "Couldn't insert the text" : nil,
                        closeIdentifier: "result-popup-close", close: close)
            ScrollView {
                Text(model.body)
                    .font(.system(size: Self.textSize))
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(Self.bodyPadding)
                    .accessibilityIdentifier("result-popup-text")
            }
            .defaultScrollAnchor(.top)
            .fadesWhenOverflowing(model.overflows)
            .id(model.resultID)
            .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 10))
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .overlay {
                RoundedRectangle(cornerRadius: 10)
                    .strokeBorder(Color(nsColor: .separatorColor))
                    .allowsHitTesting(false)
            }
            if let action = model.action {
                HStack {
                    Spacer()
                    Button(action: action.handler) {
                        if model.copied {
                            Label("Copied", systemImage: "checkmark").primaryActionText()
                        } else {
                            Label { Text(action.title) } icon: { Image(systemName: "doc.on.doc") }
                                .primaryActionText()
                        }
                    }
                    .buttonStyle(.borderedProminent)
                    .primaryActionTint()
                    .controlSize(.large)
                    .environment(\.appearsActive, true)
                    .accessibilityIdentifier("popup-action")
                }
            }
        }
        .padding(Self.panelPadding)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .floatingPanelBacking(cornerRadius: 20)
    }
}

struct PopupHeader: View {
    let symbol: String
    let color: Color
    let title: String
    var subtitle: LocalizedStringKey?
    let closeIdentifier: String
    let close: () -> Void

    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            Image(systemName: symbol)
                .font(.system(size: 20, weight: .medium))
                .foregroundStyle(color)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(.system(size: 15, weight: .semibold))
                    .accessibilityAddTraits(.isHeader)
                if let subtitle {
                    Text(subtitle)
                        .font(.callout)
                        .foregroundStyle(Color.secondaryText)
                }
            }
            Spacer(minLength: 8)
            PopupCloseButton(action: close)
                .accessibilityIdentifier(closeIdentifier)
        }
    }
}

struct PopupCloseButton: View {
    var label: LocalizedStringKey = "Close"
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: "xmark")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(Color.secondaryText)
                .frame(width: 28, height: 28)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}
