import AlexiaKit
import Photos
import SwiftUI
import UIKit

/// One line of the conversation: the owner's on the right, hers on the left, drawn from
/// Markdown with its photos and files (CH-18).
struct MessageView: View {
    let line: Line

    private var mine: Bool { line.who == .me }

    var body: some View {
        VStack(alignment: mine ? .trailing : .leading, spacing: 6) {
            if !line.text.isEmpty { bubble }
            if !mine {
                ForEach(Transcript.photoIds(in: line.text), id: \.self) { id in
                    LibraryPhoto(id: id)
                }
            }
            ForEach(Array(line.files.enumerated()), id: \.offset) { _, file in
                AttachedFile(file: file)
            }
        }
        .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
        .padding(mine ? .leading : .trailing, 40)
        .opacity(line.pending ? 0.5 : 1)
    }

    private var bubble: some View {
        Group {
            if mine {
                Text(line.text)
            } else {
                // Links open in Safari: SwiftUI's own handling of a link in a Text.
                Text(Markdown.attributed(line.text))
            }
        }
        .textSelection(.enabled)
        .foregroundStyle(mine ? Color.white : Color.primary)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(mine ? Color.accentColor : Color(uiColor: .secondarySystemBackground),
                    in: RoundedRectangle(cornerRadius: 16))
    }
}

/// The answer as it is being written: plain text (D-P5-11), lighter than a finished reply.
struct DraftView: View {
    let text: String

    var body: some View {
        Text(text) // a String variable is drawn as it is, never parsed
            .foregroundStyle(.secondary)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(Color(uiColor: .secondarySystemBackground).opacity(0.5),
                        in: RoundedRectangle(cornerRadius: 16))
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.trailing, 40)
    }
}

private enum Markdown {
    /// A reply's Markdown for a `Text`; the plain text if it can't be parsed.
    static func attributed(_ markdown: String) -> AttributedString {
        guard let parsed = try? AttributedString(
            markdown: markdown, options: .init(interpretedSyntax: .full))
        else { return AttributedString(markdown) }
        // A photo link is only its words here (the photo is drawn under the bubble); nothing
        // else could open it.
        let inert = parsed.transformingAttributes(\.link) { link in
            if let url = link.value, url.scheme == "alexia" { link.value = nil }
        }
        return laidOut(inert)
    }

    /// `Text` draws the inline styles but runs the blocks together, so the line breaks, list
    /// markers, bold headings and monospaced code are put in here.
    private static func laidOut(_ source: AttributedString) -> AttributedString {
        var out = AttributedString()
        var previous: [PresentationIntent.IntentType] = []
        var markedItems: Set<Int> = []
        for (intent, range) in source.runs[\.presentationIntent] {
            var piece = AttributedString(source[range])
            let blocks = intent?.components ?? [] // innermost first
            var prefix = ""

            // The marker goes on an item's first block only.
            if let i = blocks.firstIndex(where: isListItem),
               case let .listItem(ordinal) = blocks[i].kind,
               markedItems.insert(blocks[i].identity).inserted {
                var numbered = false
                if i + 1 < blocks.count, case .orderedList = blocks[i + 1].kind { numbered = true }
                let depth = blocks.filter(isListItem).count
                prefix = String(repeating: "    ", count: max(depth - 1, 0)) + (numbered ? "\(ordinal). " : "• ")
            }

            for block in blocks {
                switch block.kind {
                case .header:
                    piece.inlinePresentationIntent = .stronglyEmphasized
                case .codeBlock:
                    piece.inlinePresentationIntent = .code
                    while piece.characters.last == "\n" { piece.characters.removeLast() }
                case .blockQuote:
                    prefix = "▍ " + prefix
                default:
                    break
                }
            }

            if !out.characters.isEmpty {
                out.append(AttributedString(separator(previous, blocks)))
            }
            out.append(AttributedString(prefix))
            out.append(piece)
            previous = blocks
        }
        return out
    }

    private static func isListItem(_ block: PresentationIntent.IntentType) -> Bool {
        if case .listItem = block.kind { return true }
        return false
    }

    /// What goes between two blocks: items of one list and rows of one table sit together,
    /// everything else gets a blank line.
    private static func separator(
        _ a: [PresentationIntent.IntentType], _ b: [PresentationIntent.IntentType]
    ) -> String {
        guard let outerA = a.last, let outerB = b.last, outerA.identity == outerB.identity else { return "\n\n" }
        switch outerB.kind {
        case .orderedList, .unorderedList:
            return "\n"
        case .table:
            let sameRow = a.dropFirst().first?.identity == b.dropFirst().first?.identity
            return sameRow ? " | " : "\n"
        default:
            return "\n\n"
        }
    }
}

/// A photo from this iPhone's library, named by a reply's `alexia://photo/<id>`. Nothing is
/// drawn if it isn't there or Alexia may not see it.
private struct LibraryPhoto: View {
    let id: String
    @State private var image: UIImage?

    var body: some View {
        ZStack {
            if let image {
                Image(uiImage: image)
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: 260, maxHeight: 260)
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                    .accessibilityLabel("Photo")
            } else {
                // Something to hang the task on while there is no picture.
                Color.clear.frame(width: 1, height: 1)
            }
        }
        .task(id: id) { image = await libraryThumbnail(id) }
    }
}

/// Asks for Photos access the first time a photo is to be drawn.
private func libraryThumbnail(_ id: String) async -> UIImage? {
    var status = PHPhotoLibrary.authorizationStatus(for: .readWrite)
    if status == .notDetermined {
        status = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
    }
    guard status == .authorized || status == .limited,
          let asset = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject
    else { return nil }
    let options = PHImageRequestOptions()
    options.deliveryMode = .highQualityFormat // one answer, so the continuation resumes once
    options.isNetworkAccessAllowed = true // a photo kept in iCloud only
    return await withCheckedContinuation { (continuation: CheckedContinuation<UIImage?, Never>) in
        _ = PHImageManager.default().requestImage(
            for: asset, targetSize: CGSize(width: 780, height: 780), contentMode: .aspectFit, options: options
        ) { image, _ in
            continuation.resume(returning: image)
        }
    }
}

/// A file that came with a reply: a picture is drawn, anything else is a chip with its name.
private struct AttachedFile: View {
    let file: PhoneFile
    @State private var image: UIImage?

    var body: some View {
        ZStack {
            if let image {
                Image(uiImage: image)
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: 260, maxHeight: 260)
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                    .accessibilityLabel(file.name)
            } else {
                Label(file.name, systemImage: "doc")
                    .font(.footnote)
                    .lineLimit(1)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .background(Color(uiColor: .tertiarySystemFill), in: Capsule())
            }
        }
        .task(id: file.data) {
            // Decoded once, not on every redraw.
            guard file.mime.lowercased().hasPrefix("image/"), let data = Data(base64Encoded: file.data) else {
                image = nil
                return
            }
            image = UIImage(data: data)
        }
    }
}
