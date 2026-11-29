import Foundation

/// What Siri says: Markdown made into plain, short, speakable sentences.
public enum Speakable {
    static let codeSentence = "There's code in the app."
    static let moreSuffix = " More in the app."

    /// Markdown → a sentence to speak: drops **, __, *, _, `, fences (says "There's code in the
    /// app." instead), headings' #, list bullets; [t](u) → t; bare URLs → "a link"; list items end
    /// with a period; whitespace collapses; cut at a sentence end at or before `max` characters,
    /// else at a word, then " More in the app." is added.
    public static func make(_ markdown: String, max: Int = 400) -> String {
        var s = markdown.replacingOccurrences(of: "\r\n", with: "\n")
        s = s.replacingOccurrences(
            of: "```[\\s\\S]*?(```|\\z)", with: "\n\(codeSentence)\n", options: .regularExpression)

        var parts: [String] = []
        for raw in s.split(separator: "\n", omittingEmptySubsequences: true) {
            var line = String(raw).trimmingCharacters(in: .whitespaces)
            line = line.replacingOccurrences(of: "^#{1,6}\\s+", with: "", options: .regularExpression)
            let bullet = line.range(of: "^([-*+]|\\d+[.)])\\s+", options: .regularExpression)
            if let bullet { line.removeSubrange(bullet) }
            line = line.replacingOccurrences(
                of: "!?\\[([^\\]]*)\\]\\([^)]*\\)", with: "$1", options: .regularExpression)
            line = line.replacingOccurrences(
                of: "(https?://|www\\.)[^\\s)]+", with: "a link", options: .regularExpression)
            line = line.replacingOccurrences(of: "\\*+|`+|__+", with: "", options: .regularExpression)
            // A lone underscore at a word edge is emphasis; one inside a word (snake_case) stays.
            line = line.replacingOccurrences(
                of: "(?<![\\p{L}\\p{N}])_+|_+(?![\\p{L}\\p{N}])", with: "", options: .regularExpression)
            line = line.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            if line.isEmpty { continue }
            if bullet != nil, let last = line.last, !".!?:;".contains(last) { line += "." }
            parts.append(line)
        }
        let text = parts.joined(separator: " ")
        let chars = Array(text)
        if chars.count <= max { return text }

        let head = Array(chars.prefix(max))
        var cut: Int?
        for i in stride(from: head.count - 1, through: 0, by: -1) where ".!?".contains(head[i]) {
            let next = i + 1 < chars.count ? chars[i + 1] : " "
            if next == " " {
                cut = i + 1
                break
            }
        }
        if cut == nil { cut = head.lastIndex(of: " ") ?? head.count }
        var out = String(head.prefix(cut ?? head.count)).trimmingCharacters(in: .whitespaces)
        if let last = out.last, ",;:-".contains(last) { out.removeLast() }
        return out + moreSuffix
    }
}
