import AppIntents
import AlexiaKit
import Foundation

/// "Tell Alexia …": sends a note and returns at once; kept in the outbox if the PC is out of reach.
struct TellAlexiaIntent: AppIntent {
    static let title: LocalizedStringResource = "Tell Alexia"
    static let description = IntentDescription("Send Alexia a note.")
    static let openAppWhenRun = false

    @Parameter(title: "Note", requestValueDialog: "What do you want to tell her?")
    var note: String

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let core = Core.shared
        core.start()
        if core.link != .online { await core.connect() }
        let id = UUID().uuidString
        do {
            try await core.send(.say(id: id, text: note, files: [], replyTo: nil))
            return .result(dialog: "Sent.")
        } catch {
            let item = OutboxItem(id: id, text: note, files: [], at: Int64(Date().timeIntervalSince1970 * 1000))
            if let folder = AppGroup.outbox, (try? Outbox(folder: folder).put(item)) != nil {
                return .result(dialog: "Saved; I'll send it when I reach your PC.")
            }
            return .result(dialog: "I couldn't send that, and I couldn't save it either.")
        }
    }
}
