import XCTest
import ZverCore
@testable import ZverDVD

/// What the main window says of the next run, ARM or x86, with a made-up checkout and a macOS of the test's own.
final class HowItRunsModelTests: XCTestCase {
    private var base = ""
    private var model: LauncherModel!

    override func setUpWithError() throws {
        base = (FileManager.default.temporaryDirectory.path as NSString).resolvingSymlinksInPath + "/zverdvd-runs-\(UUID().uuidString)"
        try put("tools/macos/forjavi-play.sh")
        try put("target/wine-cx/bin/wine")
        model = LauncherModel(snapshot: true)
        model.settings.repoRoot = base
        model.settings.winePrefix = ""
        model.settings.controls = .pad
        (model.macOS, model.outerExe) = (27, nil)
    }

    override func tearDown() {
        guard base.contains("/zverdvd-runs-") else { return }
        try? FileManager.default.removeItem(atPath: base)
    }

    private func put(_ path: String, _ text: String = "#!/bin/sh\n") throws {
        let file = base + "/" + path
        try FileManager.default.createDirectory(atPath: (file as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        try text.write(toFile: file, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file)
    }

    func testTheWindowSaysWhatIsPassed() throws {
        for playNow in [true, false] {
            model.settings.playNow = playNow
            XCTAssertEqual(model.runs, .init(kind: .rosetta, why: .built))
            model.macOS = 26
            XCTAssertEqual(model.runs, .init(kind: .rosetta))
            model.macOS = 27
        }
        // (The Wine alone is the middle of a building: what is played with stays.)
        try put("target/wine-arm64/bin/wine")
        XCTAssertEqual(model.runs, .init(kind: .rosetta, why: .built))
        try put("target/wineprefix-arm64/system.reg", "libcrossarchitecture.dll")
        for playNow in [true, false] {
            model.settings.playNow = playNow
            // (With the mouse as with a pad.)
            for controls in [Controls.keyboard, .pad] {
                model.settings.controls = controls
                XCTAssertEqual(model.runs, .init(kind: .arm))
            }
        }
        model.outerExe = "x86_64"
        XCTAssertEqual(model.runs, .init(kind: .translated, why: .exe))
        model.outerExe = nil
        model.settings.winePrefix = base + "/own-prefix"
        XCTAssertEqual(model.runs, .init(kind: .rosetta, why: .folder))
    }

    /// Back from a Wine folder chosen by hand: the saves that were played with stay in use, where they are.
    func testTheUsualWineFolderAgain() throws {
        try put("target/wine-arm64/bin/wine")
        try put("target/wineprefix-arm64/system.reg", "libcrossarchitecture.dll")
        let data = "own-prefix/drive_c/users/player/AppData/Local/victory/data"
        try put(data + "/1/saves/user/a")
        try put("target/wineprefix-arm64/drive_c/users/player/AppData/Local/victory/data/1/saves/user/b")
        model.settings.dataDir = ""
        model.settings.winePrefix = base + "/own-prefix"
        XCTAssertEqual(model.runs?.why, .folder)
        model.useOwnWineFolder()
        XCTAssertEqual(model.runs, .init(kind: .arm))
        XCTAssertEqual([model.settings.winePrefix, model.dataFolder], ["", base + "/" + data])
    }

    /// The same where nothing was saved yet: the game's settings and the menu's choices are in that folder too. Only where the usual
    /// folder alone has saves, or the other has nothing at all, is it the usual one.
    func testTheUsualWineFolderAgainWithoutSaves() throws {
        try put("target/wine-arm64/bin/wine")
        try put("target/wineprefix-arm64/system.reg", "libcrossarchitecture.dll")
        let data = "own-prefix/drive_c/users/player/AppData/Local/victory/data", usual = "target/wineprefix-arm64/drive_c/users/player/AppData/Local/victory/data"
        let back = {
            self.model.settings.dataDir = ""
            self.model.settings.winePrefix = self.base + "/own-prefix"
            self.model.useOwnWineFolder()
            return self.model.settings.dataDir
        }
        try put(data + "/.DS_Store")
        XCTAssertEqual(back(), "")
        try put(data + "/menu.ini", "VICTORY_X=1")
        XCTAssertEqual(back(), base + "/" + data)
        try put(usual + "/1/saves/user/b")
        XCTAssertEqual(back(), "")
        try put(data + "/1/saves/user/a")
        XCTAssertEqual(back(), base + "/" + data)
    }

    func testNothingIsSaidWithoutACheckout() {
        model.settings.repoRoot = ""
        XCTAssertNil(model.runs)
    }

    /// A Wine or a Wine folder named in the launcher's own environment does not reach the script; the launcher's own does.
    func testNoWineFromOutsideReachesTheRun() {
        let outside = ["FORJAVI_WINE": "arm64", "WINE": "/other/bin/wine", "FORJAVI_ARM64_PREFIX": "/other/arm", "WINEPREFIX": "/other/prefix",
                       "VICTORY_MOUSE": "full", "FORJAVI_EXE": "x86_64", "HOME": "/Users/player"]
        let run = LauncherModel.given([], prefix: "/shown", outside: outside)
        for name in ["FORJAVI_WINE", "WINE", "FORJAVI_ARM64_PREFIX", "VICTORY_MOUSE"] { XCTAssertNil(run[name], name) }
        // (FORJAVI_EXE goes on, and the window says so.)
        XCTAssertEqual([run["WINEPREFIX"], run["FORJAVI_EXE"], run["HOME"]], ["/shown", "x86_64", "/Users/player"])
        let engine = LauncherModel.given([("FORJAVI_WINE", "arm64"), ("FORJAVI_ARM64_PREFIX", "/engine")], prefix: "/engine", outside: outside)
        XCTAssertEqual([engine["FORJAVI_WINE"], engine["FORJAVI_ARM64_PREFIX"], engine["WINEPREFIX"]], ["arm64", "/engine", "/engine"])
        XCTAssertNil(engine["WINE"])
    }
}
