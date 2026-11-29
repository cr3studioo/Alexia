import Foundation

/// What the widget shows. The app writes it into the app group; the widget only reads it.
public struct Snapshot: Codable, Equatable, Sendable {
    public var lastReply: String?
    public var running: UInt32
    public var next: String?
    public var unread: UInt32
    public var at: Int64
    public var reachable: Bool

    public init(lastReply: String?, running: UInt32, next: String?, unread: UInt32, at: Int64, reachable: Bool) {
        self.lastReply = lastReply
        self.running = running
        self.next = next
        self.unread = unread
        self.at = at
        self.reachable = reachable
    }

    public static func from(_ s: PhoneStatus, reachable: Bool) -> Snapshot {
        Snapshot(
            lastReply: s.lastReply.map(plain).flatMap { $0.isEmpty ? nil : $0 },
            running: s.running, next: s.next, unread: s.unread, at: s.at, reachable: reachable)
    }

    /// Markdown marks stripped, whitespace collapsed, first 140 characters.
    static func plain(_ text: String) -> String {
        var t = text.replacingOccurrences(of: #"!?\[([^\]]*)\]\([^)]*\)"#, with: "$1", options: .regularExpression)
        t = t.replacingOccurrences(of: #"(?m)^\s{0,3}(#{1,6}|>|[-*+])\s+"#, with: "", options: .regularExpression)
        t = String(t.filter { !"*_`~#".contains($0) })
        t = t.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return String(t.prefix(140))
    }

    public func write(to url: URL) throws {
        try JSONEncoder().encode(self).write(to: url, options: .atomic)
    }

    public static func read(from url: URL) -> Snapshot? {
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(Snapshot.self, from: data)
    }

    public static func age(at: Int64, now: Int64) -> String {
        let secs = max(0, (now - at) / 1000)
        if secs < 60 { return "Updated just now" }
        if secs <= 3600 { return "Updated \(secs / 60) min ago" }
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "HH:mm"
        return "Updated at " + f.string(from: Date(timeIntervalSince1970: Double(at) / 1000))
    }
}

/// Decides what the app does with its Live Activity for each `run` line.
public struct RunTracker: Equatable, Sendable {
    public enum Action: Equatable, Sendable {
        case start(run: String)
        case update(run: String, step: UInt32, summary: String)
        case end(run: String, state: RunState)
    }

    private var known: Set<String> = []

    public init() {}

    public mutating func apply(run: String, state: RunState, step: UInt32, summary: String, inFront: Bool) -> Action? {
        switch state {
        case .started:
            guard inFront, !known.contains(run) else { return nil }
            known.insert(run)
            return .start(run: run)
        case .step:
            return known.contains(run) ? .update(run: run, step: step, summary: summary) : nil
        case .done, .stopped, .failed:
            return known.remove(run) != nil ? .end(run: run, state: state) : nil
        }
    }

    public mutating func reconcile(running: UInt32) -> [Action] {
        guard running == 0 else { return [] }
        let gone = known.sorted()
        known.removeAll()
        return gone.map { .end(run: $0, state: .done) }
    }
}
