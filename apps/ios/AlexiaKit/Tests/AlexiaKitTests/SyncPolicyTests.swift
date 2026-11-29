import XCTest
@testable import AlexiaKit

final class SyncPolicyTests: XCTestCase {
    /// A healthy phone on cellular with nothing waiting; each test changes what it is about.
    private func conditions(
        battery: Double = 0.8, charging: Bool = false, lowPower: Bool = false, wifi: Bool = false,
        points: Int = 0, since: Int64 = 0
    ) -> Conditions {
        Conditions(
            battery: battery, charging: charging, lowPower: lowPower, wifi: wifi,
            pendingPoints: points, msSinceLastPlaces: since)
    }

    func testChatAlwaysGoes() {
        for battery in [-1.0, 0.0, 0.15, 0.2, 1.0] {
            for charging in [false, true] {
                for lowPower in [false, true] {
                    for wifi in [false, true] {
                        for points in [0, 3, 50] {
                            for since in [Int64(0), SyncPolicy.placesMaxWaitMs, Int64.max] {
                                let c = conditions(
                                    battery: battery, charging: charging, lowPower: lowPower, wifi: wifi,
                                    points: points, since: since)
                                let allowed = SyncPolicy.decide(c)
                                XCTAssertTrue(allowed.contains(.chat), "\(c)")
                                XCTAssertTrue(allowed.contains(.outbox), "\(c)")
                            }
                        }
                    }
                }
            }
        }
    }

    func testLowPowerIsChatOnly() {
        let c = conditions(charging: true, lowPower: true, wifi: true, points: 100)
        XCTAssertEqual(SyncPolicy.decide(c), [.chat, .outbox])
    }

    func testLowBatteryNotChargingIsChatOnly() {
        let draining = conditions(battery: 0.15, wifi: true, points: 100, since: Int64.max)
        XCTAssertEqual(SyncPolicy.decide(draining), [.chat, .outbox])

        let plugged = conditions(battery: 0.15, charging: true, wifi: true)
        XCTAssertTrue(SyncPolicy.decide(plugged).contains(.photos))

        // "Under 20 %": exactly 20 % is not low.
        let edge = conditions(battery: SyncPolicy.lowBattery, wifi: true, points: 3)
        XCTAssertTrue(SyncPolicy.decide(edge).contains(.places))
    }

    func testPlacesOnWifi() {
        XCTAssertTrue(SyncPolicy.decide(conditions(wifi: true, points: 3)).contains(.places))
        XCTAssertFalse(SyncPolicy.decide(conditions(wifi: false, points: 3)).contains(.places))
    }

    func testPlacesBatchOrWait() {
        XCTAssertTrue(SyncPolicy.decide(conditions(points: 50)).contains(.places))
        XCTAssertFalse(SyncPolicy.decide(conditions(points: 49)).contains(.places))

        let sixHours: Int64 = 6 * 3_600_000
        XCTAssertTrue(SyncPolicy.decide(conditions(points: 3, since: sixHours)).contains(.places))
        XCTAssertFalse(SyncPolicy.decide(conditions(points: 3, since: sixHours - 1)).contains(.places))
    }

    func testNoPointsNoPlaces() {
        let c = conditions(charging: true, wifi: true, points: 0, since: Int64.max)
        XCTAssertFalse(SyncPolicy.decide(c).contains(.places))
    }

    func testPhotosNeedPowerAndWifi() {
        XCTAssertFalse(SyncPolicy.decide(conditions(charging: true, wifi: false)).contains(.photos))
        XCTAssertFalse(SyncPolicy.decide(conditions(charging: false, wifi: true)).contains(.photos))
        XCTAssertTrue(SyncPolicy.decide(conditions(charging: true, wifi: true)).contains(.photos))
    }

    func testUnknownBatteryIsFull() {
        let c = conditions(battery: -1, charging: false, wifi: true, points: 3)
        XCTAssertEqual(SyncPolicy.decide(c), [.chat, .outbox, .places])
    }

    func testIntervals() {
        XCTAssertEqual(SyncPolicy.refreshInterval(lowPower: false), 900)
        XCTAssertEqual(SyncPolicy.refreshInterval(lowPower: true), 3600)
    }
}
