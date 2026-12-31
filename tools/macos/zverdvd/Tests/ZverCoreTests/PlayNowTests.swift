import XCTest
@testable import ZverCore

/// "Balanced": what it gives the game, and what it leaves alone.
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
        (s.playHDR, s.playFrameGen) = (true, true)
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

    /// Generated frames turned on in this mode bring the one switch that turns them on, and nothing else: the lines beside it
    /// are passed either way, for the menu over the game. Off until then. Here and on a small Mac.
    func testGeneratedFramesCanBeTurnedOn() throws {
        let values = try XCTUnwrap(PlayNow.load(root: root, bundled: nil))
        for small in [false, true] {
            let list = try XCTUnwrap(PlayNow.set(small: small, list: values))
            let given = { (s: Settings) in Dictionary(uniqueKeysWithValues: PlayNow.environment(s, list: list, prefix: "/p", hdrScreen: true)) }
            var s = Settings()
            let off = given(s)
            XCTAssertNil(off[PlayNow.frameSwitch])
            XCTAssertFalse(off.keys.contains { $0.contains("HDR") })
            // (Off, a run is what it was before those lines were passed, and those lines.)
            let beside = PlayNow.frameGeneration(values).filter { $0.key != PlayNow.frameSwitch }
            XCTAssertEqual(off.filter { $0.key.hasPrefix("VICTORY_FRAMEGEN") }, beside)
            XCTAssertGreaterThan(beside.count, 3)
            // (What is chosen for the other modes is nothing to it, either way.)
            s.frameGen = true
            XCTAssertEqual(given(s), off)
            s.playFrameGen = true
            let on = given(s)
            XCTAssertEqual(on["VICTORY_FRAMEGEN"], "mvfg")
            XCTAssertEqual(on.filter { $0.key != PlayNow.frameSwitch }, off)
            XCTAssertEqual(on.filter { $0.key.hasPrefix("VICTORY_FRAMEGEN") }, PlayNow.frameGeneration(values))
        }
    }

    /// The sizes and the far trees go together: the interface at the output's size, the trees by the two widths.
    func testTheOutputsThreeLinesAgree() throws {
        let values = try XCTUnwrap(PlayNow.load(root: root, bundled: nil))
        let (drawn, shown) = (try XCTUnwrap(values["VICTORY_FFX_SCALE"]), try XCTUnwrap(values["VICTORY_OUTPUT"]))
        XCTAssertEqual(values["VICTORY_UI_SIZE"], shown)
        XCTAssertTrue(PlayNow.takes(drawn, of: shown))
        let widths = try [drawn, shown].map { Double(try XCTUnwrap(PlayNow.size($0)).0) }
        let trees = try XCTUnwrap(values["VICTORY_FAR_TREES"].flatMap(Double.init))
        if trees != 0 { XCTAssertEqual(trees, log2(widths[0] / widths[1]), accuracy: 0.01) }
        XCTAssertEqual(shown, PlayNow.outputs.first)
    }

    /// The other output of the mode changes three lines and no more, and is a size the game takes the drawn one for; a small Mac
    /// has its one size, and a word that is none of the two is as if nothing were chosen.
    func testTheOtherOutput() throws {
        let values = try XCTUnwrap(PlayNow.load(root: root, bundled: nil))
        // Far trees left at the title's own (0) stay so; with a number they go by the two sizes.
        for (trees, then) in [("0", "0"), ("-0.78", "-0.57")] {
            let list = values.merging(["VICTORY_FAR_TREES": trees]) { $1 }
            let other = try XCTUnwrap(PlayNow.set(small: false, list: list, output: "1664x936"))
            XCTAssertEqual(other, list.merging(["VICTORY_OUTPUT": "1664x936", "VICTORY_UI_SIZE": "1664x936", "VICTORY_FAR_TREES": then]) { $1 })
        }
        XCTAssertEqual(PlayNow.outputs.map { PlayNow.takes(values["VICTORY_FFX_SCALE"] ?? "", of: $0) }, [true, true])
        for none in ["", "1920x1080", "1280x720", "x"] { XCTAssertEqual(PlayNow.set(small: false, list: values, output: none), values, none) }
        XCTAssertEqual(PlayNow.set(small: true, list: values, output: "1920x1080"), PlayNow.set(small: true, list: values))
        XCTAssertNil(PlayNow.set(small: false, list: nil, output: "1664x936"))
    }

    /// HDR is off unless turned on, and not asked of a screen without it, whatever the list says.
    func testHDRIsASwitchOfItsOwn() {
        var s = Settings()
        XCTAssertNil(given(s)["VICTORY_HDR"])
        let named = PlayNow.environment(s, list: ["VICTORY_OUTPUT": "1x1", "VICTORY_HDR": "1"], prefix: "/p", hdrScreen: true)
        XCTAssertFalse(named.contains { $0.0 == "VICTORY_HDR" })
        s.playHDR = true
        XCTAssertEqual(given(s)["VICTORY_HDR"], "1")
        XCTAssertNil(given(s, hdrScreen: false)["VICTORY_HDR"])
    }

    /// "Recommended" and "Balanced" of 0.6.0 are one mode now. Who had the second keeps the generated frames and the HDR chosen there;
    /// who had the first has both off, whatever its file says, for there they were on by themselves. "Quality" and "Speed" stay.
    func testTheTwoModesThatBecameOne() throws {
        let read = { (more: String) in
            try JSONDecoder().decode(Settings.self, from: Data(#"{"settingsVersion": 5, "flags": {"VICTORY_X": "1"}, \#(more)}"#.utf8))
        }
        for on in [true, false] {
            let balanced = try read(#""playNow": false, "profile": "zverdvd_eco", "speed": false, "modeByHand": true, "output": "1920x1080", "hdr": \#(on), "frameGen": \#(on), "playHDR": true, "playFrameGen": true"#)
            XCTAssertTrue(balanced.playNow && !balanced.modeByHand)
            XCTAssertEqual([balanced.playHDR, balanced.playFrameGen], [on, on])
            XCTAssertEqual([balanced.profile, balanced.output], ["zverdvd", ""])
            XCTAssertEqual(balanced.flags, ["VICTORY_X": "1"], "kept for the other modes")
            let recommended = try read(#""playNow": true, "playHDR": \#(on), "playFrameGen": \#(on)"#)
            XCTAssertTrue(recommended.playNow)
            XCTAssertFalse(recommended.playHDR || recommended.playFrameGen)
        }
        let speed = try read(#""playNow": false, "profile": "zverdvd_eco", "speed": true, "output": "1280x720", "frameGen": true"#)
        XCTAssertTrue(!speed.playNow && speed.speed && speed.frameGen)
        XCTAssertEqual([speed.profile, speed.output], ["zverdvd_eco", "1280x720"])
        let quality = try read(#""playNow": false, "profile": "zverdvd", "output": "2560x1440", "hdr": true"#)
        XCTAssertTrue(!quality.playNow && !quality.ultra && quality.hdr)
        XCTAssertEqual(quality.output, "2560x1440")
        // Chosen since: kept.
        var s = Settings()
        (s.playHDR, s.playFrameGen, s.playOutput) = (true, true, "1664x936")
        XCTAssertEqual(try JSONDecoder().decode(Settings.self, from: JSONEncoder().encode(s)), s)
    }

    /// Settings of 0.4 open in this mode, with what they had in its place. Its Pro was one mode with a size to choose: with 720p it
    /// is "Speed" now, with another "Balanced", which is the first mode (`testTheTwoModesThatBecameOne`), at the mode's own sizes; what was set in Max stays, and so does anything set since.
    func testSettingsOfTheVersionBefore() throws {
        let old = #"{"settingsVersion": 4, "profile": "zverdvd_eco", "flags": {"VICTORY_X": "1"}, "output": "1280x720", "advancedOpen": true}"#
        let s = try JSONDecoder().decode(Settings.self, from: Data(old.utf8))
        XCTAssertTrue(s.playNow)
        XCTAssertFalse(s.playHDR || s.playFrameGen || s.frameGen || s.music || s.hdr)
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
            XCTAssertEqual([balanced.profile, balanced.output, balanced.uiSize, balanced.renderSize], ["zverdvd", "", "", ""], size)
        }
        for size in ["1280x720", "2560x1440"] {
            let max = try read("zverdvd", size, 4), now = try read("zverdvd_eco", size, 5)
            // ("Quality", whichever version it was chosen in: "Ultra" is chosen anew.)
            XCTAssertFalse(max.speed || now.speed || max.ultra || now.ultra)
            XCTAssertEqual([max.output, max.uiSize, now.output, now.uiSize], [size, size, "", ""])
            // (The size drawn had no effect before.)
            XCTAssertEqual([max.renderSize, now.renderSize], ["", ""])
        }
    }

    /// The switch for generated frames in the other modes sets the list's lines; one set by hand wins.
    func testFrameGenerationInTheOtherModes() {
        var s = Settings()
        let build = { (s: Settings) in
            Dictionary(uniqueKeysWithValues: EnvBuilder.build(s, prefix: "/p", numeric: [], renderSizeOK: false, frameGeneration: PlayNow.frameGeneration(self.list)))
        }
        XCTAssertEqual(build(s).filter { $0.key.hasPrefix("VICTORY_FRAMEGEN") }, ["VICTORY_FRAMEGEN_PACE": "1"])
        s.frameGen = true
        XCTAssertEqual(build(s).filter { $0.key.hasPrefix("VICTORY_FRAMEGEN") }, ["VICTORY_FRAMEGEN": "mvfg", "VICTORY_FRAMEGEN_PACE": "1"])
        s.flags = ["VICTORY_FRAMEGEN_PACE": "0"]
        XCTAssertEqual(build(s)["VICTORY_FRAMEGEN_PACE"], "0")
    }

    /// By the Mac's memory: 24 GB and less have zverdvd_eco under the mode, more have zverdvd; so has a checkout without
    /// zverdvd_eco, and a Mac that does not say.
    func testTheMacsMemoryDecides() {
        let gib: UInt64 = 1_073_741_824
        for (memory, small) in [(8, true), (16, true), (18, true), (24, true), (32, false), (36, false), (64, false), (0, false)] as [(UInt64, Bool)] {
            XCTAssertEqual(PlayNow.isSmall(memory: memory * gib, hasEco: true), small, "\(memory) GB")
            XCTAssertFalse(PlayNow.isSmall(memory: memory * gib, hasEco: false), "\(memory) GB")
        }
        XCTAssertFalse(PlayNow.isSmall(memory: 24 * gib + 1, hasEco: true))
    }

    /// What such a Mac is given over zverdvd_eco: three sizes, the list's generated frames, pad and way to the screen, HDR; no more.
    func testTheSmallMacsSet() throws {
        let values = try XCTUnwrap(PlayNow.load(root: root, bundled: nil))
        let set = try XCTUnwrap(PlayNow.set(small: true, list: values))
        var expected = ["VICTORY_OUTPUT": "1664x936", "VICTORY_UI_SIZE": "1664x936", "VICTORY_FFX_SCALE": "1024x576", "VICTORY_DUALSENSE": "1",
                        "VICTORY_DS_TRIGGERS": "1", "VICTORY_DS_RUMBLE": "1", "VICTORY_DS_HAPTICS": "1", "VICTORY_PRESENT_SCALE": "screen",
                        "VICTORY_PRESENT_FIT": "1"]
        for (k, v) in values where k.hasPrefix("VICTORY_FRAMEGEN") { expected[k] = v }
        XCTAssertNotNil(expected["VICTORY_FRAMEGEN"])
        XCTAssertEqual(set, expected)
        var s = Settings()
        (s.flags, s.output, s.console) = (["VICTORY_LOD_SCALE": "0.1"], "1280x720", "series-x")
        (s.playHDR, s.playFrameGen) = (true, true)
        let given = PlayNow.environment(s, list: set, prefix: "/p", hdrScreen: true).filter { $0.0 != "VICTORY_METAL_CACHE" }
        XCTAssertEqual(Dictionary(uniqueKeysWithValues: given), expected.merging(["VICTORY_HDR": "1"]) { $1 })
        XCTAssertEqual(PlayNow.set(small: false, list: values), values)
        for small in [false, true] { XCTAssertNil(PlayNow.set(small: small, list: nil)) }
    }

    func testSizesAndTheSerial() {
        XCTAssertEqual(PlayNow.render(output: "1664x936", scale: "1280x720"), "1280x720")
        XCTAssertEqual(PlayNow.render(output: "1920x1080", scale: nil), "1280x720")
        XCTAssertEqual(PlayNow.render(output: "1920x1080", scale: "0.533334"), "1024x576")
        XCTAssertNil(PlayNow.render(output: "?", scale: nil))
        // The game takes half of the output or more, of its shape; at another size it draws at its own 2/3.
        for (drawn, shown, taken) in [("1152x648", "1664x936", true), ("1120x630", "1664x936", true), ("1120x630", "1920x1080", true), ("1120x624", "1664x936", false), ("1024x576", "1664x936", true), ("896x504", "1664x936", true), ("832x468", "1664x936", true),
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
        XCTAssertEqual(PlayNow.serial(.play, output: "1664x936", frameGeneration: true, hdr: true), "ZV06-BALA-0936-FGEN-HDR1")
        XCTAssertEqual(PlayNow.serial(.ultra, output: "1920x1080", frameGeneration: false, hdr: false), "ZV06-ULTR-1080-NOFG-HDR0")
        XCTAssertEqual(PlayNow.serial(.max, output: "1920x1080", frameGeneration: false, hdr: false), "ZV06-QUAL-1080-NOFG-HDR0")
        XCTAssertEqual(PlayNow.serial(.play, output: "?", frameGeneration: false, hdr: false), "ZV06-BALA-AUTO-NOFG-HDR0")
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
