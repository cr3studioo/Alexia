import Foundation

// The Swift mirror of `alexia_mesh::phone` (v3/crates/alexia-mesh/src/phone.rs).
// One JSON object per line, tagged "t", camelCase. Change both sides together.

public typealias Ms = Int64

public struct PhoneFile: Codable, Equatable, Sendable {
    public var name: String
    public var mime: String
    public var data: String // base64
    public init(name: String, mime: String, data: String) {
        self.name = name
        self.mime = mime
        self.data = data
    }
}

public struct PhoneMessage: Codable, Equatable, Sendable {
    public var id: Int64
    public var role: String
    public var text: String
    public var at: Ms
    public init(id: Int64, role: String, text: String, at: Ms) {
        self.id = id
        self.role = role
        self.text = text
        self.at = at
    }
}

public struct PhoneButton: Codable, Equatable, Sendable {
    public var label: String
    public var data: String
    public init(label: String, data: String) {
        self.label = label
        self.data = data
    }
}

public struct PhoneNotice: Codable, Equatable, Sendable {
    public var id: Int64?
    public var text: String
    public var urgency: String
    public var at: Ms
    public var buttons: [PhoneButton]
    public var seen: Bool

    public init(id: Int64?, text: String, urgency: String, at: Ms, buttons: [PhoneButton] = [], seen: Bool = false) {
        self.id = id
        self.text = text
        self.urgency = urgency
        self.at = at
        self.buttons = buttons
        self.seen = seen
    }

    private enum CodingKeys: String, CodingKey { case id, text, urgency, at, buttons, seen }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(Int64.self, forKey: .id)
        text = try c.decode(String.self, forKey: .text)
        urgency = try c.decode(String.self, forKey: .urgency)
        at = try c.decode(Ms.self, forKey: .at)
        buttons = try c.decodeIfPresent([PhoneButton].self, forKey: .buttons) ?? []
        seen = try c.decodeIfPresent(Bool.self, forKey: .seen) ?? false
    }
}

public enum RunState: String, Codable, Sendable { case started, step, done, stopped, failed }

public struct PhoneStatus: Codable, Equatable, Sendable {
    public var running: UInt32
    public var next: String?
    public var unread: UInt32
    public var lastReply: String?
    public var at: Ms
    public init(running: UInt32, next: String?, unread: UInt32, lastReply: String?, at: Ms) {
        self.running = running
        self.next = next
        self.unread = unread
        self.lastReply = lastReply
        self.at = at
    }
}

/// Any JSON, for `sense` items (they are P5-01's shapes, built by P5-15/P5-16).
public enum JSONValue: Codable, Equatable, Sendable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([JSONValue])
    case object([String: JSONValue])

    public init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() {
            self = .null
        } else if let v = try? c.decode(Bool.self) {
            self = .bool(v)
        } else if let v = try? c.decode(Double.self) {
            self = .number(v)
        } else if let v = try? c.decode(String.self) {
            self = .string(v)
        } else if let v = try? c.decode([JSONValue].self) {
            self = .array(v)
        } else {
            self = .object(try c.decode([String: JSONValue].self))
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .null: try c.encodeNil()
        case .bool(let v): try c.encode(v)
        case .number(let v): try c.encode(v)
        case .string(let v): try c.encode(v)
        case .array(let v): try c.encode(v)
        case .object(let v): try c.encode(v)
        }
    }
}

public enum PhoneUp: Equatable, Sendable {
    case hello(after: Int64, noticesSince: Ms, appVersion: String)
    case say(id: String, text: String, files: [PhoneFile], replyTo: String?)
    case button(id: String, data: String)
    case answer(ask: String, yes: Bool)
    case stop
    case presence(idleMs: UInt64, locked: Bool)
    case sense(id: String, cap: String, items: [JSONValue])
}

extension PhoneUp: Codable {
    private enum CodingKeys: String, CodingKey {
        case t, after, noticesSince, appVersion, id, text, files, replyTo, data, ask, yes, idleMs, locked, cap, items
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decode(String.self, forKey: .t) {
        case "hello":
            self = .hello(
                after: try c.decode(Int64.self, forKey: .after),
                noticesSince: try c.decode(Ms.self, forKey: .noticesSince),
                appVersion: try c.decode(String.self, forKey: .appVersion))
        case "say":
            self = .say(
                id: try c.decode(String.self, forKey: .id),
                text: try c.decode(String.self, forKey: .text),
                files: try c.decodeIfPresent([PhoneFile].self, forKey: .files) ?? [],
                replyTo: try c.decodeIfPresent(String.self, forKey: .replyTo))
        case "button":
            self = .button(id: try c.decode(String.self, forKey: .id), data: try c.decode(String.self, forKey: .data))
        case "answer":
            self = .answer(ask: try c.decode(String.self, forKey: .ask), yes: try c.decode(Bool.self, forKey: .yes))
        case "stop":
            self = .stop
        case "presence":
            self = .presence(
                idleMs: try c.decode(UInt64.self, forKey: .idleMs),
                locked: try c.decode(Bool.self, forKey: .locked))
        case "sense":
            self = .sense(
                id: try c.decode(String.self, forKey: .id),
                cap: try c.decode(String.self, forKey: .cap),
                items: try c.decode([JSONValue].self, forKey: .items))
        case let other:
            throw DecodingError.dataCorruptedError(forKey: .t, in: c, debugDescription: "unknown tag \(other)")
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case let .hello(after, noticesSince, appVersion):
            try c.encode("hello", forKey: .t)
            try c.encode(after, forKey: .after)
            try c.encode(noticesSince, forKey: .noticesSince)
            try c.encode(appVersion, forKey: .appVersion)
        case let .say(id, text, files, replyTo):
            try c.encode("say", forKey: .t)
            try c.encode(id, forKey: .id)
            try c.encode(text, forKey: .text)
            try c.encode(files, forKey: .files)
            try c.encodeIfPresent(replyTo, forKey: .replyTo)
        case let .button(id, data):
            try c.encode("button", forKey: .t)
            try c.encode(id, forKey: .id)
            try c.encode(data, forKey: .data)
        case let .answer(ask, yes):
            try c.encode("answer", forKey: .t)
            try c.encode(ask, forKey: .ask)
            try c.encode(yes, forKey: .yes)
        case .stop:
            try c.encode("stop", forKey: .t)
        case let .presence(idleMs, locked):
            try c.encode("presence", forKey: .t)
            try c.encode(idleMs, forKey: .idleMs)
            try c.encode(locked, forKey: .locked)
        case let .sense(id, cap, items):
            try c.encode("sense", forKey: .t)
            try c.encode(id, forKey: .id)
            try c.encode(cap, forKey: .cap)
            try c.encode(items, forKey: .items)
        }
    }
}

