import Foundation

/// One bubble of the owner's conversation (CH-17).
public struct Line: Identifiable, Equatable, Sendable {
    public enum Who: String, Sendable { case me, her }
    /// "m<message id>" from History, "r<reply id>" from Reply, the Say's UUID for one sent from here.
    public var id: String
    public var who: Who
    /// Markdown for `her`.
    public var text: String
    public var files: [PhoneFile]
    public var at: Int64
    /// A Say not yet Took.
    public var pending: Bool

    public init(id: String, who: Who, text: String, files: [PhoneFile], at: Int64, pending: Bool) {
        self.id = id
        self.who = who
        self.text = text
        self.files = files
        self.at = at
        self.pending = pending
    }
}

/// The conversation as the phone shows it: ordering, merging and de-duplication, with no UI.
public struct Transcript: Equatable, Sendable {
    public private(set) var lines: [Line] = []
    /// The answer as it is being written (plain text), or nil.
    public private(set) var draft: String?
    /// A reply line that History took the place of → the history line's id, so a later edit of
    /// that reply changes the line instead of adding a second one.
    private var replaced: [String: String] = [:]

    /// At most 500 lines kept (oldest dropped).
    public static let keep = 500

    /// How far the PC's clock may be behind the phone's for a history message to still be the
    /// one a local line shows. Anything older is an earlier message with the same words.
    private static let clockSlackMs: Int64 = 10 * 60 * 1000

    public init() {}

    /// History replaces nothing it already has: each message becomes "m<id>" once; a line with
    /// the same text from the same side that is not yet from History (a Say sent from this
    /// phone, or a Reply received live) is dropped in favour of the history line.
    public mutating func apply(_ down: PhoneDown) {
        apply(down, now: Int64(Date().timeIntervalSince1970 * 1000))
    }

    mutating func apply(_ down: PhoneDown, now: Int64) {
        switch down {
        case let .history(_, messages):
            merge(messages)
        case let .draft(text):
            draft = text
        case let .reply(id, text, files):
            draft = nil
            upsertReply(id: "r" + id, text: text, files: files, now: now)
        case let .took(id):
            if let i = lines.firstIndex(where: { $0.id == id && $0.pending }) {
                lines[i].pending = false
            }
        default:
            break
        }
    }

    /// A message just sent from this phone: a pending `me` line.
    public mutating func sending(id: String, text: String, at: Int64) {
        lines.removeAll { $0.id == id }
        lines.append(Line(id: id, who: .me, text: text, files: [], at: at, pending: true))
        trim()
    }

    /// The photo ids in a reply: `alexia://photo/<id>` links, percent-decoded, each once, in order.
    public static func photoIds(in markdown: String) -> [String] {
        let ends = "()[]<>\"'`"
        var ids: [String] = []
        for part in markdown.components(separatedBy: "alexia://photo/").dropFirst() {
            var raw = part.prefix { !$0.isWhitespace && !ends.contains($0) }
            // A bare link at the end of a sentence.
            while let last = raw.last, ".,;:!?*".contains(last) { raw = raw.dropLast() }
            let id = String(raw).removingPercentEncoding ?? String(raw)
            if !id.isEmpty, !ids.contains(id) { ids.append(id) }
        }
        return ids
    }

    private mutating func merge(_ messages: [PhoneMessage]) {
        for message in messages {
            let who: Line.Who
            switch message.role {
            case "user": who = .me
            case "assistant": who = .her
            default: continue
            }
            let id = "m\(message.id)"
            if lines.contains(where: { $0.id == id }) { continue }
            var line = Line(id: id, who: who, text: message.text, files: [], at: message.at, pending: false)
            let words = Self.trimmed(message.text)
            // Oldest local line first. A UUID never starts with "m".
            if let i = lines.firstIndex(where: {
                !$0.id.hasPrefix("m") && $0.who == who && Self.trimmed($0.text) == words
                    && message.at >= $0.at - Self.clockSlackMs
            }) {
                let local = lines.remove(at: i)
                // History carries no files; keep the pictures that came with the live reply.
                line.files = local.files
                if local.id.hasPrefix("r") { replaced[local.id] = id }
            }
            lines.append(line)
        }
        // By time; lines of the same millisecond keep the order they came in.
        lines = lines.enumerated()
            .sorted { ($0.element.at, $0.offset) < ($1.element.at, $1.offset) }
            .map { $0.element }
        trim()
    }

    private mutating func upsertReply(id: String, text: String, files: [PhoneFile], now: Int64) {
        let target = replaced[id] ?? id
        if let i = lines.firstIndex(where: { $0.id == target }) {
            lines[i].text = text
            lines[i].files = files
        } else {
            // A Reply has no time of its own: now, and never before the line above it.
            let at = max(now, lines.last?.at ?? now)
            lines.append(Line(id: id, who: .her, text: text, files: files, at: at, pending: false))
            trim()
        }
    }

    private mutating func trim() {
        guard lines.count > Self.keep else { return }
        lines.removeFirst(lines.count - Self.keep)
        if !replaced.isEmpty {
            let kept = Set(lines.map(\.id))
            replaced = replaced.filter { kept.contains($0.value) }
        }
    }

    private static func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
