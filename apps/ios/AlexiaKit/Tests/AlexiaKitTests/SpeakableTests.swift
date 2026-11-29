import XCTest
@testable import AlexiaKit

final class SpeakableTests: XCTestCase {
    func testStripsMarks() {
        XCTAssertEqual(Speakable.make("**Hi** _there_ `x`"), "Hi there x")
    }

    func testLinkTextOnly() {
        XCTAssertEqual(Speakable.make("See [the doc](https://a.b)"), "See the doc")
        XCTAssertEqual(Speakable.make("https://a.b"), "a link")
    }

    func testFenceIsMentioned() {
        let out = Speakable.make("Here:\n```swift\nlet x = 1\nprint(x)\n```\nDone.")
        XCTAssertTrue(out.contains("There's code in the app."))
        XCTAssertFalse(out.contains("let x"))
        XCTAssertFalse(out.contains("`"))
    }

    func testCutAtSentence() {
        let text = (1...60).map { "Sentence number \($0) ends." }.joined(separator: " ")
        XCTAssertGreaterThan(text.count, 600)
        let out = Speakable.make(text)
        XCTAssertTrue(out.hasSuffix(". More in the app."))
        XCTAssertLessThanOrEqual(out.count, 400 + " More in the app.".count)
    }

    func testShortIsUnchanged() {
        XCTAssertEqual(Speakable.make("It is sunny today."), "It is sunny today.")
    }

    func testListBulletsBecomeSentences() {
        XCTAssertEqual(Speakable.make("- a\n- b"), "a. b.")
    }
}
