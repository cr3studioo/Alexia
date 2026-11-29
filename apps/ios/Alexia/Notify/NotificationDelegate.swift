import AlexiaKit
import Foundation
import UIKit
import UserNotifications

final class NotificationDelegate: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    static let shared = NotificationDelegate()

    private let lock = NSLock()
    private var notices: [PhoneNotice] = []

    /// The newest `Notices` the hub sent, for `DigestSync`.
    var latestNotices: [PhoneNotice] {
        lock.lock(); defer { lock.unlock() }
        return notices
    }

    func handle(_ down: PhoneDown) {
        switch down {
        case let .notices(items):
            lock.lock(); notices = items; lock.unlock()
        case let .notice(n):
            Task { @MainActor in
                if UIApplication.shared.applicationState != .active { await Notifier.post(notice: n) }
            }
        case let .ask(ask, text):
            Task { @MainActor in
                if UIApplication.shared.applicationState != .active { await Notifier.post(ask: ask, text: text) }
            }
        default:
            break
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        let active = await MainActor.run { UIApplication.shared.applicationState == .active }
        return active ? [] : [.banner, .sound]
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse
    ) async {
        let info = response.notification.request.content.userInfo
        let notice = (info["notice"] as? NSNumber)?.int64Value
        let data = info["data"] as? [String] ?? []
        let action = response.actionIdentifier

        await Core.shared.connect()

        var up: PhoneUp?
        var reply: String?
        switch action {
        case "reply":
            guard let text = (response as? UNTextInputNotificationResponse)?.userText, !text.isEmpty else { return }
            reply = text
            up = .say(id: UUID().uuidString, text: text, files: [], replyTo: notice.map { "n:\($0)" })
        case "yes", "no":
            if let ask = info["ask"] as? String { up = .answer(ask: ask, yes: action == "yes") }
        case let a where a.hasPrefix("b."):
            if let i = Int(a.dropFirst(2)), data.indices.contains(i) {
                up = .button(id: UUID().uuidString, data: data[i])
            }
        default:
            return
        }
        guard let up else { return }
        do {
            try await Core.shared.send(up)
        } catch {
            if let reply, let folder = AppGroup.outbox {
                let item = OutboxItem(
                    id: UUID().uuidString, text: reply, files: [], at: Int64(Date().timeIntervalSince1970 * 1000))
                try? Outbox(folder: folder).put(item)
            } else {
                await Self.note("Couldn't reach your PC.")
            }
        }
    }

    private static func note(_ text: String) async {
        let content = UNMutableNotificationContent()
        content.title = "Alexia"
        content.body = text
        try? await UNUserNotificationCenter.current().add(
            UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
    }
}
