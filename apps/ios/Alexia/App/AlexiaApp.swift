import AlexiaKit
import SwiftUI
import UIKit
import UserNotifications

@main
struct AlexiaApp: App {
    @Environment(\.scenePhase) private var scenePhase

    @MainActor init() {
        // Fixed here so later tasks replace the files these name and never edit this one.
        Core.shared.handlers = [ChatView.Model.handle, NotificationDelegate.shared.handle, LiveTasks.handle]
        Refresh.register()
        Places.start()
        UNUserNotificationCenter.current().delegate = NotificationDelegate.shared
        Core.shared.start()
    }

    var body: some Scene {
        WindowGroup { RootView() }
            .onChange(of: scenePhase) { _, phase in
                switch phase {
                case .active:
                    Task {
                        await Core.shared.connect()
                        try? await Core.shared.send(.presence(idleMs: 0, locked: false))
                    }
                case .background:
                    // Ask for a little time so the goodbye finishes before iOS suspends us.
                    var task = UIBackgroundTaskIdentifier.invalid
                    task = UIApplication.shared.beginBackgroundTask { UIApplication.shared.endBackgroundTask(task) }
                    Task {
                        try? await Core.shared.send(.presence(idleMs: 3_600_000, locked: false))
                        Refresh.schedule()
                        await Core.shared.disconnect()
                        UIApplication.shared.endBackgroundTask(task)
                    }
                default:
                    break
                }
            }
    }
}
