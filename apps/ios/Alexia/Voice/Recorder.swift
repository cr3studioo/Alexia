import AVFoundation
import AlexiaKit
import Foundation

/// Records one voice note to a temporary .m4a (AAC, 16 kHz mono, ~24 kbps, at most 5 minutes).
@MainActor final class Recorder {
    static let maxSeconds: Double = 300

    private var recorder: AVAudioRecorder?
    private(set) var url: URL?

    var seconds: Double { recorder?.currentTime ?? 0 }
    var isRecording: Bool { recorder?.isRecording ?? false }

    /// Asks for the microphone the first time. False when refused or the recorder would not start.
    func start() async -> Bool {
        guard await AVAudioApplication.requestRecordPermission() else { return false }
        cancel()
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playAndRecord, mode: .default, options: [.defaultToSpeaker])
            try session.setActive(true)
            let file = FileManager.default.temporaryDirectory
                .appendingPathComponent("voice-\(UUID().uuidString).m4a")
            let settings: [String: Any] = [
                AVFormatIDKey: kAudioFormatMPEG4AAC,
                AVSampleRateKey: 16_000,
                AVNumberOfChannelsKey: 1,
                AVEncoderBitRateKey: 24_000,
            ]
            let r = try AVAudioRecorder(url: file, settings: settings)
            guard r.record(forDuration: Self.maxSeconds) else { return false }
            recorder = r
            url = file
            return true
        } catch {
            return false
        }
    }

    /// Ends the recording; the file is the caller's to read and delete.
    func stop() -> URL? {
        guard let r = recorder else { return nil }
        r.stop()
        recorder = nil
        let file = url
        url = nil
        return file
    }

    /// Ends it and deletes the file.
    func cancel() {
        if let file = stop() { try? FileManager.default.removeItem(at: file) }
    }
}
