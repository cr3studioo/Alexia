import Foundation

/// What the phone is like right now, as far as syncing cares.
public struct Conditions: Equatable, Sendable {
    public var battery: Double          // 0...1, or -1 when unknown (simulator): treated as 1
    public var charging: Bool           // .charging or .full
    public var lowPower: Bool           // ProcessInfo.isLowPowerModeEnabled
    public var wifi: Bool               // NWPathMonitor: usesInterfaceType(.wifi) and not expensive
    public var pendingPoints: Int
    public var msSinceLastPlaces: Int64 // since the last location batch the hub took

    public init(
        battery: Double, charging: Bool, lowPower: Bool, wifi: Bool, pendingPoints: Int, msSinceLastPlaces: Int64
    ) {
        self.battery = battery
        self.charging = charging
        self.lowPower = lowPower
        self.wifi = wifi
        self.pendingPoints = pendingPoints
        self.msSinceLastPlaces = msSinceLastPlaces
    }
}

/// What may go now.
public struct Allowed: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }

    public static let chat = Allowed(rawValue: 1 << 0) // chat and approvals
    public static let outbox = Allowed(rawValue: 1 << 1)
    public static let places = Allowed(rawValue: 1 << 2)
    public static let photos = Allowed(rawValue: 1 << 3)
}

/// The battery rule (D-P5-13, PH-11).
public enum SyncPolicy {
    public static func decide(_ c: Conditions) -> Allowed {
        var allowed: Allowed = [.chat, .outbox]
        // An unknown battery (-1) is never "low".
        let low = c.battery >= 0 && c.battery < lowBattery && !c.charging
        if c.lowPower || low { return allowed }
        if c.pendingPoints > 0,
           c.wifi || c.pendingPoints >= placesBatchMin || c.msSinceLastPlaces >= placesMaxWaitMs {
            allowed.insert(.places)
        }
        if c.charging && c.wifi {
            allowed.insert(.photos)
        }
        return allowed
    }

    /// The earliest next background refresh to ask for, in seconds.
    public static func refreshInterval(lowPower: Bool) -> TimeInterval {
        lowPower ? 3600 : 900
    }

    public static let placesBatchMin = 50
    public static let placesMaxWaitMs: Int64 = 6 * 3_600_000
    public static let lowBattery = 0.20
}
