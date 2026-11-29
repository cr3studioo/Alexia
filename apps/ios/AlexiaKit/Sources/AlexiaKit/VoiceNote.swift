import Foundation

/// A recorded voice note, ready to go as a `Say` attachment.
public struct VoiceNote: Equatable, Sendable {
    public let name: String
    public let mime: String
    public let data: Data

    /// `voice-<yyyyMMdd-HHmmss>.wav` (UTC, so the name does not depend on the phone's zone).
    /// Nil when the recording is empty or over the wire's byte limit.
    public static func make(wav: Data, at: Date) -> VoiceNote? {
        guard !wav.isEmpty, wav.count <= Wire.sayBytesMax else { return nil }
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = TimeZone(identifier: "UTC")
        f.dateFormat = "yyyyMMdd-HHmmss"
        return VoiceNote(name: "voice-\(f.string(from: at)).wav", mime: "audio/wav", data: wav)
    }

    /// A tap, not a note.
    public static func tooShort(seconds: Double) -> Bool { seconds < 0.5 }

    public var file: PhoneFile {
        PhoneFile(name: name, mime: mime, data: data.base64EncodedString())
    }
}
