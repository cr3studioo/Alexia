import Foundation

public struct PlacePoint: Codable, Equatable, Sendable {
    public var at: Int64
    public var lat: Double
    public var lon: Double
    public var accuracy: Double
    public var kind: String // "point" | "arrive" | "leave"

    public init(at: Int64, lat: Double, lon: Double, accuracy: Double, kind: String) {
        self.at = at
        self.lat = lat
        self.lon = lon
        self.accuracy = accuracy
        self.kind = kind
    }
}

/// Points waiting to go to the hub: a JSON-lines file, oldest first. Never logs a coordinate.
public struct PlaceBuffer: Sendable {
    /// Points worse than this accuracy (metres) are not kept.
    public static let worstAccuracy: Double = 1000
    public static let batchMax = 500

    private let file: URL

    public init(file: URL) { self.file = file }

    public func append(_ p: PlacePoint) throws {
        guard p.accuracy >= 0, p.accuracy <= Self.worstAccuracy else { return }
        let fm = FileManager.default
        try fm.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        var line = try JSONEncoder().encode(p)
        line.append(0x0A)
        if fm.fileExists(atPath: file.path) {
            let h = try FileHandle(forWritingTo: file)
            defer { try? h.close() }
            try h.seekToEnd()
            try h.write(contentsOf: line)
        } else {
            try line.write(to: file, options: .atomic)
            try? fm.setAttributes(
                [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication], ofItemAtPath: file.path)
        }
    }

    public func count() -> Int { all().count }

    public func batch(max: Int) -> (id: String, points: [PlacePoint])? {
        let points = Array(all().prefix(Swift.min(Swift.max(max, 0), Self.batchMax)))
        guard let first = points.first, let last = points.last else { return nil }
        return ("p-\(first.at)-\(last.at)-\(points.count)", points)
    }

    public func drop(batch id: String) {
        let points = all()
        // The id is "p-<first>-<last>-<count>": the count says how many to cut from the front.
        guard let n = Int(id.split(separator: "-").last ?? ""), n > 0, n <= points.count,
              let b = batch(max: n), b.id == id
        else { return }
        write(Array(points.dropFirst(n)))
    }

    public static func items(_ points: [PlacePoint]) -> [JSONValue] {
        points.map {
            .object([
                "at": .number(Double($0.at)), "lat": .number($0.lat), "lon": .number($0.lon),
                "accuracy": .number($0.accuracy), "kind": .string($0.kind),
            ])
        }
    }

    /// Every readable line; a broken one is skipped.
    private func all() -> [PlacePoint] {
        guard let data = try? Data(contentsOf: file) else { return [] }
        let decoder = JSONDecoder()
        return data.split(separator: 0x0A).compactMap { try? decoder.decode(PlacePoint.self, from: Data($0)) }
    }

    private func write(_ points: [PlacePoint]) {
        let encoder = JSONEncoder()
        var data = Data()
        for p in points {
            if let line = try? encoder.encode(p) {
                data.append(line)
                data.append(0x0A)
            }
        }
        try? data.write(to: file, options: .atomic)
        try? FileManager.default.setAttributes(
            [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication], ofItemAtPath: file.path)
    }
}
