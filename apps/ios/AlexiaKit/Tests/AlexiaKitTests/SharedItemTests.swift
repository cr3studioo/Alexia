import XCTest
@testable import AlexiaKit

final class SharedItemTests: XCTestCase {
    private func file(_ name: String, _ size: Int) -> SharedPart {
        .file(name: name, mime: "image/jpeg", bytes: Data(repeating: 7, count: size))
    }

    func testUrlOnly() {
        let item = SharedItem.make(note: "", parts: [.url("https://a.b")], now: 1)
        XCTAssertEqual(item?.text, "Shared from my iPhone:\nhttps://a.b")
        XCTAssertEqual(item?.files, [])
    }

    func testNoteFirst() {
        let item = SharedItem.make(note: "look", parts: [.url("https://a.b")], now: 1)
        XCTAssertEqual(item?.text, "look\nhttps://a.b")
        XCTAssertEqual(item?.at, 1)
    }

    func testFiveImagesKeepFour() {
        let parts = (1...5).map { file("p\($0).jpg", 10) }
        let item = SharedItem.make(note: "", parts: parts, now: 1)
        XCTAssertEqual(item?.files.count, 4)
        XCTAssertTrue(item?.text.contains("(not sent: p5.jpg, too big)") ?? false)
        XCTAssertFalse(item?.text.contains("p4.jpg") ?? true)
    }

    func testTooBigIsNamed() {
        let item = SharedItem.make(note: "", parts: [file("big.jpg", 9 * 1024 * 1024)], now: 1)
        XCTAssertEqual(item?.files.count, 0)
        XCTAssertTrue(item?.text.contains("(not sent: big.jpg, too big)") ?? false)
    }

    func testNothingIsNil() {
        XCTAssertNil(SharedItem.make(note: "", parts: [], now: 1))
    }

    func testFilesAreBase64() {
        let bytes = Data([1, 2, 3, 250])
        let item = SharedItem.make(note: "n", parts: [.file(name: "a.bin", mime: "application/octet-stream", bytes: bytes)], now: 1)
        XCTAssertEqual(item?.files.first.flatMap { Data(base64Encoded: $0.data) }, bytes)
        XCTAssertEqual(item?.files.first?.name, "a.bin")
    }
}
