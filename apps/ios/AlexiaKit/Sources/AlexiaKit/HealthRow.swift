import CryptoKit
import Foundation

/// One `HealthItem` for the hub's `health.record` (D-P7-8). Times are Unix ms.
public struct HealthRow: Codable, Equatable, Sendable {
    public let id: String
    public let kind: String // "sleep" | "workout" | "steps" | "restingHr"
    public let start: Int64
    public let end: Int64
    public let value: Double?
    public let unit: String?
    public let stage: String?
    public let activity: String?
    public let device: String?

    public init(id: String, kind: String, start: Int64, end: Int64, value: Double? = nil, unit: String? = nil,
                stage: String? = nil, activity: String? = nil, device: String? = nil) {
        self.id = id
        self.kind = kind
        self.start = start
        self.end = end
        self.value = value
        self.unit = unit
        self.stage = stage
        self.activity = activity
        self.device = device
    }
}

public enum HealthStage {
    /// HKCategoryValueSleepAnalysis raw value → "inBed"|"asleep"|"awake"|"core"|"deep"|"rem"
    public static func name(_ raw: Int) -> String? {
        let names = ["inBed", "asleep", "awake", "core", "deep", "rem"]
        return names.indices.contains(raw) ? names[raw] : nil
    }
}

/// Rows waiting to go to the hub: a JSON-lines file, oldest first, one row per id. Never logs a value.
public struct HealthBuffer: Sendable {
    public static let batchMax = 500

    private let file: URL

    public init(file: URL) { self.file = file }

    /// A row with a known id replaces the waiting one, unless it ends earlier.
    public func append(_ new: [HealthRow]) throws {
        guard !new.isEmpty else { return }
        // An unreadable file (a locked phone) must throw here, not be overwritten.
        var rows = FileManager.default.fileExists(atPath: file.path) ? Self.decode(try Data(contentsOf: file)) : []
        var at: [String: Int] = [:]
        for (i, r) in rows.enumerated() { at[r.id] = i }
        for r in new {
            if let i = at[r.id] {
                if r.end >= rows[i].end { rows[i] = r }
            } else {
                at[r.id] = rows.count
                rows.append(r)
            }
        }
        try write(rows)
    }

    public func count() -> Int { all().count }

    /// The id follows the content: the hub takes a repeated batch id without writing it again.
    public func batch(max: Int) -> (id: String, rows: [HealthRow])? {
        let rows = Array(all().prefix(Swift.min(Swift.max(max, 0), Self.batchMax)))
        guard !rows.isEmpty, let data = try? Self.lines(rows) else { return nil }
        let hash = SHA256.hash(data: data).prefix(12).map { String(format: "%02x", $0) }.joined()
        return ("h-\(hash)-\(rows.count)", rows)
    }

    /// Drops exactly what was sent: a row replaced since then stays for the next batch.
    public func drop(_ sent: [HealthRow]) throws {
        var byID: [String: HealthRow] = [:]
        for r in sent { byID[r.id] = r }
        let rows = Self.decode(try Data(contentsOf: file))
        try write(rows.filter { byID[$0.id] != $0 })
    }

    public static func items(_ rows: [HealthRow]) throws -> [JSONValue] {
        try JSONDecoder().decode([JSONValue].self, from: JSONEncoder().encode(rows))
    }

    /// Every readable line; a broken one is skipped.
    private func all() -> [HealthRow] {
        guard let data = try? Data(contentsOf: file) else { return [] }
        return Self.decode(data)
    }

    private static func decode(_ data: Data) -> [HealthRow] {
        let decoder = JSONDecoder()
        return data.split(separator: 0x0A).compactMap { try? decoder.decode(HealthRow.self, from: Data($0)) }
    }

    private static func lines(_ rows: [HealthRow]) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        var data = Data()
        for r in rows {
            data.append(try encoder.encode(r))
            data.append(0x0A)
        }
        return data
    }

    private func write(_ rows: [HealthRow]) throws {
        let fm = FileManager.default
        try fm.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Self.lines(rows).write(to: file, options: .atomic)
        try? fm.setAttributes(
            [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication], ofItemAtPath: file.path)
    }
}
