import XCTest
@testable import AlexiaKit

final class PlaceBufferTests: XCTestCase {
    private var folder: URL!
    private var file: URL { folder.appendingPathComponent("places.jsonl") }

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("places-\(UUID().uuidString)")
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: folder)
    }

    private func point(_ at: Int64, kind: String = "point") -> PlacePoint {
        PlacePoint(at: at, lat: 50.08, lon: 14.42, accuracy: 25, kind: kind)
    }

    func testAppendCountBatchDrop() throws {
        let buf = PlaceBuffer(file: file)
        for at in [10, 20, 30] as [Int64] { try buf.append(point(at)) }
        XCTAssertEqual(buf.count(), 3)
        let b = try XCTUnwrap(buf.batch(max: 500))
        XCTAssertEqual(b.points.count, 3)
        XCTAssertEqual(b.id, "p-10-30-3")
        buf.drop(batch: b.id)
        XCTAssertEqual(buf.count(), 0)
        XCTAssertNil(buf.batch(max: 500))
    }

    func testBatchIdIsStable() throws {
        let buf = PlaceBuffer(file: file)
        for at in [1, 2] as [Int64] { try buf.append(point(at)) }
        XCTAssertEqual(buf.batch(max: 500)?.id, buf.batch(max: 500)?.id)
    }

    func testDropChecksTheId() throws {
        let buf = PlaceBuffer(file: file)
        for at in [1, 2] as [Int64] { try buf.append(point(at)) }
        buf.drop(batch: "p-1-2-9")
        buf.drop(batch: "p-5-6-2")
        XCTAssertEqual(buf.count(), 2)
    }

    func testBatchIsAtMost500() throws {
        let buf = PlaceBuffer(file: file)
        for at in 1...600 { try buf.append(point(Int64(at))) }
        let first = try XCTUnwrap(buf.batch(max: 1000))
        XCTAssertEqual(first.points.count, 500)
        buf.drop(batch: first.id)
        XCTAssertEqual(buf.batch(max: 500)?.points.count, 100)
    }

    func testItemsShape() throws {
        let items = PlaceBuffer.items([PlacePoint(at: 5, lat: 1.5, lon: 2.5, accuracy: 10, kind: "point")])
        let enc = JSONEncoder()
        enc.outputFormatting = .sortedKeys
        let json = String(decoding: try enc.encode(items[0]), as: UTF8.self)
        XCTAssertEqual(json, "{\"accuracy\":10,\"at\":5,\"kind\":\"point\",\"lat\":1.5,\"lon\":2.5}")
    }

    func testSurvivesAGarbageLine() throws {
        let buf = PlaceBuffer(file: file)
        try buf.append(point(1))
        let h = try FileHandle(forWritingTo: file)
        try h.seekToEnd()
        try h.write(contentsOf: Data("{not json\n".utf8))
        try h.close()
        try buf.append(point(2))
        XCTAssertEqual(buf.count(), 2)
        XCTAssertEqual(buf.batch(max: 500)?.points.map(\.at), [1, 2])
    }

    func testWorstAccuracyIsNotKept() throws {
        let buf = PlaceBuffer(file: file)
        try buf.append(PlacePoint(at: 1, lat: 0, lon: 0, accuracy: 5000, kind: "point"))
        try buf.append(PlacePoint(at: 2, lat: 0, lon: 0, accuracy: -1, kind: "point"))
        XCTAssertEqual(buf.count(), 0)
    }
}
