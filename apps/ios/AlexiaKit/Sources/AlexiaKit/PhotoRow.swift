import Foundation

/// One `photos.index` item (P5-01): what the phone learned about a photo. Never the photo.
public struct PhotoRow: Codable, Equatable, Sendable {
    public var id: String
    public var takenAt: Int64
    public var labels: [String]
    public var text: String?
    public var lat: Double?
    public var lon: Double?
    public var kind: String

    /// Labels under this confidence are dropped.
    public static let minConfidence: Float = 0.3

    /// Applies every limit: labels deduplicated case-insensitively, the best first as given,
    /// cut to 10 and each to 40 chars; text whitespace-collapsed and cut to 500; lat/lon rounded
    /// to 3 decimals; an empty text becomes nil.
    public static func make(id: String, takenAt: Int64, labels: [(String, Float)], text: [String],
                            lat: Double?, lon: Double?, kind: String) -> PhotoRow {
        var seen = Set<String>()
        var out: [String] = []
        for (raw, confidence) in labels where confidence >= minConfidence {
            let label = String(collapse(raw.replacingOccurrences(of: "_", with: " ")).prefix(40))
            if label.isEmpty || !seen.insert(label.lowercased()).inserted { continue }
            out.append(label)
            if out.count == 10 { break }
        }
        let joined = collapse(text.joined(separator: " "))
        return PhotoRow(
            id: id, takenAt: takenAt, labels: out,
            text: joined.isEmpty ? nil : String(joined.prefix(500)),
            lat: lat.map(round3), lon: lon.map(round3), kind: kind)
    }

    /// The `photos.index` item (absent optionals omitted).
    public var json: JSONValue {
        var o: [String: JSONValue] = [
            "id": .string(id),
            "takenAt": .number(Double(takenAt)),
            "labels": .array(labels.map { .string($0) }),
            "kind": .string(kind),
        ]
        if let text { o["text"] = .string(text) }
        if let lat { o["lat"] = .number(lat) }
        if let lon { o["lon"] = .number(lon) }
        return .object(o)
    }

    private static func collapse(_ s: String) -> String {
        s.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    private static func round3(_ v: Double) -> Double { (v * 1000).rounded() / 1000 }
}

public struct PhotoCursor: Codable, Equatable, Sendable {
    /// The creation date of the newest asset already taken by the hub; indexing goes oldest → newest after it.
    public var through: Int64
    public var pending: [PhotoRow]    // made but not yet Took

    public init(through: Int64 = 0, pending: [PhotoRow] = []) {
        self.through = through
        self.pending = pending
    }
}
