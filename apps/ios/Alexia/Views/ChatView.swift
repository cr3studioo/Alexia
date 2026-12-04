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
    private let recorder = Recorder()
    @State private var recording = false
    @State private var recordedSeconds = 0
    @State private var willCancel = false
    private let tick = Timer.publish(every: 0.5, on: .main, in: .common).autoconnect()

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
            if !call.shown { micButton }
            Button(action: send) {
                Image(systemName: "arrow.up.circle.fill").font(.title)
            }
            .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .accessibilityLabel("Send")
        }
        .padding()
    }

    private var micButton: some View {
        HStack(spacing: 4) {
            if recording {
                Circle().fill(.red).frame(width: 10, height: 10)
                Text(willCancel ? "Release to cancel" : "\(recordedSeconds)s  ← slide to cancel")
                    .font(.footnote).monospacedDigit()
            }
            Image(systemName: "mic.circle.fill").font(.title)
                .foregroundStyle(recording ? .red : .accentColor)
        }
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { drag in
                    if !recording { beginRecording() }
                    willCancel = drag.translation.width < -80
                }
                .onEnded { _ in endRecording() }
        )
        .onReceive(tick) { _ in
            guard recording else { return }
            recordedSeconds = Int(recorder.seconds)
            // The recorder stops itself at its limit; send what it has.
            if !recorder.isRecording { endRecording() }
        }
        .accessibilityLabel("Hold to record a voice note")
    }

    private func beginRecording() {
        recording = true
        willCancel = false
        recordedSeconds = 0
        failure = nil
        Task {
            if await recorder.start() {
                // Let go while the permission prompt or start-up was in progress.
                if !recording { recorder.cancel() }
            } else {
                recording = false
                failure = "Alexia couldn't record. Allow the microphone in Settings."
            }
        }
    }

    private func endRecording() {
        guard recording else { return }
        recording = false
        let length = recorder.seconds
        let cancelled = willCancel
        willCancel = false
        guard let file = recorder.stop() else { return }
        defer { try? FileManager.default.removeItem(at: file) }
        guard !cancelled, !VoiceNote.tooShort(seconds: length) else { return }
        guard let note = (try? Data(contentsOf: file)).flatMap({ VoiceNote.make(wav: $0, at: Date()) }) else {
            failure = "That voice note is too long to send."
            return
        }
        sendVoice(note)
    }

    private func sendVoice(_ note: VoiceNote) {
        let id = UUID().uuidString
        let at = Int64(Date().timeIntervalSince1970 * 1000)
        let files = [note.file]
        conversation.transcript.sending(id: id, text: "Voice note", at: at)
        Task {
            do {
                try await Core.shared.send(.say(id: id, text: "", files: files, replyTo: nil))
            } catch {
                // The outbox holds the recording (base64) until it is sent.
                keep(OutboxItem(id: id, text: "", files: files, at: at))
            }
        }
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
