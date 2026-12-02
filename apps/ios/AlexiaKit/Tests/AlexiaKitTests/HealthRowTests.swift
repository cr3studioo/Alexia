import XCTest
@testable import AlexiaKit

final class HealthRowTests: XCTestCase {
    private var folder: URL!
    private var file: URL { folder.appendingPathComponent("health.jsonl") }

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("health-\(UUID().uuidString)")
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: folder)
    }

    private func row(_ id: String, end: Int64 = 20, value: Double = 1) -> HealthRow {
        HealthRow(id: id, kind: "steps", start: 10, end: end, value: value, unit: "count")
    }

    func testStageNames() {
        XCTAssertEqual((0...5).map { HealthStage.name($0) }, ["inBed", "asleep", "awake", "core", "deep", "rem"])
        XCTAssertNil(HealthStage.name(6))
        XCTAssertNil(HealthStage.name(-1))
    }

    func testBufferDedupesById() throws {
        let buf = HealthBuffer(file: file)
        try buf.append([row("a", end: 20, value: 1), row("b")])
        let first = try XCTUnwrap(buf.batch(max: 500))
        try buf.append([row("a", end: 30, value: 2)])
        try buf.append([row("a", end: 25, value: 9)]) // older: ignored
        XCTAssertEqual(buf.count(), 2)
        let second = try XCTUnwrap(buf.batch(max: 500))
        XCTAssertEqual(second.rows.map(\.value), [2, 1])
        XCTAssertNotEqual(first.id, second.id)
        // Dropping what was sent before the update keeps the newer row.
        try buf.drop(first.rows)
        XCTAssertEqual(buf.batch(max: 500)?.rows, [row("a", end: 30, value: 2)])
    }

    func testBatchMax500() throws {
        let buf = HealthBuffer(file: file)
        try buf.append((1...600).map { row("r\($0)") })
        let first = try XCTUnwrap(buf.batch(max: 1000))
        XCTAssertEqual(first.rows.count, 500)
        XCTAssertEqual(first.id, buf.batch(max: 500)?.id)
        try buf.drop(first.rows)
        XCTAssertEqual(buf.batch(max: 500)?.rows.count, 100)
    }

    func testRowEncodesCamelCase() throws {
        let r = HealthRow(id: "x", kind: "restingHr", start: 1, end: 2, value: 52, unit: "bpm", device: "Watch")
        let enc = JSONEncoder()
        enc.outputFormatting = .sortedKeys
        let json = String(decoding: try enc.encode(try HealthBuffer.items([r])[0]), as: UTF8.self)
        XCTAssertEqual(
            json,
            "{\"device\":\"Watch\",\"end\":2,\"id\":\"x\",\"kind\":\"restingHr\",\"start\":1,\"unit\":\"bpm\",\"value\":52}")
    }
}
