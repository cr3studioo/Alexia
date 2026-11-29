import SwiftUI
import UIKit

/// Whether the Call screen is up. The toolbar's phone button and "Call Alexia" both set it.
@MainActor @Observable final class CallRoute {
    static let shared = CallRoute()
    var shown = false
    private init() {}
}

/// One call, from the screen opening to its end.
@MainActor @Observable final class CallModel {
    /// The longest a call goes on with the app in the background.
    private static let awayMax: TimeInterval = 10 * 60
    private static let awaySentence = "The call ended after 10 minutes in the background."

    /// When the sound started; nil while calling.
    private(set) var since: Date?
    private(set) var over = false
    private(set) var failure: String?
    private(set) var muted = false
    /// The microphone's loudness, 0...1.
    private(set) var level: Float = 0
    private var listening = false
    private var speaking = false
    @ObservationIgnored private var audio: CallAudio?
    @ObservationIgnored private var awaySince: Date?
    @ObservationIgnored private var awayTask: Task<Void, Never>?

    var label: String {
        if over { return "Call ended" }
        if since == nil { return "Calling…" }
        if speaking { return "Speaking" }
        if muted { return "Muted" }
        return listening ? "Listening" : "Connected"
    }

    /// The voice link first, then the microphone and speaker.
    func start() async {
        guard audio == nil, !over else { return }
        let call = CallAudio(
            send: { pcm in CallModel.onMain { Core.shared.voiceAudio(pcm) } },
            played: { id in CallModel.onMain { Core.shared.voicePlayed(id) } },
            update: { [weak self] update in CallModel.onMain { [weak self] in self?.apply(update) } })
        audio = call
        Core.shared.voiceCall = call
        do {
            try await Core.shared.voiceOpen()
            guard audio === call else { return } // ended while dialling
            try await call.start()
            guard audio === call else { return }
            since = Date()
        } catch {
            guard audio === call else { return }
            await end(error.localizedDescription)
        }
    }

    /// Everything off. `sentence` is why, when it was not the owner. Safe to call again.
    func end(_ sentence: String? = nil) async {
        let call = audio
        audio = nil
        over = true
        level = 0
        awayTask?.cancel()
        guard let call else { return }
        failure = sentence
        call.stop()
        await Core.shared.voiceClose()
    }

    func toggleMute() {
        muted.toggle()
        if muted { level = 0 }
        audio?.setMuted(muted)
    }

    func wentAway() {
        guard !over else { return }
        awaySince = Date()
        awayTask?.cancel()
        awayTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(CallModel.awayMax) * 1_000_000_000)
            guard !Task.isCancelled else { return }
            await self?.end(CallModel.awaySentence)
        }
    }

    func cameBack() {
        awayTask?.cancel()
        // The app may have been asleep, with the task above not run.
        if let left = awaySince, Date().timeIntervalSince(left) > Self.awayMax {
            Task { await self.end(CallModel.awaySentence) }
        }
        awaySince = nil
    }

    private func apply(_ update: CallAudio.Update) {
        guard !over else { return }
        switch update {
        case let .state(nowListening, nowSpeaking):
            listening = nowListening
            speaking = nowSpeaking
        case let .level(now):
            level = muted ? 0 : now
        case .closed:
            Task { await self.end("Can't reach your PC") }
        case let .failed(sentence):
            Task { await self.end(sentence) }
        }
    }

    /// The call's audio queue talks to the main actor here, in the order it spoke.
    private nonisolated static func onMain(_ work: @escaping @MainActor @Sendable () -> Void) {
        DispatchQueue.main.async { MainActor.assumeIsolated { work() } }
    }
}

/// The call with her, full screen: hands-free both ways until End (D-P6-15). The screen is the
/// wake word.
@MainActor struct CallView: View {
    @Environment(\.dismiss) private var dismiss
    private let core = Core.shared
    @State private var model = CallModel()

    var body: some View {
        VStack(spacing: 24) {
            Spacer()
            Text(core.hubName ?? "Alexia")
                .font(.largeTitle.bold())
                .multilineTextAlignment(.center)
            if let since = model.since, !model.over {
                Text(since, style: .timer).font(.title2.monospacedDigit())
            }
            Text(model.label).font(.headline).foregroundStyle(.secondary)
            ProgressView(value: Double(model.level))
                .frame(maxWidth: 220)
                .accessibilityLabel("Microphone level")
            if let failure = model.failure {
                Text(failure).foregroundStyle(.red).multilineTextAlignment(.center)
            }
            Spacer()
            HStack(spacing: 56) {
                Button { model.toggleMute() } label: {
                    circle(model.muted ? "mic.slash.fill" : "mic.fill", model.muted ? .orange : .gray)
                }
                .disabled(model.over)
                .accessibilityLabel(model.muted ? "Unmute" : "Mute")
                Button {
                    Task { await model.end() }
                    dismiss()
                } label: {
                    circle("phone.down.fill", .red)
                }
                .accessibilityLabel(model.over ? "Close" : "End")
            }
            .padding(.bottom, 24)
        }
        .padding()
        .task { await model.start() }
        .onDisappear { Task { await model.end() } }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didEnterBackgroundNotification)) { _ in
            model.wentAway()
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willEnterForegroundNotification)) { _ in
            model.cameBack()
        }
    }

    private func circle(_ symbol: String, _ colour: Color) -> some View {
        Image(systemName: symbol)
            .font(.title)
            .foregroundStyle(.white)
            .frame(width: 72, height: 72)
            .background(colour, in: Circle())
    }
}
