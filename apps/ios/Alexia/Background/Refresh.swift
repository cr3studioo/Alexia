import AlexiaKit
import BackgroundTasks
import Foundation
import Network
import UIKit

/// Background time (D-P5-13): iOS decides when it comes; each run connects, syncs what
/// `SyncPolicy` allows, and lets go.
enum Refresh {
    // Both are listed in Info.plist's BGTaskSchedulerPermittedIdentifiers; `register` crashes otherwise.
    private static let refreshID = "dev.alexia.phone.refresh"
    private static let photosID = "dev.alexia.phone.photos"

    private static let historyWait: TimeInterval = 10
    private static let photosRun: TimeInterval = 25 * 60

    private static let path: NWPathMonitor = {
        let monitor = NWPathMonitor()
        monitor.start(queue: DispatchQueue(label: "dev.alexia.phone.path"))
        return monitor
    }()

    /// Background runs that are using the link right now.
    @MainActor private static var runs = 0
    @MainActor private static var listening = false
    /// How many `History` lines have arrived since `listen`.
    @MainActor private static var histories = 0

    /// Must run before the app finishes launching.
    @MainActor static func register() {
        _ = path // start watching the network now, so it has reported by the time a task asks
        HealthSync.start() // sends when the app becomes active
        _ = BGTaskScheduler.shared.register(forTaskWithIdentifier: refreshID, using: nil) { task in
            handle(task) { await syncOnce() }
        }
        _ = BGTaskScheduler.shared.register(forTaskWithIdentifier: photosID, using: nil) { task in
            handle(task) { await indexPhotos() }
        }
    }

    /// Ask for the next refresh and the next photo run. A new request replaces the pending one.
    static func schedule() {
        let lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        let refresh = BGAppRefreshTaskRequest(identifier: refreshID)
        refresh.earliestBeginDate = Date(timeIntervalSinceNow: SyncPolicy.refreshInterval(lowPower: lowPower))
        // `submit` throws where background tasks are off (the simulator, or the owner's setting):
        // there is then nothing to do until the app is next opened.
        try? BGTaskScheduler.shared.submit(refresh)

        let photos = BGProcessingTaskRequest(identifier: photosID)
        photos.requiresExternalPower = true
        photos.requiresNetworkConnectivity = true
        try? BGTaskScheduler.shared.submit(photos)
    }

    @MainActor static func conditions() -> Conditions {
        let device = UIDevice.current
        device.isBatteryMonitoringEnabled = true
        let network = path.currentPath
        return Conditions(
            battery: Double(device.batteryLevel),
            charging: device.batteryState == .charging || device.batteryState == .full,
            lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled,
            wifi: network.usesInterfaceType(.wifi) && !network.isExpensive,
            pendingPoints: PlacesSync.pending,
            msSinceLastPlaces: PlacesSync.msSinceLast)
    }

    /// One sync: connect, wait ≤ 10 s for History, then by `decide`: PlacesSync.send() if .places;
    /// DigestSync.afterSync(); StatusSync.afterSync(); disconnect. Outbox goes inside connect() (P5-11).
    @MainActor static func syncOnce() async {
        listen()
        runs += 1
        // A link that is already up has had its History.
        let wasOnline = Core.shared.link == .online
        let seen = histories
        await Core.shared.connect()
        if !wasOnline { await waitForHistory(after: seen) }
        if !Task.isCancelled, SyncPolicy.decide(conditions()).contains(.places) {
            await PlacesSync.send()
        }
        if !Task.isCancelled { await HealthSync.send() }
        if !Task.isCancelled { await DigestSync.afterSync() }
        if !Task.isCancelled { await StatusSync.afterSync() }
        await letGo()
    }

    // MARK: the tasks

    /// BGTask is not Sendable; it is only completed once, by the job below.
    private struct Running: @unchecked Sendable { let task: BGTask }

    /// Ask for the next one first, so a run that is cut short does not end the chain.
    private static func handle(_ task: BGTask, _ work: @escaping @MainActor @Sendable () async -> Void) {
        schedule()
        let running = Running(task: task)
        let job = Task { @MainActor in
            await work()
            running.task.setTaskCompleted(success: !Task.isCancelled)
        }
        task.expirationHandler = { job.cancel() }
    }

    @MainActor private static func indexPhotos() async {
        await waitForPath()
        guard !Task.isCancelled, SyncPolicy.decide(conditions()).contains(.photos) else { return }
        runs += 1
        await Core.shared.connect()
        if !Task.isCancelled {
            await PhotosSync.run(until: Date(timeIntervalSinceNow: photosRun))
        }
        await letGo()
    }

    // MARK: helpers

    /// Adds one handler to Core's list, once, to see `History` arrive.
    @MainActor private static func listen() {
        guard !listening else { return }
        listening = true
        Core.shared.handlers.append { down in
            if case .history = down { histories += 1 }
        }
    }

    /// Returns when a new History has arrived, the link has failed, or `historyWait` has passed.
    @MainActor private static func waitForHistory(after seen: Int) async {
        let end = Date(timeIntervalSinceNow: historyWait)
        while histories == seen, Date() < end, !Task.isCancelled,
              Core.shared.link == .online || Core.shared.link == .connecting {
            try? await Task.sleep(for: .milliseconds(100))
        }
    }

    /// A monitor started a moment ago may not have reported yet: give it up to 2 s.
    @MainActor private static func waitForPath() async {
        for _ in 0..<20 where path.currentPath.status != .satisfied {
            try? await Task.sleep(for: .milliseconds(100))
        }
    }

    /// Disconnect when the last background run ends. A link the owner is looking at, or one another
    /// run still needs, stays.
    @MainActor private static func letGo() async {
        runs -= 1
        guard runs == 0, UIApplication.shared.applicationState == .background else { return }
        await Core.shared.disconnect()
    }
}
