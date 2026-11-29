import AlexiaKit
import Foundation
import UserNotifications

/// Local notifications (PH-04, PH-12). Never logs notice text.
enum Notifier {
    private static let shownKey = "notify.shown"
    private static let shownMax = 500

    static func authorize() async {
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])
    }

    static var shown: Set<Int64> {
        Set((UserDefaults.standard.array(forKey: shownKey) as? [NSNumber] ?? []).map(\.int64Value))
    }

    static func markShown(_ ids: [Int64]) {
        var all = (UserDefaults.standard.array(forKey: shownKey) as? [NSNumber] ?? []).map(\.int64Value)
        for id in ids where !all.contains(id) { all.append(id) }
        if all.count > shownMax { all.removeFirst(all.count - shownMax) }
        UserDefaults.standard.set(all.map { NSNumber(value: $0) }, forKey: shownKey)
    }

    static func post(_ note: DigestNote) async {
        await deliver(
            title: note.title, body: note.body, buttons: note.buttons,
            info: info(kind: "notice", notice: note.noticeId, ask: nil, buttons: note.buttons), id: note.noticeId)
        markShown(note.ids)
    }

    static func post(notice: PhoneNotice) async {
        if let id = notice.id, shown.contains(id) { return }
        await deliver(
            title: "Alexia", body: notice.text, buttons: notice.buttons,
            info: info(kind: "notice", notice: notice.id, ask: nil, buttons: notice.buttons), id: notice.id)
        if let id = notice.id { markShown([id]) }
    }

    static func post(ask: String, text: String) async {
        await deliver(
            title: "Alexia asks", body: text, buttons: [],
            info: info(kind: "ask", notice: nil, ask: ask, buttons: []), category: "ask", id: nil)
    }

    private static func info(kind: String, notice: Int64?, ask: String?, buttons: [PhoneButton]) -> [String: Any] {
        var d: [String: Any] = ["kind": kind, "data": buttons.map(\.data)]
        if let notice { d["notice"] = notice }
        if let ask { d["ask"] = ask }
        return d
    }

    private static func deliver(
        title: String, body: String, buttons: [PhoneButton], info: [String: Any],
        category: String? = nil, id: Int64?
    ) async {
        let center = UNUserNotificationCenter.current()
        await authorize()
        await registerCategories(adding: buttons, center: center)
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.sound = .default
        content.userInfo = info
        content.categoryIdentifier = category ?? categoryId(buttons)
        let request = UNNotificationRequest(
            identifier: id.map { "notice.\($0)" } ?? UUID().uuidString, content: content, trigger: nil)
        try? await center.add(request)
    }

    static func categoryId(_ buttons: [PhoneButton]) -> String {
        "n." + buttons.map(\.label).joined(separator: "|")
    }

    /// Categories are replaced as a whole, so keep the ones already known.
    private static func registerCategories(adding buttons: [PhoneButton], center: UNUserNotificationCenter) async {
        var categories = await center.notificationCategories()
        let id = categoryId(buttons)
        if !categories.contains(where: { $0.identifier == id }) {
            let reply = UNTextInputNotificationAction(
                identifier: "reply", title: "Reply", options: [],
                textInputButtonTitle: "Send", textInputPlaceholder: "Answer Alexia")
            let actions = buttons.enumerated().map { i, b in
                UNNotificationAction(identifier: "b.\(i)", title: b.label, options: [])
            }
            categories.insert(UNNotificationCategory(
                identifier: id, actions: [reply] + actions, intentIdentifiers: [], options: []))
        }
        if !categories.contains(where: { $0.identifier == "ask" }) {
            categories.insert(UNNotificationCategory(
                identifier: "ask",
                actions: [UNNotificationAction(identifier: "yes", title: "Yes", options: []),
                          UNNotificationAction(identifier: "no", title: "No", options: [])],
                intentIdentifiers: [], options: []))
        }
        center.setNotificationCategories(categories)
    }
}
