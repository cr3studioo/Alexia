import Foundation

public enum SharedPart: Equatable, Sendable {
    case url(String)
    case text(String)
    case file(name: String, mime: String, bytes: Data)
}

public enum SharedItem {
    public static let prefix = "Shared from my iPhone:"

    /// One outbox item: text = the note, then each URL and text on its own line; files = up to
    /// `Wire.sayFilesMax` files whose raw bytes together stay within `Wire.sayBytesMax`; the rest
    /// are named in the text as "(not sent: <name>, too big)". nil when there is nothing at all.
    public static func make(note: String, parts: [SharedPart], now: Int64) -> OutboxItem? {
        let note = note.trimmingCharacters(in: .whitespacesAndNewlines)
        if note.isEmpty && parts.isEmpty { return nil }
        var lines = [note.isEmpty ? prefix : note]
        var files: [PhoneFile] = []
        var total = 0
        for part in parts {
            switch part {
            case .url(let s), .text(let s):
                lines.append(s)
            case .file(let name, let mime, let bytes):
                if files.count < Wire.sayFilesMax && total + bytes.count <= Wire.sayBytesMax {
                    total += bytes.count
                    files.append(PhoneFile(name: name, mime: mime, data: bytes.base64EncodedString()))
                } else {
                    lines.append("(not sent: \(name), too big)")
                }
            }
        }
        return OutboxItem(id: UUID().uuidString, text: lines.joined(separator: "\n"), files: files, at: now)
    }
}
