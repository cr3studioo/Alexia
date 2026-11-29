import XCTest
@testable import AlexiaKit

final class WireTests: XCTestCase {
    func testHelloEncodesExactly() {
        let line = Wire.encode(.hello(after: 3, noticesSince: 5, appVersion: "1"))
        XCTAssertEqual(line, #"{"after":3,"appVersion":"1","noticesSince":5,"t":"hello"}"#)
    }

    func testEveryUpEncodesWithItsTag() throws {
        let cases: [(PhoneUp, String)] = [
            (.hello(after: 0, noticesSince: 0, appVersion: "1"), "hello"),
            (.say(id: "a", text: "hi", files: [], replyTo: nil), "say"),
            (.button(id: "b", data: "n:1:ok"), "button"),
            (.answer(ask: "q", yes: true), "answer"),
            (.stop, "stop"),
            (.presence(idleMs: 0, locked: false), "presence"),
            (.sense(id: "s", cap: "photos.index", items: []), "sense"),
        ]
        for (up, tag) in cases {
            let object = try JSONSerialization.jsonObject(with: Data(Wire.encode(up).utf8)) as? [String: Any]
            XCTAssertEqual(object?["t"] as? String, tag)
        }
        XCTAssertEqual(Wire.encode(.stop), #"{"t":"stop"}"#)
        XCTAssertEqual(
            Wire.encode(.say(id: "a", text: "hi", files: [], replyTo: "r")),
            #"{"files":[],"id":"a","replyTo":"r","t":"say","text":"hi"}"#)
    }

    func testDecodesEveryDown() {
        let notice = PhoneNotice(
            id: 7, text: "hey", urgency: "high", at: 99,
            buttons: [PhoneButton(label: "Ok", data: "n:7:ok")], seen: true)
        let lines: [(String, PhoneDown)] = [
            (#"{"t":"history","session":2,"messages":[{"id":1,"role":"user","text":"hi","at":10}]}"#,
             .history(session: 2, messages: [PhoneMessage(id: 1, role: "user", text: "hi", at: 10)])),
            (#"{"t":"notices","items":[{"id":7,"text":"hey","urgency":"high","at":99,"buttons":[{"label":"Ok","data":"n:7:ok"}],"seen":true}]}"#,
             .notices(items: [notice])),
            (#"{"t":"draft","text":"wri"}"#, .draft(text: "wri")),
            (#"{"t":"draft","text":null}"#, .draft(text: nil)),
            (#"{"t":"reply","id":"r1","text":"done","files":[{"name":"a.txt","mime":"text/plain","data":"aGk="}]}"#,
             .reply(id: "r1", text: "done", files: [PhoneFile(name: "a.txt", mime: "text/plain", data: "aGk=")])),
            (#"{"t":"notice","notice":{"id":7,"text":"hey","urgency":"high","at":99,"buttons":[{"label":"Ok","data":"n:7:ok"}],"seen":true}}"#,
             .notice(notice)),
            (#"{"t":"ask","ask":"a1","text":"Send it?"}"#, .ask(ask: "a1", text: "Send it?")),
            (#"{"t":"took","id":"x"}"#, .took(id: "x")),
            (#"{"t":"run","run":"r","state":"step","step":2,"summary":"working"}"#,
             .run(run: "r", state: .step, step: 2, summary: "working")),
            (#"{"t":"status","status":{"running":1,"next":"9:00","unread":3,"lastReply":"ok","at":5}}"#,
             .status(PhoneStatus(running: 1, next: "9:00", unread: 3, lastReply: "ok", at: 5))),
            (#"{"t":"status","status":{"running":0,"next":null,"unread":0,"lastReply":null,"at":5}}"#,
             .status(PhoneStatus(running: 0, next: nil, unread: 0, lastReply: nil, at: 5))),
        ]
        for (line, expected) in lines {
            XCTAssertEqual(Wire.decode(line), expected, line)
        }
    }

    func testNoticeDefaults() {
        let line = #"{"t":"notice","notice":{"id":null,"text":"x","urgency":"low","at":1}}"#
        XCTAssertEqual(
            Wire.decode(line),
            .notice(PhoneNotice(id: nil, text: "x", urgency: "low", at: 1, buttons: [], seen: false)))
    }

    func testUnknownTagIsNil() {
        XCTAssertNil(Wire.decode(#"{"t":"future"}"#))
        XCTAssertNil(Wire.decode("not json"))
    }

    func testSenseItemsArePassedThrough() throws {
        let item = JSONValue.object([
            "lat": .number(50.5),
            "tags": .array([.string("a"), .null, .bool(true)]),
            "nested": .object(["n": .number(2)]),
        ])
        let line = Wire.encode(.sense(id: "s1", cap: "location.record", items: [item]))
        let up = try JSONDecoder().decode(PhoneUp.self, from: Data(line.utf8))
        XCTAssertEqual(up, .sense(id: "s1", cap: "location.record", items: [item]))
    }
}
