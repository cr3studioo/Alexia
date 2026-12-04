import XCTest
@testable import AlexiaKit

final class TranscriptTests: XCTestCase {
    private func message(_ id: Int64, _ role: String, _ text: String, at: Int64) -> PhoneMessage {
        PhoneMessage(id: id, role: role, text: text, at: at)
    }

    private func history(_ messages: [PhoneMessage]) -> PhoneDown {
        .history(session: 1, messages: messages)
    }

    func testHistoryOnce() {
        var t = Transcript()
        // Newest first on purpose: the transcript orders by time itself.
        let h = history([message(2, "assistant", "hello", at: 200), message(1, "user", "hi", at: 100)])
        t.apply(h)
        t.apply(h)
        XCTAssertEqual(t.lines.map(\.id), ["m1", "m2"])
        XCTAssertEqual(t.lines.map(\.who), [.me, .her])
        XCTAssertEqual(t.lines.map(\.text), ["hi", "hello"])
        XCTAssertEqual(t.lines.map(\.pending), [false, false])
    }

    func testPendingReplacedByHistory() {
        var t = Transcript()
        t.sending(id: "A1", text: "hi", at: 100)
        XCTAssertEqual(t.lines.map(\.pending), [true])
        t.apply(history([message(7, "user", "hi", at: 150)]))
        XCTAssertEqual(t.lines.map(\.id), ["m7"])
        XCTAssertEqual(t.lines.map(\.pending), [false])
    }

    func testTookLineReplacedByHistory() {
        var t = Transcript()
        t.sending(id: "A1", text: "hi", at: 100)
        t.apply(.took(id: "A1"))
        t.apply(history([message(7, "user", "hi", at: 150)]))
        XCTAssertEqual(t.lines.map(\.id), ["m7"])
    }

    func testSameWordsTwiceStayTwo() {
        var t = Transcript()
        t.sending(id: "A1", text: "ok", at: 100)
        t.sending(id: "A2", text: "ok", at: 200)
        t.apply(history([message(3, "user", "ok", at: 110)]))
        XCTAssertEqual(t.lines.map(\.id), ["m3", "A2"])
        XCTAssertEqual(t.lines.map(\.pending), [false, true])
    }

    func testOlderHistoryLeavesPendingLine() {
        var t = Transcript()
        let now: Int64 = 100_000_000
        t.sending(id: "A1", text: "ok", at: now)
        // The same words from long before: not this message.
        t.apply(history([message(3, "user", "ok", at: now - 3_600_000)]))
        XCTAssertEqual(t.lines.map(\.id), ["m3", "A1"])
        XCTAssertEqual(t.lines.map(\.pending), [false, true])
    }

    func testTookClearsPending() {
        var t = Transcript()
        t.sending(id: "A1", text: "one", at: 100)
        t.sending(id: "A2", text: "two", at: 200)
        t.apply(.took(id: "A1"))
        XCTAssertEqual(t.lines.map(\.id), ["A1", "A2"])
        XCTAssertEqual(t.lines.map(\.pending), [false, true])
        t.apply(.took(id: "unknown"))
        XCTAssertEqual(t.lines.map(\.pending), [false, true])
    }

    func testReplyReplacesSameId() {
        var t = Transcript()
        t.apply(.reply(id: "1", text: "first", files: []))
        t.apply(.draft(text: "again"))
        t.apply(.reply(id: "1", text: "second", files: []))
        XCTAssertEqual(t.lines.map(\.id), ["r1"])
        XCTAssertEqual(t.lines.map(\.text), ["second"])
        XCTAssertEqual(t.lines.map(\.who), [.her])
        XCTAssertNil(t.draft)
    }

    func testDraftThenReply() {
        var t = Transcript()
        t.apply(.draft(text: "wri"))
        XCTAssertEqual(t.draft, "wri")
        XCTAssertTrue(t.lines.isEmpty)
        t.apply(.reply(id: "9", text: "written", files: []))
        XCTAssertNil(t.draft)
        XCTAssertEqual(t.lines.map(\.text), ["written"])
        t.apply(.draft(text: "more"))
        t.apply(.draft(text: nil))
        XCTAssertNil(t.draft)
    }

    func testReplyNeverSortsAboveTheLineBefore() {
        var t = Transcript()
        t.sending(id: "A1", text: "hi", at: 5_000)
        t.apply(.reply(id: "1", text: "hello", files: []), now: 4_000) // a clock that stepped back
        XCTAssertEqual(t.lines.map(\.at), [5_000, 5_000])
        t.apply(history([message(1, "user", "earlier", at: 10)]))
        XCTAssertEqual(t.lines.map(\.id), ["m1", "A1", "r1"])
    }

    func testHistoryTakesTheLiveReplyAndKeepsItsFiles() {
        var t = Transcript()
        let picture = PhoneFile(name: "a.png", mime: "image/png", data: "aGk=")
        t.apply(.reply(id: "1", text: "here", files: [picture]), now: 1_000_000)
        t.apply(history([message(4, "assistant", "here", at: 999_000)]))
        XCTAssertEqual(t.lines.map(\.id), ["m4"])
        XCTAssertEqual(t.lines.first?.files, [picture])
        // A later edit of that reply changes the same line.
        t.apply(.reply(id: "1", text: "here, edited", files: []), now: 1_001_000)
        XCTAssertEqual(t.lines.map(\.id), ["m4"])
        XCTAssertEqual(t.lines.map(\.text), ["here, edited"])
    }

    func testOtherLinesAndRolesIgnored() {
        var t = Transcript()
        t.apply(.ask(ask: "a1", text: "Send it?"))
        t.apply(.notices(items: []))
        t.apply(.notice(PhoneNotice(id: nil, text: "n", urgency: "normal", at: 1)))
        t.apply(history([message(1, "system", "hidden", at: 1), message(2, "tool", "hidden", at: 2)]))
        XCTAssertEqual(t, Transcript())
    }

    func testPhotoIds() {
        XCTAssertEqual(Transcript.photoIds(in: "[photo](alexia://photo/ABC%2F1)"), ["ABC/1"])
        XCTAssertEqual(Transcript.photoIds(in: "[a page](https://example.com/photo/ABC)"), [])
        XCTAssertEqual(
            Transcript.photoIds(
                in: "Two: [photo](alexia://photo/A%2FL0%2F001), [photo](alexia://photo/B). "
                    + "Again <alexia://photo/B> and alexia://photo/C."),
            ["A/L0/001", "B", "C"])
        XCTAssertEqual(Transcript.photoIds(in: "[photo](alexia://photo/)"), [])
    }

    func testKeepsAtMost500() {
        var t = Transcript()
        t.apply(history((1...600).map { message(Int64($0), "user", "line \($0)", at: Int64($0)) }))
        XCTAssertEqual(t.lines.count, Transcript.keep)
        XCTAssertEqual(t.lines.first?.id, "m101")
        XCTAssertEqual(t.lines.last?.id, "m600")
        t.sending(id: "A1", text: "new", at: 1_000)
        XCTAssertEqual(t.lines.count, 500)
        XCTAssertEqual(t.lines.first?.id, "m102")
        t.apply(.reply(id: "1", text: "answer", files: []))
        XCTAssertEqual(t.lines.count, 500)
        XCTAssertEqual(t.lines.first?.id, "m103")
        XCTAssertEqual(t.lines.last?.id, "r1")
    }
}
