import AlexiaKit
import UserNotifications

// Stub; P5-14 replaces this file.
final class NotificationDelegate: NSObject, UNUserNotificationCenterDelegate {
    static let shared = NotificationDelegate()
    func handle(_ down: PhoneDown) {}
}
