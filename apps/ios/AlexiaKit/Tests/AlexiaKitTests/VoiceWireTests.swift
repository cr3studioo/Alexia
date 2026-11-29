import XCTest
@testable import AlexiaKit

final class VoiceWireTests: XCTestCase {
    func testDecodesPlayStopState() throws {
        let cases: [(String, VoiceDown)] = [
            (#"{"t":"play","id":"u-1","pcm":"AAAA","rate":24000,"volume":0.35}"#,
             .play(id: "u-1", pcm: "AAAA", rate: 24_000, volume: 0.35)),
            (#"{"t":"play","id":"u-2","pcm":"","rate":22050,"volume":1}"#,
             .play(id: "u-2", pcm: "", rate: 22_050, volume: 1)),
            (#"{"t":"stop","id":"u-1"}"#, .stop(id: "u-1")),
            (#"{"t":"stop"}"#, .stop(id: nil)),
            (#"{"t":"state","listening":true,"speaking":false}"#, .state(listening: true, speaking: false)),
            (#"{"t":"state","listening":false,"speaking":true}"#, .state(listening: false, speaking: true)),
        ]
        for (line, expected) in cases {
            XCTAssertEqual(try JSONDecoder().decode(VoiceDown.self, from: Data(line.utf8)), expected, line)
        }
        for bad in [#"{"t":"play","id":"u-1"}"#, #"{"t":"future"}"#, "not json"] {
            XCTAssertThrowsError(try JSONDecoder().decode(VoiceDown.self, from: Data(bad.utf8)), bad)
        }
    }

    func testDecodesVoiceEventWrapper() {
        // The key order is the core's: serde_json sorts them.
        XCTAssertEqual(
            VoiceEvent.decode(#"{"line":{"t":"stop","id":"u-1"},"t":"speech"}"#),
            .speech(.stop(id: "u-1")))
        XCTAssertEqual(
            VoiceEvent.decode(#"{"t":"speech","line":{"t":"play","id":"a","pcm":"AAAA","rate":16000,"volume":0.5}}"#),
            .speech(.play(id: "a", pcm: "AAAA", rate: 16_000, volume: 0.5)))
        XCTAssertEqual(VoiceEvent.decode(#"{"t":"speechClosed"}"#), .speechClosed)

        // The phone link's lines are not voice events, and voice events are not its lines.
        XCTAssertNil(VoiceEvent.decode(#"{"t":"closed"}"#))
        XCTAssertNil(VoiceEvent.decode(#"{"t":"stop"}"#))
        XCTAssertNil(VoiceEvent.decode(#"{"t":"speech","line":{"t":"future"}}"#))
        XCTAssertNil(VoiceEvent.decode("not json"))
        XCTAssertNil(Wire.decode(#"{"t":"speech","line":{"t":"stop"}}"#))
        XCTAssertNil(Wire.decode(#"{"t":"speechClosed"}"#))
    }

    func testBase64RoundTrip() {
        // Little-endian: 1 is 01 00, -2 is FE FF.
        XCTAssertEqual(pcmBase64([1, -2]), "AQD+/w==")
        XCTAssertEqual(samples(fromBase64: "AQD+/w=="), [1, -2])

        let all: [Int16] = [0, 1, -1, 255, 256, -256, 12_345, -12_345, Int16.max, Int16.min]
        XCTAssertEqual(samples(fromBase64: pcmBase64(all)), all)
        XCTAssertEqual(pcmBase64([]), "")
        XCTAssertEqual(samples(fromBase64: ""), [])

        XCTAssertNil(samples(fromBase64: "AA==")) // one byte: half a sample
        XCTAssertNil(samples(fromBase64: "not base64!"))
    }

    func testChunkerMakes1600SampleChunksFrom48k() {
        // A ramp over one second, so each output sample says which input sample it came from.
        let second = (0..<48_000).map { Float($0) / 48_000 }
        var chunker = Chunker(inputRate: 48_000)
        let chunks = chunker.push(second)

        XCTAssertEqual(chunks.count, 10)
        XCTAssertTrue(chunks.allSatisfy { $0.count == 1_600 })
        guard chunks.count == 10, chunks.allSatisfy({ $0.count == 1_600 }) else { return }
        XCTAssertEqual(chunks[0][0], 0)
        XCTAssertEqual(chunks[0][1_000], 2_048) // input 3000: 0.0625 of full scale
        XCTAssertEqual(chunks[1][0], 3_277) // input 4800: 0.1 of full scale

        // Louder than full scale clips instead of trapping.
        var loud = Chunker(inputRate: 16_000)
        let clipped = loud.push([Float](repeating: 2, count: 800) + [Float](repeating: -2, count: 800))
        XCTAssertEqual(clipped.count, 1)
        XCTAssertEqual(clipped.first?.first, 32_767)
        XCTAssertEqual(clipped.first?.last, -32_767)
    }

    func testChunkerKeepsRemainder() {
        var chunker = Chunker(inputRate: 48_000)
        // 150 ms: one chunk, and 800 output samples held back.
        let first = chunker.push([Float](repeating: 0.5, count: 7_200))
        XCTAssertEqual(first.count, 1)
        // 50 ms more completes the second chunk: the held half, then the new half.
        let second = chunker.push([Float](repeating: 0, count: 2_400))
        XCTAssertEqual(second.count, 1)
        XCTAssertEqual(
            second.first,
            [Int16](repeating: 16_384, count: 800) + [Int16](repeating: 0, count: 800))

        // Pieces that do not divide evenly give the same sound as one push.
        let ramp = (0..<14_400).map { Float($0) / 14_400 }
        var whole = Chunker(inputRate: 48_000)
        var pieces = Chunker(inputRate: 48_000)
        let expected = whole.push(ramp)
        var got: [[Int16]] = []
        for start in stride(from: 0, to: ramp.count, by: 1_001) {
            got += pieces.push(Array(ramp[start..<min(start + 1_001, ramp.count)]))
        }
        XCTAssertEqual(expected.count, 3)
        XCTAssertEqual(got, expected)

        // A slower microphone is stretched: 800 samples at 8 kHz fall one short of a chunk
        // (nothing yet to draw the last in-between sample from), and one more completes it.
        var slow = Chunker(inputRate: 8_000)
        XCTAssertEqual(slow.push([Float](repeating: 0.5, count: 800)), [])
        XCTAssertEqual(slow.push([0.5]), [[Int16](repeating: 16_384, count: 1_600)])
    }
}
