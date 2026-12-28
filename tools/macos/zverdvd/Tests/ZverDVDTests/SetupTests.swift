import XCTest
import ZverCore
@testable import ZverDVD

final class SetupTests: XCTestCase {
    /// The engine comes from the release's address, and nothing is installed before Apple's toolkit is there.
    /// (No toolkit that is good is named here: with one, `startInstall` would begin to download.)
    func testNothingIsInstalledWithoutTheToolkit() {
        XCTAssertEqual(SetupModel.source, Release.engineAddress)
        let model = LauncherModel(snapshot: true)
        XCTAssertFalse(model.setup.open)
        model.setup.openByHand()
        XCTAssertTrue(model.setup.open && model.setup.step == .mac)
        for toolkit in [nil, Toolkit(path: "/x", kind: .old, version: "")] {
            model.setup.pretend(.engine, toolkit: toolkit)
            model.setup.startInstall()
            XCTAssertEqual(model.setup.install, .idle)
            XCTAssertEqual(model.setup.step, .toolkit)
        }
    }

    /// The release has an engine for macOS 27 and newer: before it Setup is not offered, unless an engine is named by hand.
    func testBeforeMacOS27ThereIsNoSetup() {
        XCTAssertNil(SetupModel.address(named: nil, wine: Engine.Kind(macOS: 26)))
        XCTAssertEqual(SetupModel.address(named: nil, wine: Engine.Kind(macOS: 27)), Release.engineAddress)
        XCTAssertEqual(SetupModel.address(named: "/engines", wine: .rosetta), "file:///engines")
    }

    /// A build of one's own is taken where it is one, and Setup is over; another folder changes nothing and is told of.
    func testABuildOfOnesOwn() throws {
        let fm = FileManager.default, dir = fm.temporaryDirectory.appendingPathComponent("zv-build-\(UUID().uuidString)")
        defer { try? fm.removeItem(at: dir) }
        try fm.createDirectory(at: dir.appendingPathComponent("tools/macos"), withIntermediateDirectories: true)
        let model = LauncherModel(snapshot: true), before = model.settings.repoRoot
        model.setup.pretend(.mac)
        model.setup.take(build: dir.path)
        XCTAssertTrue(model.setup.open && model.setup.notABuild)
        XCTAssertEqual(model.settings.repoRoot, before)
        try Data().write(to: dir.appendingPathComponent(ScriptProfile.listPath))
        model.setup.take(build: dir.path)
        XCTAssertFalse(model.setup.open || model.setup.notABuild)
        XCTAssertEqual(model.repo, dir.path)
    }

    /// Pause is there while the download runs, and at no other time: the steps after it cannot be gone on with.
    func testPauseOnlyWhileDownloading() {
        let setup = LauncherModel(snapshot: true).setup
        for (lines, can) in [(["STEP 1 5 x", "PROGRESS 5"], true), (["STEP 3 5 x"], false), (["STEP 5 5 x"], false)] {
            setup.pretend(.engine, progress: lines.reduce(into: EngineProgress()) { $0.read($1) }, install: .running)
            XCTAssertEqual(setup.canPause, can, "\(lines)")
        }
        setup.pretend(.engine, install: .paused)
        XCTAssertFalse(setup.canPause)
    }

    func testTheMacsCheck() {
        let check = { (ok: Bool, free: Int?, rosetta: Bool?) in SetupModel.MacCheck(macOS: "x", systemOK: ok, freeGB: free, rosetta: rosetta).ok }
        XCTAssertTrue(check(true, 4, nil) && check(true, nil, true))
        XCTAssertFalse(check(true, 3, nil) || check(true, 50, false) || check(false, 50, nil))
    }

    /// Every text of Setup that the sources name whole or by a last word is in the catalogue.
    func testItsTextsAreThere() throws {
        let here = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        let root = try JSONSerialization.jsonObject(with: Data(contentsOf: here.appendingPathComponent("../../Localizable.xcstrings"))) as? [String: Any]
        let strings = Set(try XCTUnwrap(root?["strings"] as? [String: Any]).keys)
        var used = Set(SetupView.words.map { "setup.trouble." + $0 } + ["mac", "toolkit", "engine", "game"].map { "setup.step." + $0 })
        for stage in ["download", "check", "unpack", "apple", "start"] { used.formUnion(["setup.engine.now." + stage, "setup.engine.stage." + stage]) }
        for file in ["SetupView", "Setup", "Model", "FoldersView"] {
            let text = try String(contentsOf: here.appendingPathComponent("../../Sources/ZverDVD/\(file).swift"), encoding: .utf8)
            for m in text.matches(of: #/"((?:setup|check)\.[a-z0-9_.]*[a-z0-9])"/#) { used.insert(String(m.1)) }
        }
        XCTAssertGreaterThan(used.count, 90)
        XCTAssertEqual(used.subtracting(strings), [])
    }
}
