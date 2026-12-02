import AlexiaKit
import Foundation
import HealthKit
import os

/// Read-only Apple Health: sleep, workouts, daily steps, resting heart rate. Never writes to Health,
/// never logs a value.
@MainActor enum Health {
    private static let store = HKHealthStore()
    private static let log = Logger(subsystem: "dev.alexia.phone", category: "health")
    private static let firstDays = 30
    private static let stepsKey = "health.steps"

    private static let sleep = HKCategoryType(.sleepAnalysis)
    private static let steps = HKQuantityType(.stepCount)
    private static let restingHr = HKQuantityType(.restingHeartRate)

    /// Asks once (iOS remembers the answer). A signature without the HealthKit entitlement fails
    /// here quietly, and then nothing is ever read or sent.
    static func requestAuthorization() async {
        guard HKHealthStore.isHealthDataAvailable() else { return }
        do {
            try await store.requestAuthorization(
                toShare: [], read: [sleep, HKObjectType.workoutType(), steps, restingHr])
        } catch {
            log.notice("health: authorization failed")
        }
    }

    /// Moves what is new since the last time into `buffer`. An anchor moves only after its rows are
    /// on disk; a type that cannot be read now (locked phone, refused) is tried again next time.
    static func collect(into buffer: HealthBuffer) async {
        guard HKHealthStore.isHealthDataAvailable() else { return }
        for type in [sleep, HKObjectType.workoutType(), restingHr] as [HKSampleType] {
            await samples(of: type, into: buffer)
        }
        await dailySteps(into: buffer)
    }

    private static var since: Date {
        let today = Calendar.current.startOfDay(for: Date())
        return Calendar.current.date(byAdding: .day, value: -firstDays, to: today) ?? today
    }

    private static func samples(of type: HKSampleType, into buffer: HealthBuffer) async {
        let key = "health.anchor.\(type.identifier)"
        let anchor = UserDefaults.standard.data(forKey: key)
            .flatMap { try? NSKeyedUnarchiver.unarchivedObject(ofClass: HKQueryAnchor.self, from: $0) }
        // Only the first run is limited by date: later, a watch may sync older samples.
        let predicate = anchor == nil ? HKQuery.predicateForSamples(withStart: since, end: nil) : nil
        let got: (rows: [HealthRow], anchor: Data?)? = await withCheckedContinuation { done in
            let query = HKAnchoredObjectQuery(
                type: type, predicate: predicate, anchor: anchor, limit: HKObjectQueryNoLimit
            ) { _, samples, _, newAnchor, error in
                guard error == nil, let samples else { return done.resume(returning: nil) }
                let data = newAnchor.flatMap {
                    try? NSKeyedArchiver.archivedData(withRootObject: $0, requiringSecureCoding: true)
                }
                done.resume(returning: (samples.compactMap { row($0) }, data))
            }
            store.execute(query)
        }
        guard let got else { return }
        do { try buffer.append(got.rows) } catch { return }
        if let data = got.anchor { UserDefaults.standard.set(data, forKey: key) }
    }

    /// One row per day, sent again with the same id when the total changes. `end` is now for today
    /// and the day's last millisecond afterwards, so the final total is newer than any partial one.
    private static func dailySteps(into buffer: HealthBuffer) async {
        let calendar = Calendar.current
        let from = since
        let now = Date()
        let days: [(start: Date, total: Double)]? = await withCheckedContinuation { done in
            let query = HKStatisticsCollectionQuery(
                quantityType: steps,
                quantitySamplePredicate: HKQuery.predicateForSamples(withStart: from, end: nil),
                options: .cumulativeSum, anchorDate: from, intervalComponents: DateComponents(day: 1))
            query.initialResultsHandler = { _, results, _ in
                guard let results else { return done.resume(returning: nil) }
                var days: [(start: Date, total: Double)] = []
                results.enumerateStatistics(from: from, to: now) { day, _ in
                    if let sum = day.sumQuantity() {
                        days.append((day.startDate, sum.doubleValue(for: .count()).rounded()))
                    }
                }
                done.resume(returning: days)
            }
            store.execute(query)
        }
        guard let days else { return }
        let sent = UserDefaults.standard.dictionary(forKey: stepsKey) as? [String: Double] ?? [:]
        var totals: [String: Double] = [:]
        var rows: [HealthRow] = []
        for day in days {
            let c = Calendar(identifier: .gregorian).dateComponents([.year, .month, .day], from: day.start)
            let id = String(format: "steps:%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
            totals[id] = day.total
            guard sent[id] != day.total, let next = calendar.date(byAdding: .day, value: 1, to: day.start)
            else { continue }
            rows.append(HealthRow(
                id: id, kind: "steps", start: ms(day.start), end: Swift.min(ms(now), ms(next) - 1),
                value: day.total, unit: "count"))
        }
        do { try buffer.append(rows) } catch { return }
        UserDefaults.standard.set(totals, forKey: stepsKey)
    }

    nonisolated private static func ms(_ date: Date) -> Int64 { Int64(date.timeIntervalSince1970 * 1000) }

    nonisolated private static func row(_ sample: HKSample) -> HealthRow? {
        let id = sample.uuid.uuidString
        let start = ms(sample.startDate)
        let end = ms(sample.endDate)
        let device = sample.device?.name
        if let workout = sample as? HKWorkout {
            return HealthRow(
                id: id, kind: "workout", start: start, end: end,
                activity: activity(workout.workoutActivityType), device: device)
        }
        if let category = sample as? HKCategorySample {
            guard let stage = HealthStage.name(category.value) else { return nil }
            return HealthRow(id: id, kind: "sleep", start: start, end: end, stage: stage, device: device)
        }
        if let quantity = sample as? HKQuantitySample {
            let bpm = quantity.quantity.doubleValue(for: HKUnit.count().unitDivided(by: .minute()))
            return HealthRow(
                id: id, kind: "restingHr", start: start, end: end, value: bpm, unit: "bpm", device: device)
        }
        return nil
    }

    /// The names `life-log` uses; anything else is just a workout.
    nonisolated private static func activity(_ type: HKWorkoutActivityType) -> String {
        switch type {
        case .running: return "run"
        case .walking: return "walk"
        case .cycling: return "ride"
        case .swimming: return "swim"
        case .hiking: return "hike"
        case .yoga: return "yoga"
        case .traditionalStrengthTraining, .functionalStrengthTraining: return "strength"
        default: return "workout"
        }
    }
}
