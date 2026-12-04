import AppIntents

/// "Hey Siri, call Alexia": opens the app on its Call screen (D-P6-15: no CallKit, no push).
struct CallAlexiaIntent: AppIntent {
    static let title: LocalizedStringResource = "Call Alexia"
    static let description = IntentDescription("Talk with Alexia, hands-free.")
    static let openAppWhenRun = true

    @MainActor
    func perform() async throws -> some IntentResult {
        Core.shared.start()
        CallRoute.shared.shown = true
        return .result()
    }
}
