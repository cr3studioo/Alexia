import SwiftUI

/// An approval, as something a sheet can be presented for.
struct Asking: Identifiable {
    /// The `Ask`'s own id, sent back in the `Answer`.
    let id: String
    let text: String
}

/// An approval asked while the app is open: the question, then No or Yes.
struct AskSheet: View {
    let text: String
    let answer: (Bool) -> Void

    var body: some View {
        VStack(spacing: 20) {
            ScrollView {
                Text(text)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            HStack(spacing: 16) {
                Button {
                    answer(false)
                } label: {
                    Text("No").frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
                Button {
                    answer(true)
                } label: {
                    Text("Yes").frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
            }
            .controlSize(.large)
        }
        .padding()
        .padding(.top, 8)
        .presentationDetents([.medium, .large])
    }
}
