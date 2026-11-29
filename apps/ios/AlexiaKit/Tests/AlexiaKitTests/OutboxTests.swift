import XCTest
@testable import AlexiaKit

final class OutboxTests: XCTestCase {
    private var folder: URL!

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("outbox-\(UUID().uuidString)")
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: folder)
    }

    private func item(_ id: String, at: Int64) -> OutboxItem {
        OutboxItem(id: id, text: "text \(id)", files: [PhoneFile(name: "a.txt", mime: "text/plain", data: "aGk=")], at: at)
    }

    func testPutAllRemove() throws {
        let box = Outbox(folder: folder)
        try box.put(item("b", at: 20))
        try box.put(item("a", at: 10))
        XCTAssertEqual(box.all().map(\.id), ["a", "b"])
        box.remove(id: "a")
        XCTAssertEqual(box.all().map(\.id), ["b"])
    }

    func testUnreadableIsSkipped() throws {
        let box = Outbox(folder: folder)
        try box.put(item("good", at: 1))
        try Data("not json".utf8).write(to: folder.appendingPathComponent("garbage.json"))
        XCTAssertEqual(box.all().map(\.id), ["good"])
        XCTAssertTrue(FileManager.default.fileExists(atPath: folder.appendingPathComponent("garbage.json").path))
    }

    func testAtomic() throws {
        let box = Outbox(folder: folder)
        try box.put(item("x", at: 1))
        try box.put(item("x", at: 2)) // overwrite path too
        let names = try FileManager.default.contentsOfDirectory(atPath: folder.path)
        XCTAssertEqual(names, ["x.json"])
        XCTAssertEqual(box.all().first?.at, 2)
    }

    func testUpIsASay() {
        let i = item("s", at: 5)
        XCTAssertEqual(Outbox.up(i), .say(id: "s", text: "text s", files: i.files, replyTo: nil))
    }
}
