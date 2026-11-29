import Foundation

public enum AppGroup {
    /// SideStore rewrites the group id: read `AlexiaAppGroup` from Info.plist (which it also
    /// rewrites); fall back to the default.
    public static var id: String {
        (Bundle.main.object(forInfoDictionaryKey: "AlexiaAppGroup") as? String) ?? "group.dev.alexia.phone"
    }

    /// nil if the group is not provisioned.
    public static var url: URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: id)
    }

    public static var outbox: URL? { url?.appendingPathComponent("outbox", isDirectory: true) }

    public static var snapshot: URL? { url?.appendingPathComponent("snapshot.json") }
}
