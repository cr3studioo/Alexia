import AppIntents
import AlexiaKit
import Foundation

/// "Hey Siri, ask Alexia …": one turn in the one conversation, answered aloud. Never logs text.
struct AskAlexiaIntent: AppIntent {
    static let title: LocalizedStringResource = "Ask Alexia"
    static let description = IntentDescription("Ask Alexia something and hear her answer.")
    static let openAppWhenRun = false

    @Parameter(title: "Question", requestValueDialog: "What do you want to ask?")
    var question: String

    @MainActor
    func perform() async throws -> some IntentResult & ReturnsValue<String> & ProvidesDialog {
        let core = Core.shared
        core.start()
        if core.link != .online { await core.connect() }
        let id = UUID().uuidString
        do {
            try await core.send(.say(id: id, text: question, files: [], replyTo: nil))
        } catch {
            // Nothing is kept: a question with no answer is useless later.
            return .result(value: "", dialog: "I can't reach your PC right now.")
        }
        // `waitReply` also covers a `Took` that already arrived.
        if let text = await core.waitReply(toSay: id, timeout: 25) {
            return .result(value: text, dialog: IntentDialog(stringLiteral: Speakable.make(text)))
        }
        return .result(value: "", dialog: "She's still working on it. The answer will be in the app.")
    }
}
