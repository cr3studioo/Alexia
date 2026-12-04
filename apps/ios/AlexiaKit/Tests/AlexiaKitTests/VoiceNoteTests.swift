import XCTest
@testable import AlexiaKit

final class VoiceNoteTests: XCTestCase {
    func testNameAndMime() {
        // 2024-03-05 07:08:09 UTC
        let at = Date(timeIntervalSince1970: 1_709_622_489)
        let note = VoiceNote.make(wav: Data([1, 2, 3]), at: at)
        XCTAssertEqual(note?.name, "voice-20240305-070809.wav")
        XCTAssertEqual(note?.mime, "audio/wav")
        XCTAssertEqual(note?.data, Data([1, 2, 3]))
    }

    func testEmptyIsNil() {
        XCTAssertNil(VoiceNote.make(wav: Data(), at: Date()))
    }

    func testOverLimitIsNil() {
        XCTAssertNotNil(VoiceNote.make(wav: Data(count: Wire.sayBytesMax), at: Date()))
        XCTAssertNil(VoiceNote.make(wav: Data(count: Wire.sayBytesMax + 1), at: Date()))
    }

    func testTapIsTooShort() {
        XCTAssertTrue(VoiceNote.tooShort(seconds: 0.2))
        XCTAssertFalse(VoiceNote.tooShort(seconds: 0.5))
        XCTAssertFalse(VoiceNote.tooShort(seconds: 3))
    }
}
