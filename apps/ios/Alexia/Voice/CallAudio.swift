import AlexiaKit
import AVFoundation

/// One call's sound: the microphone up, her speech out, with the system's echo cancellation
/// (D-P6-15). Everything runs on `queue`, never the main thread. Never logs audio.
final class CallAudio: @unchecked Sendable {
    enum Update: Sendable {
        case state(listening: Bool, speaking: Bool)
        /// The microphone's loudness, 0...1. Zero while muted.
        case level(Float)
        /// The voice link ended.
        case closed
        /// The sound stopped and could not be started again; the sentence says so.
        case failed(String)
    }

    /// One `play` line's sound, until it has been heard.
    private struct Item {
        let token: Int
        let id: String
        let buffer: AVAudioPCMBuffer
    }

    /// Shared by every call, so an old call lets the audio session go before a new one takes it.
    private static let queue = DispatchQueue(label: "dev.alexia.phone.call")
    private static let micFailed = "Alexia couldn't start the microphone."
    private static let micRefused = "Alexia needs the microphone for a call. Allow it in Settings."

    private let send: @Sendable (String) -> Void
    private let played: @Sendable (String) -> Void
    private let update: @Sendable (Update) -> Void

    // Everything below is only touched on `queue`.
    private let engine = AVAudioEngine()
    private let player = AVAudioPlayerNode()
    private var playFormat: AVAudioFormat?
    private var chunker = Chunker(inputRate: Chunker.outputRate)
    private var inputRate = Chunker.outputRate
    private var items: [Item] = []
    private var nextToken = 0
    private var observers: [NSObjectProtocol] = []
    private var attached = false
    private var wired = false
    private var muted = false
    private var stopped = false

    /// `send` gets each 100 ms of microphone as base64, `played` each finished utterance's id.
    /// All three are called on `queue`.
    init(
        send: @escaping @Sendable (String) -> Void,
        played: @escaping @Sendable (String) -> Void,
        update: @escaping @Sendable (Update) -> Void
    ) {
        self.send = send
        self.played = played
        self.update = update
    }

    // MARK: control

