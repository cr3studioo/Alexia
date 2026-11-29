import Foundation

/// A message the share extension (or Siri) left for the app to send.
public struct OutboxItem: Codable, Equatable, Sendable {
    public var id: String
    public var text: String
    public var files: [PhoneFile]
    public var at: Int64
    public init(id: String, text: String, files: [PhoneFile], at: Int64) {
        self.id = id
        self.text = text
        self.files = files
        self.at = at
    }
}

public struct Outbox: Sendable {
    let folder: URL

    public init(folder: URL) { self.folder = folder }

    /// Writes <folder>/<id>.json atomically (write to .tmp, then rename).
    public func put(_ item: OutboxItem) throws {
        let fm = FileManager.default
        try fm.createDirectory(at: folder, withIntermediateDirectories: true)
        let final = folder.appendingPathComponent("\(item.id).json")
        let tmp = folder.appendingPathComponent("\(item.id).json.tmp")
        try JSONEncoder().encode(item).write(to: tmp)
        if fm.fileExists(atPath: final.path) {
            _ = try fm.replaceItemAt(final, withItemAt: tmp)
        } else {
            try fm.moveItem(at: tmp, to: final)
        }
    }

    /// Oldest first; unreadable files are skipped (and left).
    public func all() -> [OutboxItem] {
        let urls = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        return urls
            .filter { $0.pathExtension == "json" }
            .compactMap { try? JSONDecoder().decode(OutboxItem.self, from: Data(contentsOf: $0)) }
            .sorted { ($0.at, $0.id) < ($1.at, $1.id) }
    }

    public func remove(id: String) {
        try? FileManager.default.removeItem(at: folder.appendingPathComponent("\(id).json"))
    }

    /// The `say` line for an item.
    public static func up(_ item: OutboxItem) -> PhoneUp {
        .say(id: item.id, text: item.text, files: item.files, replyTo: nil)
    }
}
