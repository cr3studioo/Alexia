import Foundation

// The Swift mirror of `alexia_mesh::voice` (v3/crates/alexia-mesh/src/voice.rs), as the phone's
// core hands it to the app (v3/crates/alexia-phone/src/ffi.rs, `event_json`).
// Change both sides together. Never log a line: it is speech.

/// A line from the hub on the voice link.
public enum VoiceDown: Equatable, Sendable {
    /// Her speech for utterance `id`: `rate` Hz mono 16-bit little-endian, base64, at `volume` 0...1.
    case play(id: String, pcm: String, rate: UInt32, volume: Float)
    /// Stop `id`, or everything, now.
    case stop(id: String?)
    /// For the call screen's label.
    case state(listening: Bool, speaking: Bool)
}

extension VoiceDown: Decodable {
    private enum CodingKeys: String, CodingKey { case t, id, pcm, rate, volume, listening, speaking }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decode(String.self, forKey: .t) {
        case "play":
            self = .play(
                id: try c.decode(String.self, forKey: .id),
                pcm: try c.decode(String.self, forKey: .pcm),
                rate: try c.decode(UInt32.self, forKey: .rate),
                volume: try c.decode(Float.self, forKey: .volume))
        case "stop":
            self = .stop(id: try c.decodeIfPresent(String.self, forKey: .id))
        case "state":
            self = .state(
                listening: try c.decode(Bool.self, forKey: .listening),
                speaking: try c.decode(Bool.self, forKey: .speaking))
        case let other:
            throw DecodingError.dataCorruptedError(forKey: .t, in: c, debugDescription: "unknown tag \(other)")
        }
    }
}

/// What the core's `next` says about the voice link. Its tags never collide with `PhoneDown`'s.
public enum VoiceEvent: Equatable, Sendable {
    case speech(VoiceDown)
    /// The voice link ended (either side).
    case speechClosed

    /// nil for anything that is not a voice event, or a line from a newer hub.
    public static func decode(_ line: String) -> VoiceEvent? {
        try? JSONDecoder().decode(VoiceEvent.self, from: Data(line.utf8))
    }
}

extension VoiceEvent: Decodable {
    private enum CodingKeys: String, CodingKey { case t, line }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decode(String.self, forKey: .t) {
        case "speech":
            self = .speech(try c.decode(VoiceDown.self, forKey: .line))
        case "speechClosed":
            self = .speechClosed
        case let other:
            throw DecodingError.dataCorruptedError(forKey: .t, in: c, debugDescription: "unknown tag \(other)")
        }
    }
}

/// 16-bit samples as the wire carries them: little-endian, base64.
public func pcmBase64(_ samples: [Int16]) -> String {
    var data = Data(capacity: samples.count * 2)
    for sample in samples {
        let bits = UInt16(bitPattern: sample)
        data.append(UInt8(truncatingIfNeeded: bits))
        data.append(UInt8(truncatingIfNeeded: bits >> 8))
    }
    return data.base64EncodedString()
}

/// The other way. nil if the text is not base64 or holds half a sample.
public func samples(fromBase64 text: String) -> [Int16]? {
    guard let data = Data(base64Encoded: text), data.count % 2 == 0 else { return nil }
    let bytes = [UInt8](data)
    return stride(from: 0, to: bytes.count, by: 2).map { i in
        Int16(bitPattern: UInt16(bytes[i]) | (UInt16(bytes[i + 1]) << 8))
    }
}

/// Cuts a stream of Float32 microphone samples, at any rate, into the wire's chunks: 100 ms of
/// 16 kHz Int16, resampled linearly. What does not fill a chunk waits for the next `push`.
public struct Chunker: Sendable {
    public static let outputRate: Double = 16_000
    /// Samples in one chunk: 100 ms.
    public static let chunkSamples = 1_600

    /// Input samples per output sample.
    private let step: Double
    /// Where the next output sample falls, in input samples from the start of `held`.
    private var position: Double = 0
    private var held: [Float] = []
    private var ready: [Int16] = []

    /// `inputRate` in Hz, above zero.
    public init(inputRate: Double) {
        precondition(inputRate > 0, "a microphone has a sample rate")
        step = inputRate / Chunker.outputRate
    }

    /// Takes the next samples; returns every chunk they completed, oldest first.
    public mutating func push(_ input: [Float]) -> [[Int16]] {
        held.append(contentsOf: input)
        while true {
            let i = Int(position)
            guard i < held.count else { break }
            let fraction = Float(position - Double(i))
            var value = held[i]
            if fraction > 0 {
                // Between two samples: the second one has to be here.
                guard i + 1 < held.count else { break }
                value += (held[i + 1] - value) * fraction
            }
            ready.append(Chunker.sample(value))
            position += step
        }
        let used = min(Int(position), held.count)
        held.removeFirst(used)
        position -= Double(used)

        var chunks: [[Int16]] = []
        var start = 0
        while ready.count - start >= Chunker.chunkSamples {
            chunks.append(Array(ready[start..<start + Chunker.chunkSamples]))
            start += Chunker.chunkSamples
        }
        ready.removeFirst(start)
        return chunks
    }

    private static func sample(_ value: Float) -> Int16 {
        guard value.isFinite else { return 0 }
        return Int16((min(max(value, -1), 1) * 32_767).rounded())
    }
}
