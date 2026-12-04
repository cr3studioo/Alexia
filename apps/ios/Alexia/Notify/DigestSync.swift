import AlexiaKit

/// After a background sync: what she said meanwhile becomes one notification (PH-04, D-P5-8).
enum DigestSync {
    static func afterSync() async {
        guard let note = Digest.make(NotificationDelegate.shared.latestNotices, shown: Notifier.shown) else { return }
        await Notifier.post(note)
    }
}
