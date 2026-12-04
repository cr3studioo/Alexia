import Foundation

public struct DigestNote: Equatable, Sendable {
    public var title: String
    public var body: String
    public var buttons: [PhoneButton]
    public var noticeId: Int64?
    public var ids: [Int64]
    public init(title: String, body: String, buttons: [PhoneButton], noticeId: Int64?, ids: [Int64]) {
        self.title = title
        self.body = body
        self.buttons = buttons
        self.noticeId = noticeId
        self.ids = ids
    }
}

public enum Digest {
    static let lineLimit = 80
    static let lineMax = 5

    /// Notices not `seen`, not already shown, newest first as the hub sends them. nil when none are left.
    public static func make(_ items: [PhoneNotice], shown: Set<Int64>) -> DigestNote? {
        let fresh = items.filter { n in
            if n.seen { return false }
            if let id = n.id, shown.contains(id) { return false }
            return true
        }
        guard let newest = fresh.first else { return nil }
        let ids = fresh.compactMap(\.id)
        if fresh.count == 1 {
            return DigestNote(title: "Alexia", body: newest.text, buttons: newest.buttons, noticeId: newest.id, ids: ids)
        }
        var lines = fresh.prefix(lineMax).map { cut($0.text) }
        if fresh.count > lineMax { lines.append("…and \(fresh.count - lineMax) more") }
        return DigestNote(
            title: "\(fresh.count) things from Alexia", body: lines.joined(separator: "\n"),
            buttons: newest.buttons, noticeId: newest.id, ids: ids)
    }

    private static func cut(_ text: String) -> String {
        text.count > lineLimit ? String(text.prefix(lineLimit)) + "…" : text
    }
}
