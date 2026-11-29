import AlexiaKit
import Observation
import SwiftUI

/// A plain list of the conversation; P5-12 replaces this file (keeping `Model.handle`).
struct ChatView: View {
    @MainActor @Observable final class Model {
        static let shared = Model()

        private(set) var messages: [PhoneMessage] = []
        private var localId: Int64 = 0

        static func handle(_ down: PhoneDown) {
            switch down {
            case let .history(_, messages):
                for m in messages { shared.add(m) }
            case let .reply(_, text, _):
                shared.addLocal(role: "assistant", text: text)
            default:
                break
            }
        }

        func addLocal(role: String, text: String) {
            localId -= 1
            add(PhoneMessage(id: localId, role: role, text: text, at: Int64(Date().timeIntervalSince1970 * 1000)))
        }

        private func add(_ m: PhoneMessage) {
            messages.removeAll { $0.id == m.id }
            messages.append(m)
            messages.sort { ($0.at, $0.id) < ($1.at, $1.id) }
        }
    }

    @State private var model = Model.shared
    @State private var draft = ""
    @State private var failure: String?

    var body: some View {
        VStack(spacing: 0) {
            List(model.messages, id: \.id) { m in
                Text(m.text).frame(maxWidth: .infinity, alignment: m.role == "user" ? .trailing : .leading)
            }
            if let failure { Text(failure).font(.footnote).foregroundStyle(.red).padding(.horizontal) }
            HStack {
                TextField("Message", text: $draft).textFieldStyle(.roundedBorder).onSubmit(send)
                Button("Send", action: send).disabled(draft.trimmingCharacters(in: .whitespaces).isEmpty)
            }
            .padding()
        }
    }

    private func send() {
        let text = draft.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty else { return }
        Task {
            do {
                try await Core.shared.send(.say(id: UUID().uuidString, text: text, files: [], replyTo: nil))
                model.addLocal(role: "user", text: text)
                draft = ""
                failure = nil
            } catch {
                failure = error.localizedDescription
            }
        }
    }
}
