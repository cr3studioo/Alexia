import AlexiaKit
import Observation

/// The owner's one conversation (CH-17) as the app holds it. It lives as long as the app does.
@MainActor @Observable final class Conversation {
    static let shared = Conversation()

    var transcript = Transcript()
    /// The approval waiting for a Yes or No, if one is.
    var asking: (ask: String, text: String)? = nil

    private init() {}

    func handle(_ down: PhoneDown) {
        if case let .ask(ask, text) = down {
            asking = (ask: ask, text: text)
        } else {
            transcript.apply(down)
        }
    }
}
