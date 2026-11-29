import AppIntents

/// App Shortcuts: work with no setup and no Siri entitlement (D216: the phone's wake word is Siri's).
struct AlexiaShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: AskAlexiaIntent(),
            phrases: ["Ask \(.applicationName)", "Ask \(.applicationName) a question"],
            shortTitle: "Ask Alexia",
            systemImageName: "bubble.left.and.text.bubble.right")
        AppShortcut(
            intent: TellAlexiaIntent(),
            phrases: ["Tell \(.applicationName)", "Note for \(.applicationName)"],
            shortTitle: "Tell Alexia",
            systemImageName: "square.and.pencil")
        AppShortcut(
            intent: CallAlexiaIntent(),
            phrases: ["Call \(.applicationName)", "Talk to \(.applicationName)"],
            shortTitle: "Call Alexia",
            systemImageName: "phone.fill")
    }
}
