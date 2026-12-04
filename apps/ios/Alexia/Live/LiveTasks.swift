import ActivityKit
import AlexiaKit
import UIKit
import WidgetKit

/// Run lines → Live Activity; Status lines → the widget's snapshot (D-P5-4, D-P5-9). No push.
@MainActor enum LiveTasks {
    private static var tracker = RunTracker()
    /// The last snapshot written and when, for StatusSync.
    private(set) static var last: Snapshot?
    private(set) static var lastAt: Date?

    private static let staleAfter: TimeInterval = 15 * 60

    static func handle(_ down: PhoneDown) {
        switch down {
        case let .run(run, state, step, summary):
            let inFront = UIApplication.shared.applicationState == .active
            if let a = tracker.apply(run: run, state: state, step: step, summary: summary, inFront: inFront) {
                perform(a, summary: summary, step: step)
            }
        case let .status(s):
            store(Snapshot.from(s, reachable: true))
            for a in tracker.reconcile(running: s.running) { perform(a, summary: "", step: 0) }
        default:
            break
        }
    }

    /// Writes the snapshot into the app group and asks the widget to reload.
    static func store(_ snapshot: Snapshot) {
        last = snapshot
        lastAt = Date()
        if let url = AppGroup.snapshot { try? snapshot.write(to: url) }
        WidgetCenter.shared.reloadTimelines(ofKind: "AlexiaStatus")
    }

    private static func content(_ state: String, _ step: UInt32, _ summary: String, stale: Bool) -> ActivityContent<TaskAttributes.ContentState> {
        let now = Date()
        return ActivityContent(
            state: .init(step: step, summary: summary, state: state, updatedAt: now),
            staleDate: stale ? now.addingTimeInterval(staleAfter) : nil)
    }

    private static func find(_ run: String) -> Activity<TaskAttributes>? {
        Activity<TaskAttributes>.activities.first { $0.attributes.run == run }
    }

    private static func perform(_ action: RunTracker.Action, summary: String, step: UInt32) {
        switch action {
        case let .start(run):
            guard ActivityAuthorizationInfo().areActivitiesEnabled else { return }
            // Throws when the app is not in front; ignored.
            _ = try? Activity.request(
                attributes: TaskAttributes(run: run),
                content: content("started", step, summary, stale: true))
        case let .update(run, step, summary):
            guard let a = find(run) else { return }
            let c = content("step", step, summary, stale: true)
            Task { await a.update(c) }
        case let .end(run, state):
            guard let a = find(run) else { return }
            let c = content(state.rawValue, a.content.state.step, a.content.state.summary, stale: false)
            Task { await a.end(c, dismissalPolicy: .after(Date().addingTimeInterval(5 * 60))) }
        }
    }
}
