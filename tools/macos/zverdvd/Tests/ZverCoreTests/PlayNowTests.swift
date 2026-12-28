import XCTest
@testable import ZverCore

/// "Recommended": what it gives the game, and what it leaves alone.
final class PlayNowTests: XCTestCase {
    private let launcher = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    private var root: String { launcher.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().path }
    private let list = ["VICTORY_OUTPUT": "1664x936", "VICTORY_UI_SIZE": "1664x936", "VICTORY_FFX_SCALE": "1280x720", "VICTORY_FRAMEGEN": "mvfg",
                        "VICTORY_FRAMEGEN_PACE": "1", "VICTORY_NO_DEPTH_WRITE": ""]

    private func given(_ s: Settings, hdrScreen: Bool = true) -> [String: String] {
        Dictionary(uniqueKeysWithValues: PlayNow.environment(s, list: list, prefix: "/p", hdrScreen: hdrScreen))
    }

    /// The repository's list: found, whole, without an instrument, a folder, HDR or a name twice.
    func testTheRepositorysList() throws {
        let values = try XCTUnwrap(PlayNow.load(root: root, bundled: nil))
        let lines = try XCTUnwrap(ScriptProfile.load(from: URL(fileURLWithPath: root).appendingPathComponent(PlayNow.listPath))).settings
        XCTAssertEqual(lines.count, values.count, "a switch twice")
        XCTAssertEqual(PlayNow.instruments.intersection(values.keys), [])
        for name in ["VICTORY_HDR", "VICTORY_DATA_DIR", "VICTORY_CACHE_DIR", "VICTORY_METAL_CACHE", "VICTORY_MSC_LIB"] { XCTAssertNil(values[name], name) }
        XCTAssertEqual(values["VICTORY_OUTPUT"], values["VICTORY_UI_SIZE"])
        XCTAssertFalse(PlayNow.frameGeneration(values).isEmpty)
        let script = try String(contentsOf: launcher.appendingPathComponent("compare-play-now.sh"), encoding: .utf8)
        let named = try XCTUnwrap(script.firstMatch(of: #/instruments='([A-Z0-9_|]+)'/#)).1.split(separator: "|").map(String.init)
        XCTAssertEqual(Set(named), PlayNow.instruments, "compare-play-now.sh leaves out others")
    }

    /// The checkout's list goes before the app's copy; one that names no size is none.
    func testWhereTheListIsFrom() throws {
        let base = FileManager.default.temporaryDirectory.appendingPathComponent("play-now-\(UUID().uuidString)")
        let own = base.appendingPathComponent(PlayNow.listPath), copy = base.appendingPathComponent("copy.txt")
        try FileManager.default.createDirectory(at: own.deletingLastPathComponent(), withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: base) }
        XCTAssertNil(PlayNow.load(root: base.path, bundled: copy))
        try "VICTORY_OUTPUT=1x1\n".write(to: copy, atomically: true, encoding: .utf8)
        XCTAssertEqual(PlayNow.load(root: base.path, bundled: copy)?["VICTORY_OUTPUT"], "1x1")
        try "# nothing\n".write(to: own, atomically: true, encoding: .utf8)
        XCTAssertEqual(PlayNow.load(root: base.path, bundled: copy)?["VICTORY_OUTPUT"], "1x1")
        try "VICTORY_OUTPUT=2x2\n".write(to: own, atomically: true, encoding: .utf8)
        XCTAssertEqual(PlayNow.load(root: base.path, bundled: copy)?["VICTORY_OUTPUT"], "2x2")
    }

    /// Nothing the person set under another mode reaches the game in this one, but the folders; and none of it is changed.
    func testOnlyTheFoldersOfWhatIsSetArePassed() throws {
        var s = Settings()
        let plain = given(s)
        XCTAssertEqual(plain.filter { $0.key != "VICTORY_METAL_CACHE" }, list.merging(["VICTORY_HDR": "1"]) { $1 })
        s.flags = ["VICTORY_LOD_SCALE": "0.1", "VICTORY_FRAMEGEN": "0", "VICTORY_HDR": "0"]
        (s.output, s.uiSize, s.renderSize, s.mipDrop) = ("3840x2160", "3840x2160", "1920x1080", "3")
        (s.console, s.timeStep, s.dualSense, s.frameGen, s.hdr) = ("series-x", "0.1", true, false, false)
        XCTAssertEqual(given(s), plain)
        (s.dataDir, s.winePrefix, s.metalCacheDir) = ("/d", "/w", "/m")
        let folders = given(s)
        XCTAssertEqual(folders["VICTORY_DATA_DIR"], "Z:\\d")
        XCTAssertEqual(folders["WINEPREFIX"], "/w")
        XCTAssertEqual(folders["VICTORY_METAL_CACHE"], "/m")
        XCTAssertEqual(folders.count, plain.count + 2)
        // Saved and read again: all of it is there for the way back.
        XCTAssertEqual(try JSONDecoder().decode(Settings.self, from: JSONEncoder().encode(s)), s)
    }

    /// Generated frames turned off in this mode take with them every line that is for them, and no other: the rest of the list as
    /// it is in the repository reaches the game the same, here and on a small Mac.
    func testGeneratedFramesCanBeTurnedOff() throws {
        let values = try XCTUnwrap(PlayNow.load(root: root, bundled: nil))
        for base in [PlayMode.max, .pro] {
            let list = try XCTUnwrap(PlayNow.set(base: base, list: values))
            let given = { (s: Settings) in Dictionary(uniqueKeysWithValues: PlayNow.environment(s, list: list, prefix: "/p", hdrScreen: true)) }
            var s = Settings()
            let on = given(s)
            XCTAssertEqual(on["VICTORY_FRAMEGEN"], "mvfg")
            // (What is chosen for the other modes is nothing to it, either way.)
            s.frameGen = true
            XCTAssertEqual(given(s), on)
            s.playFrameGen = false
            let off = given(s)
            XCTAssertFalse(off.keys.contains { $0.contains("FRAMEGEN") })
            XCTAssertEqual(off, on.filter { !$0.key.hasPrefix("VICTORY_FRAMEGEN") })
            XCTAssertEqual(off["VICTORY_HDR"], "1")
        }
        // Settings from before there was the choice, with the other modes' turned off: on.
        let old = try JSONDecoder().decode(Settings.self, from: Data(#"{"settingsVersion": 5, "frameGen": false}"#.utf8))
        XCTAssertTrue(old.playFrameGen)
    }

    /// HDR is on unless turned off, and not asked of a screen without it, whatever the list says.
    func testHDRIsASwitchOfItsOwn() {
        var s = Settings()
        XCTAssertEqual(given(s)["VICTORY_HDR"], "1")
        XCTAssertNil(given(s, hdrScreen: false)["VICTORY_HDR"])
        s.playHDR = false
        XCTAssertNil(given(s)["VICTORY_HDR"])
        let named = PlayNow.environment(s, list: ["VICTORY_OUTPUT": "1x1", "VICTORY_HDR": "1"], prefix: "/p", hdrScreen: true)
        XCTAssertFalse(named.contains { $0.0 == "VICTORY_HDR" })
    }

    /// Settings of 0.4 open in this mode, with what they had in its place. Its Pro was one mode with a size to choose: with 720p it
    /// is "Speed" now, with another "Balanced", at the mode's own sizes; what was set in Max stays, and so does anything set since.
    func testSettingsOfTheVersionBefore() throws {
        let old = #"{"settingsVersion": 4, "profile": "zverdvd_eco", "flags": {"VICTORY_X": "1"}, "output": "1280x720", "advancedOpen": true}"#
        let s = try JSONDecoder().decode(Settings.self, from: Data(old.utf8))
        XCTAssertTrue(s.playNow && s.playHDR)
        XCTAssertFalse(s.frameGen || s.music || s.hdr)
        XCTAssertEqual(s.profile, ScriptProfile.ecoName)
        XCTAssertEqual(s.flags, ["VICTORY_X": "1"])
        XCTAssertTrue(s.speed)
        XCTAssertEqual([s.output, s.uiSize], ["", ""])
        let read = { (profile: String, size: String, version: Int) in
            try JSONDecoder().decode(Settings.self, from: Data(#"{"settingsVersion": \#(version), "profile": "\#(profile)", "output": "\#(size)", "uiSize": "\#(size)", "renderSize": "1024x576"}"#.utf8))
        }
        for size in ["1920x1080", "2560x1440", ""] {
            let balanced = try read("zverdvd_eco", size, 4)
            XCTAssertFalse(balanced.speed, size)
            XCTAssertEqual([balanced.profile, balanced.output, balanced.uiSize, balanced.renderSize], ["zverdvd_eco", "", "", ""], size)
        }
        for size in ["1280x720", "2560x1440"] {
            let max = try read("zverdvd", size, 4), now = try read("zverdvd_eco", size, 5)
            XCTAssertFalse(max.speed || now.speed)
            XCTAssertEqual([max.output, max.uiSize, now.output, now.uiSize], [size, size, size, size])
            // (The size drawn had no effect before.)
            XCTAssertEqual([max.renderSize, now.renderSize], ["", "1024x576"])
        }
    }

    /// The switch for generated frames in the other modes sets the list's lines; one set by hand wins.
    func testFrameGenerationInMaxAndPro() {
        var s = Settings()
        let build = { (s: Settings) in
            Dictionary(uniqueKeysWithValues: EnvBuilder.build(s, prefix: "/p", numeric: [], renderSizeOK: false, frameGeneration: PlayNow.frameGeneration(self.list)))
        }
        XCTAssertFalse(build(s).keys.contains { $0.hasPrefix("VICTORY_FRAMEGEN") })
        s.frameGen = true
        XCTAssertEqual(build(s).filter { $0.key.hasPrefix("VICTORY_FRAMEGEN") }, ["VICTORY_FRAMEGEN": "mvfg", "VICTORY_FRAMEGEN_PACE": "1"])
        s.flags = ["VICTORY_FRAMEGEN_PACE": "0"]
        XCTAssertEqual(build(s)["VICTORY_FRAMEGEN_PACE"], "0")
    }

    /// By the Mac's memory: 24 GB and less have zverdvd_eco under the mode, more have zverdvd; so has a checkout without
    /// zverdvd_eco, and a Mac that does not say.
    func testTheMacsMemoryDecides() {
        let gib: UInt64 = 1_073_741_824
        for (memory, base) in [(8, .pro), (16, .pro), (18, .pro), (24, .pro), (32, .max), (36, .max), (64, .max), (0, .max)] as [(UInt64, PlayMode)] {
            XCTAssertEqual(PlayNow.base(memory: memory * gib, hasEco: true), base, "\(memory) GB")
            XCTAssertEqual(PlayNow.base(memory: memory * gib, hasEco: false), .max, "\(memory) GB")
        }
        XCTAssertEqual(PlayNow.base(memory: 24 * gib + 1, hasEco: true), .max)
    }

    /// What such a Mac is given over zverdvd_eco: three sizes, the list's generated frames, pad and way to the screen, HDR; no more.
    func testTheSmallMacsSet() throws {
        let values = try XCTUnwrap(PlayNow.load(root: root, bundled: nil))
        let set = try XCTUnwrap(PlayNow.set(base: .pro, list: values))
        var expected = ["VICTORY_OUTPUT": "1664x936", "VICTORY_UI_SIZE": "1664x936", "VICTORY_FFX_SCALE": "1024x576", "VICTORY_DUALSENSE": "1",
                        "VICTORY_DS_TRIGGERS": "1", "VICTORY_DS_RUMBLE": "1", "VICTORY_DS_HAPTICS": "1", "VICTORY_PRESENT_SCALE": "screen",
                        "VICTORY_PRESENT_FIT": "1"]
        for (k, v) in values where k.hasPrefix("VICTORY_FRAMEGEN") { expected[k] = v }
        XCTAssertNotNil(expected["VICTORY_FRAMEGEN"])
        XCTAssertEqual(set, expected)
        var s = Settings()
        (s.flags, s.output, s.console) = (["VICTORY_LOD_SCALE": "0.1"], "1280x720", "series-x")
        let given = PlayNow.environment(s, list: set, prefix: "/p", hdrScreen: true).filter { $0.0 != "VICTORY_METAL_CACHE" }
        XCTAssertEqual(Dictionary(uniqueKeysWithValues: given), expected.merging(["VICTORY_HDR": "1"]) { $1 })
        XCTAssertEqual(PlayNow.set(base: .max, list: values), values)
        for base in [PlayMode.max, .pro] { XCTAssertNil(PlayNow.set(base: base, list: nil)) }
    }

    func testSizesAndTheSerial() {
        XCTAssertEqual(PlayNow.render(output: "1664x936", scale: "1280x720"), "1280x720")
        XCTAssertEqual(PlayNow.render(output: "1920x1080", scale: nil), "1280x720")
        XCTAssertEqual(PlayNow.render(output: "1920x1080", scale: "0.533334"), "1024x576")
        XCTAssertNil(PlayNow.render(output: "?", scale: nil))
        // The game takes half of the output or more, of its shape; at another size it draws at its own 2/3.
        for (drawn, shown, taken) in [("1152x648", "1664x936", true), ("1024x576", "1664x936", true), ("896x504", "1664x936", true), ("832x468", "1664x936", true),
                                      ("768x432", "1664x936", false), ("896x504", "1920x1080", false), ("1280x700", "1664x936", false), ("1920x1080", "1664x936", false), ("1280x720", "?", false)] {
            XCTAssertEqual(PlayNow.takes(drawn, of: shown), taken, "\(drawn) of \(shown)")
        }
        XCTAssertEqual(PlayNow.render(output: "1664x936", scale: "768x432"), "1109x624")
        // What there is to choose from.
        XCTAssertEqual(PlayNow.drawn(for: "1664x936"), ["896x504", "1024x576", "1152x648", "1280x720", "1408x792", "1536x864", "1664x936"])
        XCTAssertEqual(PlayNow.drawn(for: "1280x720"), ["640x360", "768x432", "896x504", "1024x576", "1152x648", "1280x720"])
        XCTAssertEqual(PlayNow.drawn(for: "1920x1080").first, "1024x576")
        XCTAssertEqual(PlayNow.drawn(for: "1920x1080").last, "1920x1080")
        XCTAssertEqual(PlayNow.drawn(for: "?"), [])
    }

    /// The size chosen for Render goes to the game under the name it takes beside MetalFX: over the mode's own, under one set
    /// by hand, and not at all where the game would refuse it.
    func testTheSizeDrawnReachesTheGame() {
        var s = Settings()
        s.renderSize = "1152x648"
        let env = { (s: Settings, fits: Bool) in
            Dictionary(uniqueKeysWithValues: EnvBuilder.build(s, prefix: "/p", numeric: [], renderSizeOK: fits, mode: ["VICTORY_FFX_SCALE": "896x504"]))
        }
        XCTAssertEqual(env(s, true)["VICTORY_FFX_SCALE"], "1152x648")
        XCTAssertEqual(env(s, false)["VICTORY_FFX_SCALE"], "896x504")
        XCTAssertNil(env(s, true)["VICTORY_RENDER_SIZE"])
        s.flags = ["VICTORY_FFX_SCALE": "0.6"]
        XCTAssertEqual(env(s, true)["VICTORY_FFX_SCALE"], "0.6")
        XCTAssertEqual(PlayNow.serial(.play, output: "1664x936", frameGeneration: true, hdr: true), "ZV06-RECO-0936-FGEN-HDR1")
        XCTAssertEqual(PlayNow.serial(.max, output: "1920x1080", frameGeneration: false, hdr: false), "ZV06-QUAL-1080-NOFG-HDR0")
        XCTAssertEqual(PlayNow.serial(.pro, output: "?", frameGeneration: false, hdr: false), "ZV06-BALA-AUTO-NOFG-HDR0")
        XCTAssertEqual(PlayNow.serial(.speed, output: "1664x936", frameGeneration: false, hdr: true), "ZV06-FAST-0936-NOFG-HDR1")
    }

    /// The window's version is the app's.
    func testTheVersionIsTheApps() throws {
        let script = try String(contentsOfFile: root + "/tools/macos/zverdvd/build.sh", encoding: .utf8)
        XCTAssertTrue(script.contains("<key>CFBundleShortVersionString</key><string>\(Release.version)</string>"))
        XCTAssertEqual(Release.short, "0.6")
    }

    /// The switch "Controls": the pad passes nothing, the mouse and keyboard one variable, in every mode the same; a value set
    /// by hand wins in the other modes, and the first knows nothing of it.
    func testControls() throws {
        var s = Settings()
        let max = { (s: Settings) in Dictionary(uniqueKeysWithValues: EnvBuilder.build(s, prefix: "/p", numeric: [], renderSizeOK: false)) }
        XCTAssertEqual(s.controls, .pad)
        XCTAssertNil(given(s)["VICTORY_MOUSE"])
        XCTAssertNil(max(s)["VICTORY_MOUSE"])
        XCTAssertEqual(Controls.allCases, [.pad, .keyboard])
        s.controls = .keyboard
        XCTAssertEqual(given(s)["VICTORY_MOUSE"], "full")
        XCTAssertEqual(max(s)["VICTORY_MOUSE"], "full")
        XCTAssertEqual(Controls(value: "full"), .keyboard)
        s.flags = ["VICTORY_MOUSE": "0"]
        XCTAssertEqual(max(s)["VICTORY_MOUSE"], "0")
        XCTAssertEqual(given(s)["VICTORY_MOUSE"], "full")
        XCTAssertEqual(Controls(value: "0"), .pad)
        XCTAssertNil(Controls(value: "1"))
        // The mouse alone, a choice of before: saved, it opens as the mouse and keyboard; by hand it is passed as it is.
        XCTAssertNil(Controls(value: "direct"))
        s.flags = ["VICTORY_MOUSE": "direct"]
        XCTAssertEqual(max(s)["VICTORY_MOUSE"], "direct")
        for (word, now) in [("mouse", Controls.keyboard), ("keyboard", .keyboard), ("pad", .pad)] {
            XCTAssertEqual(try JSONDecoder().decode(Settings.self, from: Data(#"{"settingsVersion": 4, "controls": "\#(word)"}"#.utf8)).controls, now, word)
        }
        XCTAssertEqual(try JSONDecoder().decode(Settings.self, from: JSONEncoder().encode(s)), s)
        XCTAssertEqual(try JSONDecoder().decode(Settings.self, from: Data(#"{"settingsVersion": 4, "controls": "wheel", "music": true}"#.utf8)).controls, .pad)
        for path in Controls.sources { XCTAssertTrue(FileManager.default.fileExists(atPath: root + "/" + path), path) }
    }

    /// `--settings <file>` names the settings of one start; without it, or with nothing after it, they are the usual ones.
    func testSettingsOfTheirOwn() {
        XCTAssertEqual(Settings.named(in: ["app", "--settings", "/a/b.json"])?.path, "/a/b.json")
        XCTAssertNil(Settings.named(in: ["app", "--settings"]))
        XCTAssertNil(Settings.named(in: ["app"]))
        XCTAssertTrue(Settings.fileURL.path.hasSuffix("/ZverDVD/settings.json"))
    }

    /// The tune: its length, no clipping, no hole and no jump where it goes round; the bars move with it.
    func testTheTune() {
        let s = Chiptune.samples()
        XCTAssertEqual(Double(s.count) / Chiptune.rate, 6.857, accuracy: 0.001)
        XCTAssertLessThan(s.map(abs).max() ?? 1, 0.9)
        XCTAssertGreaterThan(s.map(abs).max() ?? 0, 0.1)
        XCTAssertFalse(s.contains { !$0.isFinite })
        let bars = Chiptune.bars(s, at: 1000)
        XCTAssertEqual(bars.count, 32)
        XCTAssertTrue(bars.allSatisfy { (0...14).contains($0) } && bars.contains { $0 > 0 })
        XCTAssertEqual(Chiptune.bars(s, at: s.count - 1).count, 32, "past the end: from the beginning")
        XCTAssertEqual(Chiptune.bars([Float](repeating: 0, count: 256), at: 0), [Int](repeating: 0, count: 32))
    }
}
