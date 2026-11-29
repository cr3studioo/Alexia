import XCTest
@testable import AlexiaKit

final class DigestTests: XCTestCase {
    private func notice(_ id: Int64, _ text: String = "hello", seen: Bool = false, buttons: [PhoneButton] = []) -> PhoneNotice {
        PhoneNotice(id: id, text: text, urgency: "normal", at: id * 1000, buttons: buttons, seen: seen)
    }

    func testNothingNewIsNil() {
        XCTAssertNil(Digest.make([], shown: []))
        XCTAssertNil(Digest.make([notice(1, seen: true), notice(2)], shown: [2]))
    }

    func testOneIsItsText() {
        let b = [PhoneButton(label: "Yes", data: "n:1:yes")]
        let d = Digest.make([notice(1, "Build done", buttons: b)], shown: [])
        XCTAssertEqual(d, DigestNote(title: "Alexia", body: "Build done", buttons: b, noticeId: 1, ids: [1]))
    }

    func testManyAreGathered() {
        let b = [PhoneButton(label: "Open", data: "n:7:open")]
        let items = (1...7).reversed().map { notice(Int64($0), "note \($0)", buttons: $0 == 7 ? b : []) }
        let d = Digest.make(items, shown: [])
        XCTAssertEqual(d?.title, "7 things from Alexia")
        XCTAssertEqual(d?.body, "note 7\nnote 6\nnote 5\nnote 4\nnote 3\n…and 2 more")
        XCTAssertEqual(d?.buttons, b)
        XCTAssertEqual(d?.noticeId, 7)
        XCTAssertEqual(d?.ids, [7, 6, 5, 4, 3, 2, 1])
    }

    func testShownAreSkipped() {
        let d = Digest.make([notice(3), notice(2), notice(1)], shown: [3])
        XCTAssertEqual(d?.title, "2 things from Alexia")
        XCTAssertEqual(d?.ids, [2, 1])
        XCTAssertEqual(d?.noticeId, 2)
    }

    func testLongTextIsCut() {
        let d = Digest.make([notice(2, String(repeating: "a", count: 200)), notice(1)], shown: [])
        let first = d?.body.split(separator: "\n").first.map(String.init)
        XCTAssertEqual(first, String(repeating: "a", count: 80) + "…")
    }
}
