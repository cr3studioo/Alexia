import SwiftUI
import UIKit
import UniformTypeIdentifiers
import AlexiaKit

/// The model behind the sheet. Attachments load one at a time (share extensions have ~120 MB).
@MainActor
final class ShareModel: ObservableObject {
    @Published var note = ""
    @Published var parts: [SharedPart] = []
    @Published var thumbs: [UIImage] = []
    @Published var message: String?
    var onCancel: () -> Void = {}
    var onDone: () -> Void = {}

    var headline: String? {
        for p in parts {
            switch p {
            case .url(let s), .text(let s): return s
            case .file: continue
            }
        }
        return nil
    }

    func load(_ items: [NSExtensionItem]) async {
        for provider in items.flatMap({ $0.attachments ?? [] }) {
            await add(provider)
        }
    }

    private func add(_ p: NSItemProvider) async {
        if p.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
            if let u = try? await p.loadItem(forTypeIdentifier: UTType.url.identifier) as? URL {
                parts.append(.url(u.absoluteString))
            }
        } else if p.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
            if let s = try? await p.loadItem(forTypeIdentifier: UTType.plainText.identifier) as? String {
                parts.append(.text(s))
            }
        } else if p.hasItemConformingToTypeIdentifier(UTType.image.identifier) {
            if let url = await fileURL(p, UTType.image.identifier),
               let data = try? Data(contentsOf: url, options: .mappedIfSafe) {
                defer { try? FileManager.default.removeItem(at: url) }
                var bytes = data
                var name = p.suggestedName ?? url.lastPathComponent
                var mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "image/jpeg"
                if data.count > 2 * 1024 * 1024, let img = UIImage(data: data),
                   let jpg = img.jpegData(compressionQuality: 0.8) {
                    bytes = jpg
                    mime = "image/jpeg"
                    name = (name as NSString).deletingPathExtension + ".jpg"
                }
                if thumbs.count < 4 { thumbs.append(thumbnail(bytes)) }
                parts.append(.file(name: name, mime: mime, bytes: bytes))
            }
        } else if p.hasItemConformingToTypeIdentifier(UTType.data.identifier) {
            if let url = await fileURL(p, UTType.data.identifier),
               let data = try? Data(contentsOf: url, options: .mappedIfSafe) {
                defer { try? FileManager.default.removeItem(at: url) }
                let mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
                parts.append(.file(name: p.suggestedName ?? url.lastPathComponent, mime: mime, bytes: data))
            }
        }
    }

    /// Copies the provider's file to a temp URL we own (the loaded one vanishes after the callback).
    private func fileURL(_ p: NSItemProvider, _ type: String) async -> URL? {
        await withCheckedContinuation { cont in
            _ = p.loadFileRepresentation(forTypeIdentifier: type) { url, _ in
                guard let url else { return cont.resume(returning: nil) }
                let copy = FileManager.default.temporaryDirectory
                    .appendingPathComponent(UUID().uuidString + "-" + url.lastPathComponent)
                do {
                    try FileManager.default.copyItem(at: url, to: copy)
                    cont.resume(returning: copy)
                } catch {
                    cont.resume(returning: nil)
                }
            }
        }
    }

    private func thumbnail(_ data: Data) -> UIImage {
        let size = CGSize(width: 72, height: 72)
        guard let img = UIImage(data: data) else { return UIImage() }
        return UIGraphicsImageRenderer(size: size).image { _ in img.draw(in: CGRect(origin: .zero, size: size)) }
    }

    func send() {
        guard let folder = AppGroup.outbox else {
            message = "Open Alexia once, then try again."
            return
        }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        guard let item = SharedItem.make(note: note, parts: parts, now: now) else {
            message = "Nothing to send."
            return
        }
        do {
            try Outbox(folder: folder).put(item)
            onDone()
        } catch {
            message = "Could not save this. Try again."
        }
    }
}

struct ShareView: View {
    @ObservedObject var model: ShareModel

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 12) {
                if let h = model.headline {
                    Text(h).lineLimit(3).font(.callout).foregroundStyle(.secondary)
                }
                if !model.thumbs.isEmpty {
                    HStack {
                        ForEach(Array(model.thumbs.enumerated()), id: \.offset) { _, img in
                            Image(uiImage: img).resizable().scaledToFill()
                                .frame(width: 56, height: 56)
                                .clipShape(RoundedRectangle(cornerRadius: 8))
                        }
                    }
                }
                TextField("Add a note (optional)", text: $model.note, axis: .vertical)
                    .textFieldStyle(.roundedBorder)
                if let m = model.message {
                    Text(m).foregroundStyle(.red).font(.footnote)
                }
                Spacer()
            }
            .padding()
            .navigationTitle("Alexia")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { model.onCancel() } }
                ToolbarItem(placement: .confirmationAction) { Button("Send") { model.send() } }
            }
        }
    }
}

final class ShareViewController: UIViewController {
    private let model = ShareModel()

    override func viewDidLoad() {
        super.viewDidLoad()
        model.onCancel = { [weak self] in
            self?.extensionContext?.cancelRequest(
                withError: NSError(domain: NSCocoaErrorDomain, code: NSUserCancelledError))
        }
        model.onDone = { [weak self] in self?.extensionContext?.completeRequest(returningItems: nil) }
        let host = UIHostingController(rootView: ShareView(model: model))
        addChild(host)
        host.view.frame = view.bounds
        host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(host.view)
        host.didMove(toParent: self)
        let items = (extensionContext?.inputItems as? [NSExtensionItem]) ?? []
        Task { await model.load(items) }
    }
}
