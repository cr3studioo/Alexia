import Photos
import UIKit
import Vision
import AlexiaKit

/// Reads the photo library on the phone with Apple's Vision. Only labels and text leave the phone.
enum PhotoIndexer {
    /// Assets created after `after` (ms), oldest first, at most `limit`.
    static func next(after: Int64, limit: Int) -> [PHAsset] {
        let o = PHFetchOptions()
        o.predicate = NSPredicate(format: "creationDate > %@", Date(timeIntervalSince1970: Double(after) / 1000) as NSDate)
        o.sortDescriptors = [NSSortDescriptor(key: "creationDate", ascending: true)]
        o.fetchLimit = limit
        var out: [PHAsset] = []
        PHAsset.fetchAssets(with: o).enumerateObjects { a, _, _ in out.append(a) }
        return out
    }

    /// One row, or nil when the image is not on the phone (iCloud-only: skipped this night) or Vision fails.
    static func row(_ asset: PHAsset) async -> PhotoRow? {
        guard let taken = asset.creationDate, let image = await image(asset), let cg = image.cgImage else { return nil }
        let isVideo = asset.mediaType == .video
        let classify = VNClassifyImageRequest()
        var requests: [VNRequest] = [classify]
        let recognize = VNRecognizeTextRequest()
        if !isVideo {
            recognize.recognitionLevel = .accurate
            recognize.usesLanguageCorrection = true
            requests.append(recognize)
        }
        do { try VNImageRequestHandler(cgImage: cg).perform(requests) } catch { return nil }
        let labels = (classify.results ?? []).map { ($0.identifier, $0.confidence) }
            .sorted { $0.1 > $1.1 }
        let lines = isVideo ? [] : (recognize.results ?? []).compactMap { $0.topCandidates(1).first?.string }
        let kind = isVideo ? "video" : asset.mediaSubtypes.contains(.photoScreenshot) ? "screenshot" : "photo"
        let loc = asset.location?.coordinate
        return PhotoRow.make(
            id: asset.localIdentifier, takenAt: Int64((taken.timeIntervalSince1970 * 1000).rounded()),
            labels: labels, text: lines, lat: loc?.latitude, lon: loc?.longitude, kind: kind)
    }

    private static func image(_ asset: PHAsset) async -> UIImage? {
        let o = PHImageRequestOptions()
        o.isNetworkAccessAllowed = false
        o.deliveryMode = .highQualityFormat
        o.resizeMode = .fast
        return await withCheckedContinuation { cont in
            PHImageManager.default().requestImage(
                for: asset, targetSize: CGSize(width: 1024, height: 1024), contentMode: .aspectFit, options: o
            ) { image, _ in
                cont.resume(returning: image)
            }
        }
    }
}
