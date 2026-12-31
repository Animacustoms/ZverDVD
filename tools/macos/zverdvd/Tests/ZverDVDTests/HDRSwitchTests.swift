import AppKit
import SwiftUI
import XCTest
import ZverCore
@testable import ZverDVD

/// The HDR switch's side of the model, and the modes', with made-up screens and a made-up checkout.
final class HDRSwitchTests: XCTestCase {
    private var base = ""
    private var model: LauncherModel!
    private let (large, small) = (MacLevel(chip: "Apple M1 Max", gpuCores: 32, memory: 64 << 30), MacLevel(chip: "Apple M2", gpuCores: 10, memory: 16 << 30))
    private let xdr = HDRScreen(frame: CGRect(x: 0, y: 0, width: 1728, height: 1117), potential: 16)
    private let office = HDRScreen(frame: CGRect(x: 1728, y: 0, width: 1920, height: 1080), potential: 1)

    override func setUpWithError() throws {
        base = (FileManager.default.temporaryDirectory.path as NSString).resolvingSymlinksInPath + "/zverdvd-hdr-\(UUID().uuidString)"
        try FileManager.default.createDirectory(atPath: base + "/crates/victory-gpu/src", withIntermediateDirectories: true)
        try "".write(toFile: base + "/crates/victory-gpu/src/hdr.rs", atomically: true, encoding: .utf8)
        model = LauncherModel(snapshot: true)
        model.asMac = large
        model.settings.repoRoot = base
        model.settings.exePath = "/game.exe"
        model.settings.playNow = false
    }

    override func tearDown() {
        guard base.contains("/zverdvd-hdr-") else { return }
        try? FileManager.default.removeItem(atPath: base)
    }

    private func change(to screens: [HDRScreen]) {
        model.lookAtScreens = { screens }
        NotificationCenter.default.post(name: NSApplication.didChangeScreenParametersNotification, object: nil)
    }

