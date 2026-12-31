import XCTest
@testable import ZverCore

final class MenuChoicesTests: XCTestCase {
    private let text = "# Chosen\nhdr = 1\nsky_light = 1.5\nlater_row = 7\nframe_generation=0\n"

    func testWhatWasChosenIsNamedAndTakenOut() {
        let c = MenuChoices(text: text)
        XCTAssertEqual(c.chosen, ["main.framegen", "menu.row.hdr", "menu.row.sky"])
        XCTAssertEqual(c.without(["hdr"]).text, "# Chosen\nsky_light = 1.5\nlater_row = 7\nframe_generation=0\n")
        // What a newer game may have written stays.
        XCTAssertEqual(c.without().text, "# Chosen\nlater_row = 7\n")
        XCTAssertEqual(MenuChoices(text: "").chosen, [])
        XCTAssertEqual(MenuChoices(text: "# hdr = 1\n").chosen, [])
    }

    /// Only this one file of the folder is touched, and none is made.
    func testTheFile() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("zverdvd-menu-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder.appendingPathComponent("639AA8DD/saves"), withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        MenuChoices.forget(in: folder.path)
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: folder.path), ["639AA8DD"])
        try text.write(to: folder.appendingPathComponent(MenuChoices.file), atomically: true, encoding: .utf8)
        MenuChoices.forget(["hdr", "frame_generation"], in: folder.path)
        XCTAssertEqual(MenuChoices.load(folder.path)?.chosen, ["menu.row.sky"])
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: folder.path).sorted(), ["639AA8DD", MenuChoices.file])
    }

    /// The rows here are the game's, in its order, and each has its words.
    func testTheRowsAreTheGames() throws {
        let launcher = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let root = launcher.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let table = try String(contentsOf: root.appendingPathComponent("crates/victory-hle/src/settings/options.rs"), encoding: .utf8)
        let keys = table.matches(of: #/(?m)^        key: "([a-z_]+)"|^    effect\("([a-z_]+)"/#).map { String($0.1 ?? $0.2 ?? "") }
        XCTAssertEqual(MenuChoices.names.map(\.key), keys)
        let strings = try String(contentsOf: launcher.appendingPathComponent("Localizable.xcstrings"), encoding: .utf8)
        for name in MenuChoices.names { XCTAssertTrue(strings.contains("\"\(name.string)\""), name.string) }
    }

    func testWhatTheMenuIsTold() {
        let told = MenuChoices.told(flags: ["VICTORY_HDR": "0", "VICTORY_AMBIENT_OPEN": "3"], lang: .ru, mode: "Ultra")
        XCTAssertEqual(told.map(\.0), ["VICTORY_GIVEN", "VICTORY_LANG", "VICTORY_MODE_NAME"])
        XCTAssertEqual(told.map(\.1), ["VICTORY_AMBIENT_OPEN VICTORY_HDR", "ru", "Ultra"])
    }
}