    /// Asks for the microphone, then starts it and the speaker. Does nothing after `stop`.
    func start() async throws {
        guard await AVAudioApplication.requestRecordPermission() else {
            throw CoreError.bad(Self.micRefused)
        }
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            Self.queue.async {
                do {
                    try self.setUp()
                    cont.resume()
                } catch {
                    cont.resume(throwing: CoreError.bad(Self.micFailed))
                }
            }
        }
    }

    /// Stops sending the microphone; the link and her voice stay.
    func setMuted(_ on: Bool) {
        Self.queue.async {
            self.muted = on
            // Nothing heard before the change is sent after it.
            self.chunker = Chunker(inputRate: self.inputRate)
        }
    }

    /// Everything off, for good.
    func stop() {
        Self.queue.async { self.shutDown() }
    }

    /// A voice event from the core's `next`.
    func receive(_ event: VoiceEvent) {
        Self.queue.async {
            guard !self.stopped else { return }
            switch event {
            case let .speech(.play(id, pcm, rate, volume)):
                self.play(id: id, pcm: pcm, rate: rate, volume: volume)
            case let .speech(.stop(id)):
                self.halt(id)
            case let .speech(.state(listening, speaking)):
                self.update(.state(listening: listening, speaking: speaking))
            case .speechClosed:
                self.update(.closed)
            }
        }
    }

    // MARK: the engine

    private func setUp() throws {
        guard !stopped, !wired else { return }
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.playAndRecord, mode: .voiceChat, options: [.defaultToSpeaker, .allowBluetooth])
        try session.setActive(true)
        observe()
        try wire()
    }

    /// Voice processing on, the player to the speaker, the tap on the microphone, and go.
    private func wire() throws {
        let input = engine.inputNode
        // Before any format is read: voice processing changes them.
        try input.setVoiceProcessingEnabled(true)

        if !attached {
            engine.attach(player)
            attached = true
        }
        let mixer = engine.mainMixerNode
        let mixRate = mixer.outputFormat(forBus: 0).sampleRate
        guard let output = AVAudioFormat(standardFormatWithSampleRate: mixRate > 0 ? mixRate : 48_000, channels: 1)
        else { throw CoreError.bad(Self.micFailed) }
        engine.connect(player, to: mixer, format: output)
        playFormat = output

        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else { throw CoreError.bad(Self.micFailed) }
        inputRate = format.sampleRate
        chunker = Chunker(inputRate: inputRate)
        input.removeTap(onBus: 0)
        input.installTap(onBus: 0, bufferSize: 4_096, format: format) { [weak self] buffer, _ in
            // The first channel is the processed voice. Copied: the buffer is the engine's.
            guard let channels = buffer.floatChannelData else { return }
            let copy = Array(UnsafeBufferPointer(start: channels[0], count: Int(buffer.frameLength)))
            Self.queue.async { [weak self] in self?.heard(copy) }
        }
        wired = true
        engine.prepare()
        try engine.start()
        player.play()
    }

    /// The system stopped the engine (another sound took over, the headset changed): start again.
    private func restart() {
        guard !stopped, wired else { return }
        halt(nil) // what was queued is lost with the engine; the hub is told it is over
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        do {
            try AVAudioSession.sharedInstance().setActive(true)
            try wire()
        } catch {
            update(.failed(Self.micFailed))
        }
    }

    private func observe() {
        let center = NotificationCenter.default
        observers.append(center.addObserver(
            forName: AVAudioSession.interruptionNotification, object: nil, queue: nil
        ) { [weak self] note in
            guard let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                  AVAudioSession.InterruptionType(rawValue: raw) == .ended
            else { return }
            Self.queue.async { [weak self] in self?.restart() }
        })
        observers.append(center.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil
        ) { [weak self] _ in
            Self.queue.async { [weak self] in
                // Only a change that stopped the engine; starting it can post one too.
                guard let self, !self.engine.isRunning else { return }
                self.restart()
            }
        })
    }

    private func shutDown() {
        guard !stopped else { return }
        stopped = true
        for observer in observers { NotificationCenter.default.removeObserver(observer) }
        observers = []
        items = []
        if wired {
            engine.inputNode.removeTap(onBus: 0)
            player.stop()
            engine.stop()
        }
        // Also after a half-done start; harmless if the session was never ours.
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    // MARK: the microphone

    private func heard(_ input: [Float]) {
        guard !stopped, wired else { return }
        update(.level(muted ? 0 : Self.level(input)))
        guard !muted else { return }
        for chunk in chunker.push(input) { send(pcmBase64(chunk)) }
    }

    /// Loudness from -50 dB (nothing) to 0 dB (full scale).
    private static func level(_ input: [Float]) -> Float {
        guard !input.isEmpty else { return 0 }
        let power = input.reduce(Float(0)) { $0 + $1 * $1 } / Float(input.count)
        let decibels = 10 * log10(max(power, 1e-10))
        return min(max((decibels + 50) / 50, 0), 1)
    }

    // MARK: her voice

    private func play(id: String, pcm: String, rate: UInt32, volume: Float) {
        guard wired, engine.isRunning,
              let wave = samples(fromBase64: pcm),
              let sound = makeBuffer(wave, rate: rate, volume: volume)
        else {
            // Nothing will be heard, so it is over at once: the hub waits for this.
            if !items.contains(where: { $0.id == id }) { played(id) }
            return
        }
        nextToken += 1
        let item = Item(token: nextToken, id: id, buffer: sound)
        items.append(item)
        schedule(item)
        if !player.isPlaying { player.play() }
    }

    private func schedule(_ item: Item) {
        let token = item.token
        player.scheduleBuffer(item.buffer, completionCallbackType: .dataPlayedBack) { [weak self] _ in
            // Never straight from here: `player.stop()` waits for these.
            Self.queue.async { [weak self] in self?.finished(token) }
        }
    }

    /// A buffer was heard. A token no longer in the list was stopped, and is already reported.
    private func finished(_ token: Int) {
        guard !stopped, let index = items.firstIndex(where: { $0.token == token }) else { return }
        let id = items.remove(at: index).id
        if !items.contains(where: { $0.id == id }) { played(id) }
    }

    /// Stop `id`, or everything: the player's queue is cleared, what was dropped is reported
    /// finished, and anything else that was waiting is queued again.
    private func halt(_ id: String?) {
        let dropped = items.filter { id == nil || $0.id == id }
        guard !dropped.isEmpty else { return }
        let kept = items.filter { id != nil && $0.id != id }
        items = []
        player.stop()
        for gone in Set(dropped.map(\.id)) { played(gone) }
        guard engine.isRunning else {
            for lost in Set(kept.map(\.id)) { played(lost) }
            return
        }
        for item in kept {
            // A new token: the old one's completion, fired by `stop`, must not count.
            nextToken += 1
            let again = Item(token: nextToken, id: item.id, buffer: item.buffer)
            items.append(again)
            schedule(again)
        }
        player.play()
    }

    /// The wire's samples (`rate` Hz) as a buffer the player takes, at `volume`.
    private func makeBuffer(_ input: [Int16], rate: UInt32, volume: Float) -> AVAudioPCMBuffer? {
        guard !input.isEmpty, rate > 0, let output = playFormat,
              let format = AVAudioFormat(standardFormatWithSampleRate: Double(rate), channels: 1),
              let source = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(input.count)),
              let channels = source.floatChannelData
        else { return nil }
        source.frameLength = AVAudioFrameCount(input.count)
        let gain = min(max(volume, 0), 1) / 32_768
        for (i, sample) in input.enumerated() { channels[0][i] = Float(sample) * gain }
        if format.sampleRate == output.sampleRate { return source }

        let capacity = AVAudioFrameCount(Double(input.count) * output.sampleRate / format.sampleRate) + 64
        guard let converter = AVAudioConverter(from: format, to: output),
              let converted = AVAudioPCMBuffer(pcmFormat: output, frameCapacity: capacity)
        else { return nil }
        let feed = Feed(source)
        var failure: NSError?
        let status = converter.convert(to: converted, error: &failure) { _, state in
            let next = feed.take()
            state.pointee = next == nil ? .endOfStream : .haveData
            return next
        }
        guard status != .error, converted.frameLength > 0 else { return nil }
        return converted
    }
}

/// Hands the converter its one buffer, once.
private final class Feed: @unchecked Sendable {
    private var buffer: AVAudioPCMBuffer?

    init(_ buffer: AVAudioPCMBuffer) { self.buffer = buffer }

    func take() -> AVAudioPCMBuffer? {
        defer { buffer = nil }
        return buffer
    }
}
