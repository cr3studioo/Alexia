import AVFoundation
import AlexiaKit
import Foundation

/// Records one voice note to a temporary .wav (16-bit PCM, 16 kHz mono, at most 4 minutes).
/// WAV because the voice plugin's Whisper reads wav, mp3, flac and ogg, not m4a; 4 minutes
/// (~7.7 MB) keeps it under the wire's 8 MB `Say` limit.
@MainActor final class Recorder {
    static let maxSeconds: Double = 240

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
                .appendingPathComponent("voice-\(UUID().uuidString).wav")
            let settings: [String: Any] = [
                AVFormatIDKey: kAudioFormatLinearPCM,
                AVSampleRateKey: 16_000,
                AVNumberOfChannelsKey: 1,
                AVLinearPCMBitDepthKey: 16,
                AVLinearPCMIsFloatKey: false,
                AVLinearPCMIsBigEndianKey: false,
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
