import SwiftUI

struct ResultPolishingSection: View {
    @Binding var isEnabled: Bool
    @State private var managingModel = false
    private let model = ResultPolishing.model
    private let downloads = LocalModelDownloads.shared

    var body: some View {
        Section {
            Toggle("Polish translations and rewrites", isOn: $isEnabled)
                .toggleStyle(.switch)
                .controlSize(.mini)
                .disabled(!isEnabled && (!downloads.fits(model) || downloads.state(of: model) != .ready))
                .accessibilityIdentifier("result-polishing")
            modelRow
        } header: {
            Text("Result polishing")
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                Text("""
                    Runs a second pass on this Mac for more natural wording. \
                    Requires \(Int(model.minimumMemory >> 30)) GB of memory.
                    """, comment: "The placeholder is the minimum memory in gigabytes")
                if !isEnabled && downloads.fits(model) && downloads.state(of: model) != .ready {
                    Text("Download the model to turn this on.")
                }
            }
            .foregroundStyle(Color.secondaryText)
        }
        .onAppear { downloads.refresh() }
        .sheet(isPresented: $managingModel) {
            ModelManagementView(title: String(localized: "Result polishing"),
                footer: String(localized: "To remove the model, turn off result polishing first."),
                models: [model], name: { $0.title }, summary: { $0.summary }, selected: { _ in isEnabled },
                state: { downloads.state(of: $0) },
                canDownload: { downloads.canDownload($0) },
                canRemove: { !isEnabled && downloads.canRemove($0, selected: Settings.localModel) },
                download: { downloads.download($0) }, cancel: { downloads.cancel(model) },
                remove: { downloads.remove($0) })
        }
    }

    @ViewBuilder private var modelRow: some View {
        let state = downloads.state(of: model)
        switch state {
        case .downloading, .checking:
            VStack(alignment: .leading, spacing: 6) {
                Text(model.title)
                HStack(spacing: 10) {
                    ModelDownloadStatus(state: state).frame(maxWidth: .infinity, alignment: .leading)
                    Button("Cancel") { downloads.cancel(model) }
                        .fixedSize()
                        .accessibilityIdentifier("cancel-result-polishing-download")
                }
            }
        default:
            LabeledContent {
                downloadControls(state)
            } label: {
                Text(model.title)
            }
        }
    }

    @ViewBuilder private func downloadControls(_ state: ModelDownloadState) -> some View {
        if state == .notDownloaded && downloads.fits(model) {
            Text(model.downloadBytes, format: .byteCount(style: .file)).foregroundStyle(Color.secondaryText)
        } else {
            ModelDownloadStatus(state: state)
        }
        switch state {
        case .notDownloaded, .failed:
            Button("Download") { downloads.download(model) }
                .accessibilityIdentifier("download-result-polishing-model")
                .disabled(!downloads.canDownload(model))
        case .ready:
            Button("Manage Models…") { managingModel = true }
                .accessibilityIdentifier("manage-result-polishing-model")
        case .downloading, .checking, .preparing, .removing:
            EmptyView()
        }
    }
}
