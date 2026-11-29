import ActivityKit
import SwiftUI
import WidgetKit

private struct TaskLine: View {
    let state: TaskAttributes.ContentState
    let stale: Bool

    var body: some View {
        HStack {
            if state.state == "done" {
                Image(systemName: "checkmark.circle.fill")
            } else if state.state == "stopped" || state.state == "failed" {
                Image(systemName: "xmark.circle.fill")
            } else {
                ProgressView()
            }
            VStack(alignment: .leading) {
                Text(state.summary).lineLimit(2)
                Text("step \(state.step)").font(.caption)
                if stale {
                    Text("updated \(state.updatedAt, style: .relative) ago").font(.caption2).foregroundStyle(.secondary)
                }
            }
            Spacer(minLength: 0)
        }
    }
}

struct TaskActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: TaskAttributes.self) { context in
            TaskLine(state: context.state, stale: context.isStale).padding()
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.center) {
                    Text(context.state.summary).lineLimit(2)
                }
            } compactLeading: {
                Image(systemName: "circle.fill").font(.caption2)
            } compactTrailing: {
                Text("\(context.state.step)")
            } minimal: {
                Image(systemName: "circle.fill").font(.caption2)
            }
        }
    }
}