    /// The profiles as they are in this checkout warn of nothing: what they need for a switch they set themselves.
    func testTheProfilesWarnOfNothing() throws {
        let model = LauncherModel(snapshot: true)
        model.asMac = large
        model.settings.repoRoot = (0..<6).reduce(URL(fileURLWithPath: #filePath)) { at, _ in at.deletingLastPathComponent() }.path
        model.reloadCatalog()
        _ = try XCTUnwrap(model.catalog)
        XCTAssertTrue(model.script != nil && model.hasEco)
        for mode in PlayMode.allCases {
            model.mode = mode
            XCTAssertEqual(model.mode, mode)
            XCTAssertEqual(model.warnings.map(\.message), [], mode.title)
        }
        model.set("VICTORY_HEAP_SYNC_CACHE", "1")
        XCTAssertFalse(model.warnings.isEmpty, "one taken away by hand is warned of")
    }

    /// As a Series X the game takes no size to draw at, but for 3840x2160: none is passed, and the output's own is shown.
    func testASeriesXDrawsAtTheOutputsSize() {
        model.mode = .ultra
        model.choose(output: "1920x1080")
        model.choose(render: "1280x720")
        XCTAssertFalse(model.drawsWhole)
        XCTAssertTrue(model.environment.contains { $0 == ("VICTORY_FFX_SCALE", "1280x720") })
        model.settings.console = "series-x"
        XCTAssertEqual([model.shownRender, model.shownOutput], ["1920x1080", "1920x1080"])
        XCTAssertFalse(model.environment.contains { $0 == ("VICTORY_FFX_SCALE", "1280x720") })
        model.settings.flags["VICTORY_FFX_SCALE_X"] = "1"
        XCTAssertEqual(model.shownRender, "1280x720")
        model.settings.flags = [:]
        model.choose(output: "3840x2160")
        model.choose(render: "2560x1440")
        XCTAssertFalse(model.drawsWhole)
        XCTAssertTrue(model.environment.contains { $0 == ("VICTORY_FFX_SCALE", "2560x1440") })
    }

    /// The game's own limit emptied by hand is the console's 30, written out: the game may have kept another in its file.
    func testAnEmptiedFrameLimitIsThirty() {
        func passed() -> [String] { model.environment.filter { $0.0 == "VICTORY_TITLE_SET" }.map(\.1) }
        model.settings.flags = [:]
        XCTAssertEqual(passed(), [], "the profile's own")
        model.settings.flags["VICTORY_TITLE_SET"] = " "
        XCTAssertEqual(passed(), ["frame_rate_limit=30"])
        model.settings.flags["VICTORY_TITLE_SET"] = "frame_rate_limit=40"
        XCTAssertEqual(passed(), ["frame_rate_limit=40"])
    }

    /// What the windows ask while they are drawn starts no program: waiting for one there once stopped the app for good.
    @MainActor
    func testDrawingStartsNoProgram() async {
        model.otherRun = { XCTFail("pgrep, while drawing"); return nil }
        _ = (model.checks, model.blockers, model.canPlay)
        model.otherRun = { XCTAssertFalse(Thread.isMainThread); return "12 34" }
        XCTAssertNil(model.others)
        await model.lookForOthers()
        XCTAssertEqual(model.others, "12 34")
    }

    /// A game's file that is not there is told of, and stops nothing; what was found beside one program is not told of another.
    @MainActor
    func testTheHintAboutTheGamesFilesStopsNothing() async throws {
        let game = base + "/game"
        try FileManager.default.createDirectory(atPath: game, withIntermediateDirectories: true)
        for file in ["game.exe", "big.rpf"] { FileManager.default.createFile(atPath: game + "/" + file, contents: Data()) }
        // (The checks after the first are made only where the launch script is.)
        try FileManager.default.createDirectory(atPath: (model.scriptPath as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: model.scriptPath, contents: Data())
        model.settings.exePath = game + "/game.exe"
        XCTAssertNil(model.filesHint, "not looked yet")
        let before = model.blockers.map(\.name)
        await model.lookAtGameFiles()
        XCTAssertEqual(model.gameFiles?.found?.cut, ["big.rpf"])
        XCTAssertNotNil(model.filesHint)
        XCTAssertEqual(model.checks.filter { $0.name == model.t("check.files") }.map(\.warning), [true])
        XCTAssertEqual(model.blockers.map(\.name), before)
        model.settings.exePath = "/no/such/folder/game.exe"
        XCTAssertNil(model.filesHint)
        await model.lookAtGameFiles()
        XCTAssertNil(model.filesHint)
    }

    /// A monitor connected or changed is seen at once; the choice outlives a screen without HDR.
    func testTheScreenDecidesAndTheChoiceStays() {
        change(to: [xdr])
        XCTAssertTrue(model.hdrScreen)
        XCTAssertFalse(model.hdr, "off until chosen")
        let plain = model.command
        XCTAssertFalse(plain.contains("VICTORY_HDR"))
        model.hdr = true
        XCTAssertEqual(model.command.replacingOccurrences(of: "VICTORY_HDR=1 ", with: ""), plain)
        XCTAssertNotEqual(model.command, plain)
        // The game now opens on the office screen, the first one.
        change(to: [office, xdr])
        XCTAssertFalse(model.hdrScreen)
        XCTAssertFalse(model.hdr)
        XCTAssertEqual(model.command, plain)
        model.hdr = false
        XCTAssertTrue(model.settings.hdr, "an inactive switch changes nothing")
        // And back; the second screen's kind does not matter.
        change(to: [xdr, office])
        XCTAssertTrue(model.hdr)
        XCTAssertTrue(model.command.contains("VICTORY_HDR=1 "))
        model.hdr = false
        XCTAssertFalse(model.settings.hdr)
        XCTAssertEqual(model.command, plain)
    }

    /// "Balanced": HDR and generated frames are off until chosen, each a choice of its own; the way back finds the others as
    /// they were.
    func testTheFirstModesOwnChoice() throws {
        try FileManager.default.createDirectory(atPath: base + "/tools/macos/zverdvd", withIntermediateDirectories: true)
        try "VICTORY_OUTPUT=1664x936\nVICTORY_FFX_SCALE=1280x720\nVICTORY_FRAMEGEN=mvfg\n".write(toFile: base + "/" + PlayNow.listPath, atomically: true, encoding: .utf8)
        model.reloadCatalog()
        change(to: [xdr])
        model.settings.flags = ["VICTORY_LOD_SCALE": "0.1"]
        model.frameGen = false
        let max = model.command
        model.mode = .play
        XCTAssertFalse(model.hdr || model.frameGen)
        XCTAssertEqual([model.shownRender, model.shownOutput, model.serial], ["1280x720", "1664x936", "ZV06-BALA-0936-NOFG-HDR0"])
        for name in ["VICTORY_HDR=", "VICTORY_FRAMEGEN=", "VICTORY_LOD_SCALE"] { XCTAssertFalse(model.command.contains(name), name) }
        XCTAssertEqual(model.benchmark.own, 0)
        model.hdr = true
        XCTAssertTrue(model.command.contains("VICTORY_HDR=1 "))
        model.frameGen = true
        XCTAssertTrue(model.frameGen && model.command.contains("VICTORY_FRAMEGEN=mvfg "))
        XCTAssertEqual(model.serial, "ZV06-BALA-0936-FGEN-HDR1")
        XCTAssertEqual([model.shownRender, model.shownOutput], ["1280x720", "1664x936"])
        XCTAssertEqual(model.benchmark.own, 2)
        // Kept over the next start and over a visit to another mode, where it says nothing.
        model.settings = try JSONDecoder().decode(ZverCore.Settings.self, from: JSONEncoder().encode(model.settings))
        model.mode = .max
        XCTAssertFalse(model.hdr || model.frameGen)
        model.mode = .play
        XCTAssertTrue(model.hdr && model.frameGen)
        model.frameGen = false
        XCTAssertFalse(model.frameGen || model.command.contains("VICTORY_FRAMEGEN="))
        XCTAssertEqual(model.serial, "ZV06-BALA-0936-NOFG-HDR1")
        model.mode = .max
        model.frameGen = true
        XCTAssertTrue(model.command.contains("VICTORY_FRAMEGEN=mvfg "))
        model.mode = .play
        XCTAssertFalse(model.frameGen)
        // A screen without HDR: off, not to be turned on, and the choice stays.
        change(to: [office])
        XCTAssertFalse(model.hdr || model.command.contains("VICTORY_HDR"))
        XCTAssertTrue(model.settings.playHDR)
        change(to: [xdr])
        XCTAssertTrue(model.hdr)
        model.mode = .max
        XCTAssertFalse(model.hdr)
        model.frameGen = false
        XCTAssertEqual(model.command, max)
    }

    /// The first mode on a Mac with 24 GB or less: the profile of "Speed", the sizes and generated frames that are run are the ones
    /// shown; what was chosen in Max (another size, another console) touches neither.
    func testTheFirstModeOnASmallMac() throws {
        try FileManager.default.createDirectory(atPath: base + "/tools/macos/zverdvd", withIntermediateDirectories: true)
        for (path, text) in [(ScriptProfile.listPath, "VICTORY_OUTPUT=1920x1080\n"), (ScriptProfile.ecoListPath, "VICTORY_FFX_SCALE=0.533334\n"), (PlayNow.speedPath, "VICTORY_FFX_SCALE=1024x576\n"),
                             (PlayNow.listPath, "VICTORY_OUTPUT=1664x936\nVICTORY_FFX_SCALE=1280x720\nVICTORY_FRAMEGEN=mvfg\n")] {
            try text.write(toFile: base + "/" + path, atomically: true, encoding: .utf8)
        }
        model.reloadCatalog()
        change(to: [xdr])
        (model.settings.output, model.settings.uiSize, model.settings.console) = ("1280x720", "1280x720", "series-x")
        model.mode = .play
        model.asMac = small
        XCTAssertEqual([model.shownRender, model.shownOutput, model.serial], ["1024x576", "1664x936", "ZV06-BALA-0936-NOFG-HDR0"])
        (model.hdr, model.frameGen) = (true, true)
        XCTAssertEqual(model.serial, "ZV06-BALA-0936-FGEN-HDR1")
        XCTAssertTrue(model.frameGen)
        XCTAssertEqual(model.profile, ScriptProfile.ecoName)
        for part in ["VICTORY_OUTPUT=1664x936 ", "VICTORY_UI_SIZE=1664x936 ", "VICTORY_FFX_SCALE=1024x576 ", "VICTORY_FRAMEGEN=mvfg ", "VICTORY_HDR=1 "] {
            XCTAssertTrue(model.command.contains(part), part)
        }
        XCTAssertFalse(model.command.contains("VICTORY_CONSOLE"))
        model.frameGen = false
        XCTAssertFalse(model.frameGen || model.command.contains("VICTORY_FRAMEGEN="))
        XCTAssertEqual([model.shownRender, model.serial], ["1024x576", "ZV06-BALA-0936-NOFG-HDR1"])
        model.frameGen = true
        // "Speed" goes by its own list, and as a Series S, though a Series X is chosen.
        model.chooseByHand(.speed)
        (model.settings.output, model.settings.uiSize) = ("", "")
        XCTAssertEqual([model.shownRender, model.shownOutput], ["1024x576", "1920x1080"])
        XCTAssertFalse(model.frameGen)
        model.mode = .play
        XCTAssertEqual(model.mode, .play)
        model.asMac = large
        XCTAssertEqual(model.shownRender, "1280x720")
    }

    /// A Series X chosen in "Ultra" is not one in "Speed", which draws its own size, in the run and in the performance test alike; back in
    /// "Ultra" it is one again.
    func testSpeedIsAlwaysASeriesS() throws {
        try FileManager.default.createDirectory(atPath: base + "/tools/macos/zverdvd", withIntermediateDirectories: true)
        for (path, text) in [(ScriptProfile.listPath, "VICTORY_OUTPUT=1920x1080\nVICTORY_UI_SIZE=1920x1080\nVICTORY_PRESENT_PLANE=1\n"), (ScriptProfile.ecoListPath, "VICTORY_OUTPUT=1664x936\nVICTORY_UI_SIZE=1664x936\n"),
                             (PlayNow.qualityPath, "VICTORY_LOD_SCALE=0.7\n"), (PlayNow.speedPath, "VICTORY_FFX_SCALE=896x504\n")] {
            try text.write(toFile: base + "/" + path, atomically: true, encoding: .utf8)
        }
        model.reloadCatalog()
        model.mode = .ultra
        model.settings.console = "series-x"
        let passed = { Dictionary(uniqueKeysWithValues: self.model.environment) }
        for mode in [PlayMode.ultra, .max] {
            model.mode = mode
            XCTAssertEqual([passed()["VICTORY_CONSOLE"], model.shownRender, model.shownOutput], ["series-x", "1920x1080", "1920x1080"], mode.title)
            XCTAssertTrue(model.command.contains("VICTORY_CONSOLE=series-x") && model.hasOwnSettings && model.benchmark.own == 1, mode.title)
            XCTAssertNil(model.scriptValues["VICTORY_PRESENT_PLANE"])
        }
        model.mode = .speed
        XCTAssertEqual([model.shownRender, model.shownOutput], ["896x504", "1664x936"])
        XCTAssertEqual(passed()["VICTORY_FFX_SCALE"], "896x504")
        XCTAssertNil(passed()["VICTORY_CONSOLE"])
        XCTAssertFalse(model.command.contains("VICTORY_CONSOLE") || model.hasOwnSettings)
        XCTAssertEqual(model.scriptValues["VICTORY_PRESENT_PLANE"], "1")
        // The test's game is given what Play gives, and its result is the mode's own.
        XCTAssertNil(Dictionary(uniqueKeysWithValues: Benchmark.environment(model.environment, data: "Z:\\copy"))["VICTORY_CONSOLE"])
        XCTAssertEqual(model.benchmark.own, 0)
        model.mode = .ultra
        XCTAssertEqual([model.settings.console, passed()["VICTORY_CONSOLE"], model.shownRender], ["series-x", "series-x", "1920x1080"])
    }

    /// "Quality" saved on a Mac that is not offered it becomes the first mode, and nothing else changes; it cannot be chosen there.
    func testMaxOnAWeakerMac() throws {
        try FileManager.default.createDirectory(atPath: base + "/tools/macos/zverdvd", withIntermediateDirectories: true)
        for path in [ScriptProfile.listPath, ScriptProfile.ecoListPath] { try "VICTORY_OUTPUT=1920x1080\n".write(toFile: base + "/" + path, atomically: true, encoding: .utf8) }
        try "VICTORY_LOD_SCALE=0.7\n".write(toFile: base + "/" + PlayNow.qualityPath, atomically: true, encoding: .utf8)
        try "VICTORY_FFX_SCALE=896x504\n".write(toFile: base + "/" + PlayNow.speedPath, atomically: true, encoding: .utf8)
        (model.settings.output, model.settings.flags, model.settings.console, model.settings.hdr) = ("1280x720", ["VICTORY_LOD_SCALE": "0.1"], "series-x", true)
        var before = model.settings
        model.asMac = large
        XCTAssertEqual(model.mode, .max)
        for mac in [small, MacLevel(chip: "Apple M1 Pro", gpuCores: 16, memory: 32 << 30), MacLevel(chip: "Apple M1 Max", gpuCores: 32, memory: 24 << 30)] {
            model.settings = before
            model.asMac = mac
            XCTAssertEqual(model.mode, .play)
            before.playNow = true
            XCTAssertEqual(model.settings, before)
            before.playNow = false
            model.mode = .max
            XCTAssertEqual(model.mode, .play)
            // A saved "Speed" stays: every Mac is offered it.
            (model.settings.playNow, model.settings.profile, model.settings.speed, model.settings.output, model.settings.flags, model.settings.console) = (false, ScriptProfile.ecoName, true, "", [:], "series-s")
            model.reloadCatalog()
            XCTAssertEqual(model.mode, .speed)
            XCTAssertFalse(model.hasOwnSettings)
        }
        // A checkout without the list of "Speed", or without zverdvd_eco, which would run as "Ultra".
        try FileManager.default.removeItem(atPath: base + "/" + PlayNow.speedPath)
        model.reloadCatalog()
        XCTAssertEqual(model.mode, .play)
        try "VICTORY_FFX_SCALE=896x504\n".write(toFile: base + "/" + PlayNow.speedPath, atomically: true, encoding: .utf8)
        model.settings.playNow = false
        model.reloadCatalog()
        XCTAssertEqual(model.mode, .speed)
        try FileManager.default.removeItem(atPath: base + "/" + ScriptProfile.ecoListPath)
        model.reloadCatalog()
        XCTAssertEqual(model.mode, .play)
    }

    /// Chosen in Advanced, "Quality" stays on any Mac, also after the next start; the main window says so and has a way back.
    func testChosenInAdvanced() throws {
        try FileManager.default.createDirectory(atPath: base + "/tools/macos/zverdvd", withIntermediateDirectories: true)
        for path in [ScriptProfile.listPath, ScriptProfile.ecoListPath] { try "VICTORY_OUTPUT=1920x1080\n".write(toFile: base + "/" + path, atomically: true, encoding: .utf8) }
        try "VICTORY_LOD_SCALE=0.7\n".write(toFile: base + "/" + PlayNow.qualityPath, atomically: true, encoding: .utf8)
        try "VICTORY_FFX_SCALE=896x504\n".write(toFile: base + "/" + PlayNow.speedPath, atomically: true, encoding: .utf8)
        (model.settings.output, model.settings.uiSize, model.settings.flags) = ("", "", [:])
        model.asMac = small
        XCTAssertFalse(model.hasOwnSettings)
        model.chooseByHand(.max)
        model.settings = try JSONDecoder().decode(ZverCore.Settings.self, from: JSONEncoder().encode(model.settings))
        model.reloadCatalog()
        XCTAssertEqual(model.mode, .max)
        XCTAssertTrue(model.hasOwnSettings)
        XCTAssertTrue(model.command.contains("forjavi-play.sh"))
        // Back, and what was set is kept for the next time in Advanced.
        model.settings.flags = ["VICTORY_LOD_SCALE": "0.1"]
        model.leaveOwnSettings()
        XCTAssertEqual(model.mode, .play)
        XCTAssertFalse(model.hasOwnSettings || model.settings.modeByHand)
        XCTAssertEqual(model.settings.flags, ["VICTORY_LOD_SCALE": "0.1"])
        // The main window of a base Mac has "Speed" beside the first mode; the rest is there for the choosing in Advanced.
        XCTAssertEqual(small.offer.modes, [.play, .speed])
        for mode in PlayMode.allCases where mode != .play {
            model.mode = mode
            XCTAssertEqual(model.mode, small.offer.modes.contains(mode) ? mode : .play)
            model.mode = .play
        }
        // Of a mode that is offered too: a switch from Advanced is said, the DualSense is not.
        model.asMac = MacLevel(chip: "Apple M1 Pro", gpuCores: 16, memory: 32 << 30)
        model.mode = .speed
        XCTAssertTrue(model.hasOwnSettings)
        (model.settings.flags, model.settings.dualSense) = ([:], true)
        XCTAssertFalse(model.hasOwnSettings)
        // Generated frames are in the main window in every mode, on a base Mac too: off at first, and no setting of Advanced's.
        for (mac, modes) in [(small, [PlayMode.speed]), (MacLevel(chip: "Apple M1 Pro", gpuCores: 16, memory: 32 << 30), [.speed])] {
            model.asMac = mac
            for mode in modes {
                model.mode = mode
                XCTAssertFalse(model.frameGen, "\(mode)")
                model.frameGen = true
                XCTAssertTrue(model.frameGen && !model.hasOwnSettings, "\(mode)")
                model.frameGen = false
            }
        }
        model.mode = .speed
        model.settings.output = "1280x720"
        XCTAssertTrue(model.hasOwnSettings, "the size is not in this Mac's main window")
        (model.settings.output, model.settings.uiSize) = ("1920x1080", "")
        XCTAssertFalse(model.hasOwnSettings, "the size it has anyway")
        // A path being typed is no checkout: the mode does not change under it.
        model.settings.repoRoot = base + "/no-such"
        model.reloadCatalog()
        XCTAssertEqual(model.settings.profile, ScriptProfile.ecoName)
        XCTAssertFalse(model.settings.playNow)
        model.settings.repoRoot = base
        model.reloadCatalog()
        XCTAssertEqual(model.mode, .speed)
        // Where everything is in the main window, its own rows are no such setting.
        model.asMac = large
        model.mode = .max
        model.choose(output: "2560x1440")
        XCTAssertFalse(model.hasOwnSettings)
        (model.settings.output, model.settings.uiSize) = ("1280x720", "")
        XCTAssertTrue(model.hasOwnSettings, "the interface would be drawn at another size")
        (model.settings.uiSize, model.settings.console) = ("1280x720", "series-x")
        XCTAssertTrue(model.hasOwnSettings)
    }

    /// The four modes as this checkout has them: what is shown is what is passed or what the profile gives, at the
    /// sizes the owner chose. A size chosen goes with its mode, not into the next.
    func testTheFourModes() throws {
        let model = LauncherModel(snapshot: true)
        model.asMac = large
        model.settings.repoRoot = (0..<6).reduce(URL(fileURLWithPath: #filePath)) { at, _ in at.deletingLastPathComponent() }.path
        model.reloadCatalog()
        XCTAssertEqual(PlayMode.allCases.map(\.title), ["Ultra", "Quality", "Balanced", "Speed"])
        for (mode, drawn, shown) in [(PlayMode.play, "1120x630", "1920x1080"), (.ultra, "1280x720", "1920x1080"), (.max, "1280x720", "1920x1080"),
                                     (.speed, "896x504", "1664x936")] {
            model.mode = mode
            XCTAssertEqual(model.mode, mode)
            XCTAssertEqual([model.shownRender, model.shownOutput], [drawn, shown], mode.title)
            for name in ["VICTORY_OUTPUT", "VICTORY_UI_SIZE"] { XCTAssertTrue(model.command.contains("\(name)=\(shown) "), "\(mode.title) \(name)") }
            XCTAssertTrue(model.command.contains("forjavi-play.sh \(mode.profile) "), mode.title)
            // The size drawn is passed where the profile does not have it.
            let passed = [PlayMode.play, .speed].contains(mode)
            XCTAssertEqual(model.command.contains("VICTORY_FFX_SCALE=\(drawn) "), passed, mode.title)
            if !passed { XCTAssertFalse(model.command.contains("VICTORY_FFX_SCALE"), mode.title) }
            XCTAssertTrue([.ultra, .max].contains(mode) || PlayNow.takes(drawn, of: shown), "the game would refuse it: \(mode.title)")
        }
        // What Advanced lists for the mode is what the mode gets.
        XCTAssertEqual([model.modeValues["VICTORY_FFX_SCALE"], model.modeValues["VICTORY_LOD_SCALE"]], ["896x504", "0.5"])
        XCTAssertTrue(model.command.contains("VICTORY_LOD_SCALE=0.5 "))
        model.mode = .play
        XCTAssertNil(model.modeValues["VICTORY_FRAMEGEN"], "off until chosen")
        model.frameGen = true
        XCTAssertEqual([model.modeValues["VICTORY_FFX_SCALE"], model.modeValues["VICTORY_FRAMEGEN"], model.modeValues["VICTORY_LOD_SCALE"]], ["1120x630", "mvfg", "0.7"])
        // The first mode's other output, chosen beside it: kept over the next start, and nothing to the other modes, nor theirs to it.
        XCTAssertEqual(model.outputs, ["1920x1080", "1664x936"])
        model.choose(output: "1664x936")
        model.settings = try JSONDecoder().decode(ZverCore.Settings.self, from: JSONEncoder().encode(model.settings))
        XCTAssertEqual([model.shownRender, model.shownOutput, model.serial], ["1120x630", "1664x936", "ZV06-BALA-0936-FGEN-HDR0"])
        for part in ["VICTORY_OUTPUT=1664x936 ", "VICTORY_UI_SIZE=1664x936 ", "VICTORY_FFX_SCALE=1120x630 "] { XCTAssertTrue(model.command.contains(part), part) }
        model.mode = .max
        XCTAssertEqual(model.shownOutput, "1920x1080")
        model.choose(output: "2560x1440")
        model.mode = .play
        XCTAssertEqual(model.shownOutput, "1664x936")
        model.asMac = small
        XCTAssertEqual([model.outputs, [model.shownRender, model.shownOutput]], [[], ["1024x576", "1664x936"]])
        model.asMac = large
        model.choose(output: "1920x1080")
        XCTAssertTrue(model.command.contains("VICTORY_OUTPUT=1920x1080 "))
        model.mode = .ultra
        // "Quality" passes its three lines, and one set by hand is stronger; "Ultra" passes none of them.
        let world = ["VICTORY_LOD_SCALE": "0.7", "VICTORY_CROWD_DENSITY": "0.5", "VICTORY_TRAFFIC_DENSITY": "0.5"]
        for (mode, there) in [(PlayMode.max, true), (.ultra, false)] {
            model.mode = mode
            for (name, value) in world {
                XCTAssertEqual(model.command.contains("\(name)=\(value) "), there, "\(mode.title) \(name)")
                XCTAssertEqual(model.modeValues[name], there ? value : nil, "\(mode.title) \(name)")
            }
            XCTAssertFalse(model.hasOwnSettings, mode.title)
        }
        model.mode = .max
        model.settings.flags["VICTORY_LOD_SCALE"] = "1"
        XCTAssertTrue(model.command.contains("VICTORY_LOD_SCALE=1 "))
        model.settings.flags["VICTORY_LOD_SCALE"] = nil
        // Saved and read again, each is what it was; settings of 0.6.0, which knew no "Ultra", are "Quality".
        for mode in [PlayMode.ultra, .max] {
            model.mode = mode
            model.settings = try JSONDecoder().decode(ZverCore.Settings.self, from: JSONEncoder().encode(model.settings))
            XCTAssertEqual(model.mode, mode)
        }
        let root = model.settings.repoRoot
        model.settings = try JSONDecoder().decode(ZverCore.Settings.self, from: Data(#"{"settingsVersion": 5, "playNow": false, "profile": "zverdvd"}"#.utf8))
        model.settings.repoRoot = root
        XCTAssertEqual(model.mode, .max)
        model.mode = .play
        model.frameGen = false
        XCTAssertNil(model.modeValues["VICTORY_FRAMEGEN"])
        model.frameGen = true
        for mode in PlayMode.allCases {
            model.mode = mode
            model.settings.controls = .keyboard
            XCTAssertEqual(model.modeValues["VICTORY_MOUSE"], "full", mode.title)
            model.settings.controls = .pad
            XCTAssertNotEqual(model.modeValues["VICTORY_MOUSE"], "full", mode.title)
            guard mode != .play else { continue }
            // One set by hand that the window has no place for is shown as neither, and kept and passed as it is.
            model.settings.flags["VICTORY_MOUSE"] = "direct"
            XCTAssertNil(model.controls)
            XCTAssertEqual(model.modeValues["VICTORY_MOUSE"], "direct", mode.title)
            XCTAssertTrue(model.command.contains("VICTORY_MOUSE=direct "), mode.title)
            model.settings.flags["VICTORY_MOUSE"] = nil
        }
        model.mode = .speed
        // Only the outputs the game takes the size for.
        XCTAssertEqual(model.outputs, ["1280x720", "1664x936"])
        model.choose(output: "1280x720")
        XCTAssertEqual([model.shownRender, model.shownOutput], ["896x504", "1280x720"])
        model.mode = .play
        model.mode = .speed
        XCTAssertEqual(model.shownOutput, "1280x720", "there again on the way back")
        // An output among the extra flags: the same as from the menu, the interface's size and the size drawn go by it.
        for byHand in [false, true] {
            model.choose(output: "1280x720")
            if byHand { (model.settings.output, model.settings.uiSize, model.settings.flags["VICTORY_OUTPUT"]) = ("", "", "1280x720") }
            XCTAssertEqual([model.shownRender, model.shownOutput], ["896x504", "1280x720"])
            for name in ["VICTORY_OUTPUT", "VICTORY_UI_SIZE"] { XCTAssertTrue(model.command.contains("\(name)=1280x720 "), "\(name) \(byHand)") }
        }
        model.choose(output: "1664x936")
        // Render: what is chosen is what is passed and shown, for this mode only; a value among the flags goes with the choice.
        model.settings.flags["VICTORY_FFX_SCALE"] = "0.4"
        XCTAssertEqual(model.shownRender, "1109x624", "refused: the game's own 2/3")
        model.choose(render: "1280x720")
        XCTAssertTrue(model.command.contains("VICTORY_FFX_SCALE=1280x720 "))
        model.choose(render: "1152x648")
        XCTAssertEqual(model.shownRender, "1152x648")
        XCTAssertTrue(model.command.contains("VICTORY_FFX_SCALE=1152x648 "))
        XCTAssertFalse(model.command.contains("VICTORY_RENDER_SIZE"))
        // (An output it is no size for: the mode's own again.)
        model.settings.renderSize = "1664x936"
        model.choose(output: "1280x720")
        XCTAssertEqual([model.settings.renderSize, model.shownRender], ["", "896x504"])
        model.mode = .max
        model.mode = .speed
        XCTAssertEqual([model.shownRender, model.shownOutput], ["896x504", "1664x936"])
        model.mode = .max
        XCTAssertEqual(model.outputs, LauncherModel.modes)
        XCTAssertFalse(model.settings.speed)
        // Without the list of "Quality" what runs is "Ultra", and that is shown.
        let quality = model.qualityList
        model.qualityList = nil
        XCTAssertFalse(model.has(.max))
        XCTAssertEqual(model.mode, .ultra)
        model.qualityList = quality
        // Without the list of "Speed" there is no such mode.
        model.speedList = nil
        XCTAssertFalse(model.has(.speed))
    }

    /// Without its list the first mode does not start, and says what is missing.
    func testWithoutTheList() {
        model.mode = .play
        XCTAssertNil(model.playList)
        XCTAssertFalse(model.canPlay)
    }

    /// Every window whole on a 13-inch Air, whatever is in it: 1440x900 less the menu bar, a large Dock and the title.
    @MainActor
    func testTheWindowsFitASmallScreen() {
        let model = LauncherModel(snapshot: true)
        model.settings.repoRoot = (0..<6).reduce(URL(fileURLWithPath: #filePath)) { at, _ in at.deletingLastPathComponent() }.path
        model.reloadCatalog()
        model.asRoom = Snapshot.air
        func height(_ view: some View) -> CGFloat { NSHostingView(rootView: view).fittingSize.height }
        for lang in Lang.allCases {
            model.settings.language = lang.rawValue
            for mac in [large, small] {
                model.asMac = mac
                for mode in PlayMode.allCases {
                    model.chooseByHand(mode)
                    XCTAssertLessThanOrEqual(height(MainView(model: model) {}), Snapshot.air, "\(lang) \(mode)")
                    XCTAssertLessThanOrEqual(height(AdvancedView(model: model) {}), Snapshot.air, "\(lang) \(mode)")
                }
            }
            model.settings.exePath = "/no/such/folder/game.exe"
            model.asOtherSaves = ("/a/folder/of/saves", 12)
            XCTAssertLessThanOrEqual(height(FoldersView(model: model)), Snapshot.air, "\(lang)")
        }
        // Where there is room nothing is cut.
        model.asRoom = 2000
        XCTAssertGreaterThan(height(AdvancedView(model: model) {}), Snapshot.air)
    }

    func testNoScreenAtAll() {
        model.settings.hdr = true
        change(to: [])
        XCTAssertFalse(model.hdr)
        XCTAssertFalse(model.command.contains("VICTORY_HDR"))
    }

    /// Both profiles get the same one variable.
    func testBothProfiles() {
        change(to: [xdr])
        model.settings.hdr = true
        for name in ScriptProfile.names {
            model.settings.profile = name
            XCTAssertEqual(model.environment.filter { $0.0.contains("HDR") }.map { $0.1 }, ["1"], name)
        }
    }

    /// A checkout whose game knows no HDR: no switch, and nothing passed.
    func testAnOlderCheckout() throws {
        change(to: [xdr])
        model.settings.hdr = true
        try FileManager.default.removeItem(atPath: base + "/crates/victory-gpu/src/hdr.rs")
        XCTAssertFalse(model.hasHDR)
        XCTAssertFalse(model.command.contains("VICTORY_HDR"))
    }
}
