import AlexiaKit
import SwiftUI
import WidgetKit

struct StatusEntry: TimelineEntry {
    let date: Date
    let snapshot: Snapshot?
}

struct StatusProvider: TimelineProvider {
    private func current() -> Snapshot? { AppGroup.snapshot.flatMap { Snapshot.read(from: $0) } }

    func placeholder(in context: Context) -> StatusEntry {
        StatusEntry(date: Date(), snapshot: Snapshot(lastReply: "Alexia", running: 0, next: nil, unread: 0, at: Int64(Date().timeIntervalSince1970 * 1000), reachable: true))
    }

    func getSnapshot(in context: Context, completion: @escaping (StatusEntry) -> Void) {
        completion(StatusEntry(date: Date(), snapshot: current()))
    }

    // A fallback: the real refresh is reloadTimelines from the app.
    func getTimeline(in context: Context, completion: @escaping (Timeline<StatusEntry>) -> Void) {
        let now = Date()
        completion(Timeline(entries: [StatusEntry(date: now, snapshot: current())], policy: .after(now.addingTimeInterval(15 * 60))))
    }
}

struct StatusView: View {
    let entry: StatusEntry
    @Environment(\.widgetFamily) private var family

    var body: some View {
        Group {
            if let s = entry.snapshot { content(s) } else { Text("Open Alexia to pair.").font(.footnote) }
        }
        .widgetURL(URL(string: "alexia://open"))
        .containerBackground(.fill.tertiary, for: .widget)
    }

    private func counts(_ s: Snapshot) -> String {
        "\(s.running) running · \(s.unread) unread"
    }

    @ViewBuilder private func content(_ s: Snapshot) -> some View {
        let age = Snapshot.age(at: s.at, now: Int64(entry.date.timeIntervalSince1970 * 1000))
        switch family {
        case .accessoryInline:
            Text(counts(s))
        case .accessoryRectangular:
            VStack(alignment: .leading) {
                Text(s.lastReply ?? "No reply yet").lineLimit(2)
                Text(counts(s)).font(.caption2)
            }
        default:
            VStack(alignment: .leading, spacing: 4) {
                Text(s.lastReply ?? "No reply yet").font(.subheadline).lineLimit(family == .systemSmall ? 3 : 4)
                Spacer(minLength: 0)
                Text(counts(s)).font(.caption)
                if let next = s.next { Text("Next: \(next)").font(.caption).lineLimit(1) }
                Text(s.reachable ? age : age + " · offline").font(.caption2).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

struct StatusWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "AlexiaStatus", provider: StatusProvider()) { entry in
            StatusView(entry: entry)
        }
        .configurationDisplayName("Alexia")
        .description("Her last reply and what is running.")
        .supportedFamilies([.systemSmall, .systemMedium, .accessoryRectangular, .accessoryInline])
    }
}
