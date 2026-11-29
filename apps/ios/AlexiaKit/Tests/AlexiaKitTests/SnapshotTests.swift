import XCTest
@testable import AlexiaKit

final class SnapshotTests: XCTestCase {
    func testFromStatusStripsMarkdownAndCuts() {
        let md = "# Hi\n**Bold** and `code` and [a link](https://x.y/z)"
        let s = Snapshot.from(PhoneStatus(running: 2, next: "9:00 backup", unread: 3, lastReply: md, at: 5), reachable: true)
        XCTAssertEqual(s.lastReply, "Hi Bold and code and a link")
        XCTAssertEqual([s.running, s.unread, UInt32(s.at)], [2, 3, 5])
        XCTAssertEqual(s.next, "9:00 backup")
        XCTAssertTrue(s.reachable)

        let long = Snapshot.from(PhoneStatus(running: 0, next: nil, unread: 0, lastReply: String(repeating: "a", count: 300), at: 0), reachable: false)
        XCTAssertEqual(long.lastReply?.count, 140)
    }

    func testWriteReadRoundTrip() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("snap-\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: url) }
        let s = Snapshot(lastReply: "ok", running: 1, next: "n", unread: 2, at: 99, reachable: false)
        try s.write(to: url)
        XCTAssertEqual(Snapshot.read(from: url), s)
    }

    func testReadMissingIsNil() {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("none-\(UUID().uuidString).json")
        XCTAssertNil(Snapshot.read(from: url))
    }

    func testAge() {
        let now: Int64 = 1_700_000_000_000
        XCTAssertEqual(Snapshot.age(at: now - 5 * 60_000, now: now), "Updated 5 min ago")
        let at = now - 2 * 3_600_000
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "HH:mm"
        XCTAssertEqual(Snapshot.age(at: at, now: now), "Updated at " + f.string(from: Date(timeIntervalSince1970: Double(at) / 1000)))
    }

    func testStartOnlyInFront() {
        var t = RunTracker()
        XCTAssertNil(t.apply(run: "r", state: .started, step: 0, summary: "", inFront: false))
        XCTAssertEqual(t.apply(run: "r", state: .started, step: 0, summary: "", inFront: true), .start(run: "r"))
    }

    func testStepUpdatesKnownRunOnly() {
        var t = RunTracker()
        XCTAssertNil(t.apply(run: "r", state: .step, step: 1, summary: "s", inFront: true))
        _ = t.apply(run: "r", state: .started, step: 0, summary: "", inFront: true)
        XCTAssertEqual(t.apply(run: "r", state: .step, step: 2, summary: "s", inFront: false), .update(run: "r", step: 2, summary: "s"))
    }

    func testEndOnDoneStoppedFailed() {
        for state in [RunState.done, .stopped, .failed] {
            var t = RunTracker()
            _ = t.apply(run: "r", state: .started, step: 0, summary: "", inFront: true)
            XCTAssertEqual(t.apply(run: "r", state: state, step: 3, summary: "", inFront: true), .end(run: "r", state: state))
            XCTAssertNil(t.apply(run: "r", state: .step, step: 4, summary: "", inFront: true))
        }
    }

    func testReconcileEndsGoneRuns() {
        var t = RunTracker()
        _ = t.apply(run: "r", state: .started, step: 0, summary: "", inFront: true)
        XCTAssertEqual(t.reconcile(running: 1), [])
        XCTAssertEqual(t.reconcile(running: 0), [.end(run: "r", state: .done)])
        XCTAssertEqual(t.reconcile(running: 0), [])
    }
}
