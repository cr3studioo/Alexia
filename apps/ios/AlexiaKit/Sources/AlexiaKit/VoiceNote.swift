import Foundation

/// A recorded voice note, ready to go as a `Say` attachment.
public struct VoiceNote: Equatable, Sendable {
    public let name: String
    public let mime: String
    public let data: Data

    /// `voice-<yyyyMMdd-HHmmss>.m4a` (UTC, so the name does not depend on the phone's zone).
    /// Nil when the recording is empty or over the wire's byte limit.
    public static func make(m4a: Data, at: Date) -> VoiceNote? {
        guard !m4a.isEmpty, m4a.count <= Wire.sayBytesMax else { return nil }
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = TimeZone(identifier: "UTC")
        f.dateFormat = "yyyyMMdd-HHmmss"
        return VoiceNote(name: "voice-\(f.string(from: at)).m4a", mime: "audio/mp4", data: m4a)
    }

    /// A tap, not a note.
    public static func tooShort(seconds: Double) -> Bool { seconds < 0.5 }

    public var file: PhoneFile {
        PhoneFile(name: name, mime: mime, data: data.base64EncodedString())
    }
}
