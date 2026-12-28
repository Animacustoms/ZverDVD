import XCTest
@testable import ZverCore

final class ProgramsTests: XCTestCase {
    func testWhatItSaidAndHowItEnded() {
        let said = Programs.run("/bin/sh", ["-c", "echo one; echo two >&2; exit 3"])
        XCTAssertEqual(said?.status, 3)
        XCTAssertEqual(said?.output, "one\n")
        XCTAssertNil(Programs.run("/no/such/program", []))
    }

    /// Nothing else runs on this thread meanwhile (`waitUntilExit` would let it).
    func testTheRunLoopStands() {
        var turned = false
        RunLoop.main.perform { turned = true }
        XCTAssertEqual(Programs.run("/bin/sleep", ["0.2"])?.status, 0)
        XCTAssertFalse(turned)
    }

    func testOneThatDoesNotEnd() {
        let began = Date()
        XCTAssertNil(Programs.run("/bin/sleep", ["30"], limit: 0.3))
        XCTAssertLessThan(Date().timeIntervalSince(began), 5)
    }
}
