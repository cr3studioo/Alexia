import AlexiaKit
import AlexiaPhoneFFI
import Foundation
import Observation
import UIKit

enum CoreError: Error, LocalizedError {
    case notConnected
    case bad(String)

    var errorDescription: String? {
        switch self {
        case .notConnected: return "Alexia isn't connected to your PC."
        case let .bad(sentence): return sentence
        }
    }
}

/// The FFI handle. Only ever touched on `Core.queue`.
private struct Handle: @unchecked Sendable { let p: OpaquePointer }

/// The phone's Rust core (D-P5-3), as observable state. Every FFI call runs on one serial queue,
/// never on the main thread (they block). Never logs the pairing URI or message text.
@MainActor @Observable final class Core {
    static let shared = Core()

    enum Link: Equatable { case unpaired, offline(String), connecting, online }

    private(set) var link: Link = .unpaired
    private(set) var hubName: String?

    /// Every decoded line is given to these, in order, on the main actor.
    @ObservationIgnored var handlers: [(PhoneDown) -> Void] = []

    var after: Int64 = Int64(UserDefaults.standard.integer(forKey: "core.after")) {
        didSet { UserDefaults.standard.set(after, forKey: "core.after") }
    }
    var noticesSince: Int64 = Int64(UserDefaults.standard.integer(forKey: "core.noticesSince")) {
        didSet { UserDefaults.standard.set(noticesSince, forKey: "core.noticesSince") }
    }

    @ObservationIgnored private let queue = DispatchQueue(label: "dev.alexia.phone.core")
    @ObservationIgnored private var handle: Handle?
    @ObservationIgnored private var startTask: Task<Void, Never>?
    @ObservationIgnored private var pump: Task<Void, Never>?
    @ObservationIgnored private var taps: [UUID: (PhoneDown?) -> Bool] = [:]
    @ObservationIgnored private var tookSeen: [String] = [] // newest last, bounded

    private init() {}

    // MARK: start

    /// alexia_phone_start once; config dir = Application Support/Alexia.
    func start() {
        guard startTask == nil else { return }
        startTask = Task { await self.doStart() }
    }

