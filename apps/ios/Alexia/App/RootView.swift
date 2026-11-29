import SwiftUI

struct RootView: View {
    private let core = Core.shared
    @State private var showSettings = false

    var body: some View {
        switch core.link {
        case .unpaired:
            PairView()
        default:
            NavigationStack {
                VStack(spacing: 0) {
                    banner
                    ChatView()
                }
                .navigationTitle(core.hubName ?? "Alexia")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    Button { showSettings = true } label: { Image(systemName: "gearshape") }
                }
                .sheet(isPresented: $showSettings) { SettingsView() }
            }
        }
    }

    @ViewBuilder private var banner: some View {
        switch core.link {
        case let .offline(text): bar(text)
        case .connecting: bar("Connecting…")
        default: EmptyView()
        }
    }

    private func bar(_ text: String) -> some View {
        Text(text).font(.footnote).frame(maxWidth: .infinity).padding(6).background(.yellow.opacity(0.3))
    }
}

private struct SettingsView: View {
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Button("Forget this PC", role: .destructive) {
                    Task {
                        await Core.shared.unpair()
                        dismiss()
                    }
                }
            }
            .navigationTitle("Settings")
            .toolbar { Button("Done") { dismiss() } }
        }
    }
}
