import AlexiaKit
import SwiftUI

/// The app's main screen: the owner's one conversation, newest at the bottom (CH-17).
@MainActor struct ChatView: View {
    /// The name `AlexiaApp`'s handler list calls; the state is `Conversation`'s.
    @MainActor enum Model {
        static func handle(_ down: PhoneDown) {
            Conversation.shared.handle(down)
        }
    }

    /// The longest `Say.text` the hub takes, counted as Rust counts chars.
    private static let textMax = 16_384
    private static let bottom = "bottom"

    private let conversation = Conversation.shared
    private let core = Core.shared
    @State private var text = ""
    @State private var failure: String?
    @Bindable private var call = CallRoute.shared

    var body: some View {
        VStack(spacing: 0) {
            list
            if let failure {
                Text(failure).font(.footnote).foregroundStyle(.red).padding(.horizontal)
            }
            composer
        }
        .onChange(of: core.link) {
            // A half-written answer from a link that is gone will never be finished here.
            if core.link != .online { conversation.transcript.apply(.draft(text: nil)) }
        }
        .sheet(item: asking) { item in
            AskSheet(text: item.text) { yes in answer(item.id, yes: yes) }
        }
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button { call.shown = true } label: { Image(systemName: "phone.fill") }
                    .accessibilityLabel("Call Alexia")
            }
        }
        .fullScreenCover(isPresented: $call.shown) { CallView() }
    }

    private var list: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 10) {
                    ForEach(conversation.transcript.lines) { line in
                        MessageView(line: line)
                    }
                    if let draft = conversation.transcript.draft, !draft.isEmpty {
                        DraftView(text: draft)
                    }
                    Color.clear.frame(height: 1).id(Self.bottom)
                }
                .padding(.horizontal)
                .padding(.vertical, 8)
            }
            .defaultScrollAnchor(.bottom)
            .scrollDismissesKeyboard(.interactively)
            .onAppear { proxy.scrollTo(Self.bottom, anchor: .bottom) }
            .onChange(of: conversation.transcript.lines.last) {
                proxy.scrollTo(Self.bottom, anchor: .bottom)
            }
            .onChange(of: conversation.transcript.draft) {
                proxy.scrollTo(Self.bottom, anchor: .bottom)
            }
        }
    }

    private var composer: some View {
        HStack(alignment: .bottom, spacing: 10) {
            TextField("Message", text: $text, axis: .vertical)
                .lineLimit(1...5)
                .textFieldStyle(.roundedBorder)
            if conversation.transcript.draft != nil {
                Button(action: stop) {
                    Image(systemName: "stop.circle.fill").font(.title)
                }
                .accessibilityLabel("Stop")
            }
            Button(action: send) {
                Image(systemName: "arrow.up.circle.fill").font(.title)
            }
            .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .accessibilityLabel("Send")
        }
        .padding()
    }

    private var asking: Binding<Asking?> {
        Binding(
            get: { conversation.asking.map { Asking(id: $0.ask, text: $0.text) } },
            set: { if $0 == nil { conversation.asking = nil } })
    }

    private func send() {
        let message = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !message.isEmpty else { return }
        guard message.unicodeScalars.count <= Self.textMax else {
            failure = "That message is too long to send."
            return
        }
        let id = UUID().uuidString
        let at = Int64(Date().timeIntervalSince1970 * 1000)
        text = ""
        failure = nil
        conversation.transcript.sending(id: id, text: message, at: at)
        Task {
            do {
                try await Core.shared.send(.say(id: id, text: message, files: [], replyTo: nil))
            } catch {
                // Not connected, or the link went as it was sent: the outbox sends it at the next
                // connection, under the same id, so the hub takes it once. It stays pending.
                keep(OutboxItem(id: id, text: message, files: [], at: at))
            }
        }
    }

    private func keep(_ item: OutboxItem) {
        do {
            // No app group (a signing that did not provision it): nowhere to keep it.
            guard let folder = AppGroup.outbox else { throw CoreError.notConnected }
            try Outbox(folder: folder).put(item)
        } catch {
            failure = "That message was not sent, and Alexia could not keep it for later."
            if text.isEmpty { text = item.text }
        }
    }

    private func stop() {
        Task {
            do {
                try await Core.shared.send(.stop)
                failure = nil
            } catch {
                failure = error.localizedDescription
            }
        }
    }

    private func answer(_ ask: String, yes: Bool) {
        // Close the sheet first; a newer question is left standing.
        if conversation.asking?.ask == ask { conversation.asking = nil }
        Task {
            do {
                try await Core.shared.send(.answer(ask: ask, yes: yes))
                failure = nil
            } catch {
                failure = error.localizedDescription
            }
        }
    }
}
