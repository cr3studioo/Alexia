import AlexiaKit
import CoreLocation
import Foundation

/// Where the owner has been: visits and significant changes only, no continuous GPS.
/// Recording is local and silent; a coordinate is never logged.
@MainActor enum Places {
    private static let recorder = Recorder()

    static func start() {
        Task { @MainActor in
            // Core reads the pairing asynchronously; look for up to a minute.
            for _ in 0..<60 {
                if Core.shared.link != .unpaired {
                    recorder.begin()
                    return
                }
                try? await Task.sleep(for: .seconds(1))
            }
        }
    }

    @MainActor private final class Recorder: NSObject, CLLocationManagerDelegate {
        private let manager = CLLocationManager()
        private var began = false

        func begin() {
            guard !began else { return }
            began = true
            manager.delegate = self
            manager.requestWhenInUseAuthorization()
            manager.requestAlwaysAuthorization() // may be refused; then only while-in-use points arrive
            manager.allowsBackgroundLocationUpdates = true
            manager.pausesLocationUpdatesAutomatically = true
            manager.startMonitoringVisits()
            manager.startMonitoringSignificantLocationChanges()
        }

        nonisolated func locationManager(_ manager: CLLocationManager, didVisit visit: CLVisit) {
            let coordinate = visit.coordinate
            let accuracy = visit.horizontalAccuracy
            let arrival = visit.arrivalDate
            let departure = visit.departureDate
            Task { @MainActor in
                if arrival != .distantPast { self.keep(arrival, coordinate, accuracy, "arrive") }
                if departure != .distantFuture { self.keep(departure, coordinate, accuracy, "leave") }
                await self.maybeSend()
            }
        }

        nonisolated func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
            let got = locations.map { (at: $0.timestamp, coordinate: $0.coordinate, accuracy: $0.horizontalAccuracy) }
            Task { @MainActor in
                for g in got { self.keep(g.at, g.coordinate, g.accuracy, "point") }
                await self.maybeSend()
            }
        }

        nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {}

        private func keep(_ date: Date, _ c: CLLocationCoordinate2D, _ accuracy: Double, _ kind: String) {
            guard (0...PlaceBuffer.worstAccuracy).contains(accuracy) else { return }
            try? PlacesSync.buffer.append(PlacePoint(
                at: Int64(date.timeIntervalSince1970 * 1000), lat: c.latitude, lon: c.longitude,
                accuracy: accuracy, kind: kind))
        }

        /// A location event can be what launched the app: send now only if the battery rule allows.
        private func maybeSend() async {
            guard SyncPolicy.decide(Refresh.conditions()).contains(.places) else { return }
            await Core.shared.connect()
            await PlacesSync.send()
        }
    }
}
