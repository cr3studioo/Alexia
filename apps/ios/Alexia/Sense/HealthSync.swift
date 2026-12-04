import AlexiaKit
import Foundation
import UIKit

/// Sends Apple Health rows to the hub's `health.record` (D-P7-8), as `PlacesSync` does places.
@MainActor enum HealthSync {
    private static let buffer: HealthBuffer = {
        let support = (try? FileManager.default.url(
            for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true))
            ?? FileManager.default.temporaryDirectory
        return HealthBuffer(file: support.appendingPathComponent("Alexia/health.jsonl"))
    }()

    private static var sending = false

    /// Call once at launch: each time the app becomes active, ask (only a paired phone) and send.
    static func start() {
        _ = NotificationCenter.default.addObserver(
            forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main
        ) { _ in
            Task { @MainActor in
                await Core.shared.connect()
                guard Core.shared.link != .unpaired else { return }
                await Health.requestAuthorization()
                await Core.shared.connect()
                // Someone else's connect may still be running.
                for _ in 0..<100 where Core.shared.link == .connecting {
                    try? await Task.sleep(for: .milliseconds(100))
                }
                await send()
            }
        }
    }

    /// Reads what is new, then sends one batch at a time; a batch is dropped only when the hub's
    /// Took arrives, else it is resent next time.
    static func send() async {
        guard !sending, Core.shared.link != .unpaired else { return }
        sending = true
        defer { sending = false }
        await Health.collect(into: buffer)
        while !Task.isCancelled, Core.shared.link == .online, let batch = buffer.batch(max: HealthBuffer.batchMax) {
            do {
                let items = try HealthBuffer.items(batch.rows)
                try await Core.shared.send(.sense(id: batch.id, cap: "health.record", items: items))
                // Longer than the hub gives a plugin (SENSE_WITHIN, 30 s).
                guard await Core.shared.waitTook(id: batch.id, timeout: 45) else { return }
                try buffer.drop(batch.rows)
            } catch { return }
        }
    }
}