    private func doStart() async {
        guard let support = try? FileManager.default.url(
            for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        else {
            link = .offline("Alexia can't open its folder.")
            return
        }
        let dir = support.appendingPathComponent("Alexia", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let version = (Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String) ?? "0"
        let config: [String: String] = ["dir": dir.path, "name": UIDevice.current.name, "appVersion": version]
        guard let data = try? JSONSerialization.data(withJSONObject: config) else { return }
        let json = String(decoding: data, as: UTF8.self)

        let started: (Handle?, String?) = await onQueue {
            var err: UnsafeMutablePointer<CChar>?
            let p = json.withCString { alexia_phone_start($0, &err) }
            var sentence: String?
            if let err {
                sentence = String(cString: err)
                alexia_phone_free_string(err)
            }
            return (p.map { Handle(p: $0) }, sentence)
        }
        guard let h = started.0 else {
            link = .offline(started.1 ?? "Alexia could not start.")
            return
        }
        handle = h
        if let ok = try? await request(["op": "status"]) as? [String: Any] {
            if ok["paired"] as? Bool == true {
                hubName = (ok["hub"] as? [String: Any])?["name"] as? String
                link = .offline("Not connected")
            } else {
                link = .unpaired
            }
        }
    }

    // MARK: ops

    func pair(uri: String) async throws {
        await ensureStarted()
        let ok = try await request(["op": "pair", "uri": uri]) as? [String: Any]
        hubName = ok?["name"] as? String
        link = .offline("Not connected")
        await connect()
    }

    func connect() async {
        await ensureStarted()
        guard link != .unpaired, link != .connecting, link != .online else { return }
        await stopPump()
        link = .connecting
        do {
            _ = try await request(["op": "connect", "after": after, "noticesSince": noticesSince])
        } catch {
            link = .offline(error.localizedDescription)
            return
        }
        link = .online
        pump = Task { await self.runPump() }
        await sendOutbox()
    }

    func send(_ up: PhoneUp) async throws {
        await ensureStarted()
        guard link == .online else { throw CoreError.notConnected }
        _ = try await rawCall("{\"op\":\"send\",\"up\":\(Wire.encode(up))}")
    }

    /// True when `Took { id }` arrives within `timeout`, false on timeout or a closed link.
    func waitTook(id: String, timeout: TimeInterval) async -> Bool {
        if tookSeen.contains(id) { return true }
        return await wait(timeout: timeout, onTimeout: false) { down in
            guard let down else { return false }
            if case let .took(got) = down, got == id { return true }
            return nil
        }
    }

    /// The text of the first `Reply` that arrives after `Took { id }`, or nil after `timeout`.
    func waitReply(toSay id: String, timeout: TimeInterval) async -> String? {
        var took = tookSeen.contains(id)
        return await wait(timeout: timeout, onTimeout: String?.none) { down in
            guard let down else { return .some(nil) } // closed link: give up now
            if case let .took(got) = down, got == id { took = true }
            if took, case let .reply(_, text, _) = down { return .some(text) }
            return nil
        }
    }

    func disconnect() async {
        await ensureStarted()
        await stopPump()
        _ = try? await request(["op": "disconnect"])
        if link != .unpaired { link = .offline("Not connected") }
        finishTaps()
    }

    func unpair() async {
        await ensureStarted()
        await stopPump()
        _ = try? await request(["op": "unpair"])
        link = .unpaired
        hubName = nil
        after = 0
        noticesSince = 0
        finishTaps()
    }

    // MARK: the outbox (D-P5-4)

    private func sendOutbox() async {
        guard let folder = AppGroup.outbox else { return }
        for item in Outbox(folder: folder).all() {
            // Removed only when its Took arrives (see `dispatch`).
            try? await send(Outbox.up(item))
        }
    }

    // MARK: the pump

    private func runPump() async {
        while !Task.isCancelled, let h = handle {
            // One `next` per queue block, so a `send` waits at most one block, not the whole loop.
            let line: String? = await onQueue {
                guard let s = alexia_phone_next(h.p, 1000) else { return nil }
                defer { alexia_phone_free_string(s) }
                return String(cString: s)
            }
            if let line { dispatch(line) }
        }
    }

    private func stopPump() async {
        guard let task = pump else { return }
        pump = nil
        task.cancel()
        await task.value
    }

    private func dispatch(_ line: String) {
        guard let down = Wire.decode(line) else {
            if line.contains("\"t\":\"closed\"") {
                link = .offline("Can't reach your PC")
                pump?.cancel()
                finishTaps()
            }
            return // anything else unknown (a newer hub): ignored
        }
        switch down {
        case let .history(_, messages):
            if let newest = messages.map(\.id).max(), newest > after { after = newest }
        case .notices:
            noticesSince = Int64(Date().timeIntervalSince1970 * 1000)
        case let .took(id):
            tookSeen.append(id)
            if tookSeen.count > 64 { tookSeen.removeFirst(tookSeen.count - 64) }
            if let folder = AppGroup.outbox { Outbox(folder: folder).remove(id: id) }
        default:
            break
        }
        for handler in handlers { handler(down) }
        for (key, tap) in taps where tap(down) { taps[key] = nil }
    }

    // MARK: helpers

    /// A tap that returns non-nil settles the wait; a `nil` line means the link closed.
    private func wait<T>(timeout: TimeInterval, onTimeout: T, _ tap: @escaping (PhoneDown?) -> T?) async -> T {
        await withCheckedContinuation { (cont: CheckedContinuation<T, Never>) in
            let key = UUID()
            taps[key] = { down in
                guard let result = tap(down) else { return false }
                cont.resume(returning: result)
                return true
            }
            Task {
                try? await Task.sleep(nanoseconds: UInt64(max(timeout, 0) * 1_000_000_000))
                if taps.removeValue(forKey: key) != nil { cont.resume(returning: onTimeout) }
            }
        }
    }

    private func finishTaps() {
        for (key, tap) in taps where tap(nil) { taps[key] = nil }
    }

    private func ensureStarted() async {
        start()
        await startTask?.value
    }

    private func onQueue<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { cont in
            queue.async { cont.resume(returning: work()) }
        }
    }

    private func request(_ body: [String: Any]) async throws -> Any? {
        let data = try JSONSerialization.data(withJSONObject: body)
        return try await rawCall(String(decoding: data, as: UTF8.self))
    }

    /// `{"ok":..}` → the value; `{"error":".."}` → CoreError.bad(sentence).
    private func rawCall(_ json: String) async throws -> Any? {
        guard let h = handle else { throw CoreError.notConnected }
        let answer: String? = await onQueue {
            guard let s = json.withCString({ alexia_phone_call(h.p, $0) }) else { return nil }
            defer { alexia_phone_free_string(s) }
            return String(cString: s)
        }
        guard let answer,
              let obj = try? JSONSerialization.jsonObject(with: Data(answer.utf8)) as? [String: Any]
        else { throw CoreError.bad("Alexia got an answer it can't read.") }
        if let sentence = obj["error"] as? String { throw CoreError.bad(sentence) }
        return obj["ok"]
    }
}
