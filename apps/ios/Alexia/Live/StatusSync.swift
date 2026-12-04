import AlexiaKit
import Foundation

@MainActor enum StatusSync {
    /// If no Status arrived during this sync, rewrite the last snapshot with the link's state.
    static func afterSync() async {
        if let at = LiveTasks.lastAt, Date().timeIntervalSince(at) < 60 { return }
        guard var s = LiveTasks.last else { return }
        s.reachable = Core.shared.link == .online
        LiveTasks.store(s)
    }
}
