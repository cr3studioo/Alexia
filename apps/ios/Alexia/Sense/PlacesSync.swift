import AlexiaKit
import Foundation

/// Sends the buffered places to the hub's `location.record` when SyncPolicy allows (D-P5-13).
@MainActor enum PlacesSync {
    /// Application Support (not the app group): the widget and share extension have no business with it.
    static let buffer: PlaceBuffer = {
        let support = (try? FileManager.default.url(
            for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true))
            ?? FileManager.default.temporaryDirectory
        return PlaceBuffer(file: support.appendingPathComponent("Alexia/places.jsonl"))
    }()

    private static let lastKey = "places.lastTook"

    static var pending: Int { buffer.count() }

    static var msSinceLast: Int64 {
        let last = Int64(UserDefaults.standard.double(forKey: lastKey))
        return last == 0 ? Int64.max : Int64(Date().timeIntervalSince1970 * 1000) - last
    }

    /// One batch at a time; a batch is dropped only when the hub's Took arrives, else it is resent next time.
    static func send() async {
        while let batch = buffer.batch(max: PlaceBuffer.batchMax), Core.shared.link == .online {
            let up = PhoneUp.sense(id: batch.id, cap: "location.record", items: PlaceBuffer.items(batch.points))
            do { try await Core.shared.send(up) } catch { return }
            // Longer than the hub gives a plugin (SENSE_WITHIN, 30 s), so a slow one is not sent the batch twice.
            guard await Core.shared.waitTook(id: batch.id, timeout: 45) else { return }
            buffer.drop(batch: batch.id)
            UserDefaults.standard.set(Date().timeIntervalSince1970 * 1000, forKey: lastKey)
        }
    }
}
