import Photos
import UIKit
import AlexiaKit

/// Night indexing of the photo library (PH-10): rows of labels and text to the hub, never photos.
enum PhotosSync {
    private static let batch = 200

    private static var file: URL {
        let dir = (try? FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                                appropriateFor: nil, create: true)) ?? FileManager.default.temporaryDirectory
        return dir.appendingPathComponent("Alexia", isDirectory: true).appendingPathComponent("photo-cursor.json")
    }

    private static func load() -> PhotoCursor {
        (try? JSONDecoder().decode(PhotoCursor.self, from: Data(contentsOf: file))) ?? PhotoCursor()
    }

    private static func save(_ c: PhotoCursor) {
        try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try? JSONEncoder().encode(c).write(to: file, options: .atomic)
    }

    static func run(until deadline: Date) async {
        var status = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        if status == .notDetermined, await UIApplication.shared.applicationState != .background {
            status = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
        }
        guard status == .authorized else { return }

        var cursor = load()
        // ponytail: photos skipped (iCloud-only) before the last made row are not retried; later ones are.
        var scanned = max(cursor.through, cursor.pending.last?.takenAt ?? 0)
        while Date() < deadline, await Core.shared.link == .online {
            outer: while cursor.pending.count < batch {
                let assets = PhotoIndexer.next(after: scanned, limit: batch - cursor.pending.count)
                if assets.isEmpty { break }
                for asset in assets {
                    if Date() >= deadline { break outer }
                    if let t = asset.creationDate { scanned = Int64((t.timeIntervalSince1970 * 1000).rounded()) }
                    if let row = await PhotoIndexer.row(asset) {
                        cursor.pending.append(row)
                        save(cursor)
                    }
                }
            }
            guard let first = cursor.pending.first, let last = cursor.pending.last else { return }
            if cursor.pending.count < batch, Date() >= deadline { save(cursor); return }
            let id = "ph-\(first.takenAt)-\(cursor.pending.count)"
            do {
                try await Core.shared.send(.sense(id: id, cap: "photos.index", items: cursor.pending.map(\.json)))
            } catch { save(cursor); return }
            // Longer than the hub gives a plugin (SENSE_WITHIN, 30 s), so a slow one is not sent the batch twice.
            guard await Core.shared.waitTook(id: id, timeout: 45) else { save(cursor); return }
            cursor.through = last.takenAt
            cursor.pending = []
            save(cursor)
        }
        save(cursor)
    }
}
