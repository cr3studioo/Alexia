import ActivityKit
import Foundation

struct TaskAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        var step: UInt32
        var summary: String
        var state: String
        var updatedAt: Date
    }

    var run: String
}