public enum PhoneDown: Equatable, Sendable {
    case history(session: Int64, messages: [PhoneMessage])
    case notices(items: [PhoneNotice])
    case draft(text: String?)
    case reply(id: String, text: String, files: [PhoneFile])
    case notice(PhoneNotice)
    case ask(ask: String, text: String)
    case took(id: String)
    case run(run: String, state: RunState, step: UInt32, summary: String)
    case status(PhoneStatus)
}

extension PhoneDown: Codable {
    private enum CodingKeys: String, CodingKey {
        case t, session, messages, items, text, id, files, notice, ask, run, state, step, summary, status
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decode(String.self, forKey: .t) {
        case "history":
            self = .history(
                session: try c.decode(Int64.self, forKey: .session),
                messages: try c.decode([PhoneMessage].self, forKey: .messages))
        case "notices":
            self = .notices(items: try c.decode([PhoneNotice].self, forKey: .items))
        case "draft":
            self = .draft(text: try c.decodeIfPresent(String.self, forKey: .text))
        case "reply":
            self = .reply(
                id: try c.decode(String.self, forKey: .id),
                text: try c.decode(String.self, forKey: .text),
                files: try c.decodeIfPresent([PhoneFile].self, forKey: .files) ?? [])
        case "notice":
            self = .notice(try c.decode(PhoneNotice.self, forKey: .notice))
        case "ask":
            self = .ask(ask: try c.decode(String.self, forKey: .ask), text: try c.decode(String.self, forKey: .text))
        case "took":
            self = .took(id: try c.decode(String.self, forKey: .id))
        case "run":
            self = .run(
                run: try c.decode(String.self, forKey: .run),
                state: try c.decode(RunState.self, forKey: .state),
                step: try c.decode(UInt32.self, forKey: .step),
                summary: try c.decode(String.self, forKey: .summary))
        case "status":
            self = .status(try c.decode(PhoneStatus.self, forKey: .status))
        case let other:
            throw DecodingError.dataCorruptedError(forKey: .t, in: c, debugDescription: "unknown tag \(other)")
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case let .history(session, messages):
            try c.encode("history", forKey: .t)
            try c.encode(session, forKey: .session)
            try c.encode(messages, forKey: .messages)
        case let .notices(items):
            try c.encode("notices", forKey: .t)
            try c.encode(items, forKey: .items)
        case let .draft(text):
            try c.encode("draft", forKey: .t)
            try c.encode(text, forKey: .text) // null clears, like the Rust side
        case let .reply(id, text, files):
            try c.encode("reply", forKey: .t)
            try c.encode(id, forKey: .id)
            try c.encode(text, forKey: .text)
            try c.encode(files, forKey: .files)
        case let .notice(notice):
            try c.encode("notice", forKey: .t)
            try c.encode(notice, forKey: .notice)
        case let .ask(ask, text):
            try c.encode("ask", forKey: .t)
            try c.encode(ask, forKey: .ask)
            try c.encode(text, forKey: .text)
        case let .took(id):
            try c.encode("took", forKey: .t)
            try c.encode(id, forKey: .id)
        case let .run(run, state, step, summary):
            try c.encode("run", forKey: .t)
            try c.encode(run, forKey: .run)
            try c.encode(state, forKey: .state)
            try c.encode(step, forKey: .step)
            try c.encode(summary, forKey: .summary)
        case let .status(status):
            try c.encode("status", forKey: .t)
            try c.encode(status, forKey: .status)
        }
    }
}

public enum Wire {
    /// One line, no trailing newline. Keys sorted so tests compare strings.
    public static func encode(_ up: PhoneUp) -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        guard let data = try? encoder.encode(up), let line = String(data: data, encoding: .utf8) else {
            preconditionFailure("the phone's wire types always encode")
        }
        return line
    }

    /// nil for malformed JSON or an unknown "t" (a newer hub): the caller ignores the line.
    public static func decode(_ line: String) -> PhoneDown? {
        try? JSONDecoder().decode(PhoneDown.self, from: Data(line.utf8))
    }

    /// The limits P5-02 enforces; the app checks before sending.
    public static let sayFilesMax = 4
    public static let sayBytesMax = 8 * 1024 * 1024
    public static let senseItemsMax = 500
}
