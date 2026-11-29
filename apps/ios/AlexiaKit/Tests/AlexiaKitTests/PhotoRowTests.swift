import XCTest
@testable import AlexiaKit

final class PhotoRowTests: XCTestCase {
    private func make(labels: [(String, Float)] = [], text: [String] = [],
                      lat: Double? = nil, lon: Double? = nil) -> PhotoRow {
        PhotoRow.make(id: "a", takenAt: 1_700_000_000_000, labels: labels, text: text,
                      lat: lat, lon: lon, kind: "photo")
    }

    func testLabelsCutAndDeduped() {
        var labels: [(String, Float)] = (0..<12).map { ("label_\($0)", 0.9) }
        labels.insert(("LABEL_0", 0.8), at: 3)   // duplicate in other case
        labels.insert(("faint", 0.1), at: 1)     // under 0.3
        XCTAssertEqual(labels.count, 14)
        let row = make(labels: labels)
        XCTAssertEqual(row.labels, (0..<10).map { "label \($0)" })
        XCTAssertFalse(row.labels.contains("faint"))
    }

    func testLongLabelCut() {
        let row = make(labels: [(String(repeating: "x", count: 60), 0.9)])
        XCTAssertEqual(row.labels.first?.count, 40)
    }

    func testTextCollapsedAndCut() {
        let row = make(text: ["a   b    c", "  d \t e  "])
        XCTAssertEqual(row.text, "a b c d e")
        let long = make(text: [String(repeating: "word  ", count: 150)])
        XCTAssertEqual(long.text?.count, 500)
        XCTAssertFalse(long.text!.contains("  "))
    }

    func testEmptyTextIsNil() {
        XCTAssertNil(make(text: []).text)
        XCTAssertNil(make(text: ["  ", "\n"]).text)
    }

    func testRounding() {
        let row = make(lat: 50.087654, lon: 14.421234)
        XCTAssertEqual(row.lat, 50.088)
        XCTAssertEqual(row.lon, 14.421)
    }

    func testJsonShape() {
        guard case let .object(o) = make(labels: [("dog", 0.9)]).json else { return XCTFail("not an object") }
        XCTAssertNil(o["text"])
        XCTAssertNil(o["lat"])
        XCTAssertNil(o["lon"])
        XCTAssertEqual(o["takenAt"], .number(1_700_000_000_000))
        XCTAssertNil(o["taken_at"])
        XCTAssertEqual(o["kind"], .string("photo"))
        guard case let .object(full) = make(text: ["hi"], lat: 1, lon: 2).json else { return XCTFail("not an object") }
        XCTAssertEqual(full["text"], .string("hi"))
        XCTAssertNotNil(full["lat"])
        XCTAssertNotNil(full["lon"])
    }

    func testCursorRoundTrips() throws {
        let cursor = PhotoCursor(through: 42, pending: [make(labels: [("cat", 0.9)], text: ["x"], lat: 1.5, lon: 2.5)])
        let back = try JSONDecoder().decode(PhotoCursor.self, from: JSONEncoder().encode(cursor))
        XCTAssertEqual(back, cursor)
    }
}
