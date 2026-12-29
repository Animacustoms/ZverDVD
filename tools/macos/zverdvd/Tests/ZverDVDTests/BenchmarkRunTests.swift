import Foundation
import XCTest
@testable import ZverCore
@testable import ZverDVD

/// A benchmark from its start to its end, without the game: a made-up checkout whose launch script writes a log (as
/// the real one does) and whose Wine server only says that it was called. All in a temporary folder of the test's.
final class BenchmarkRunTests: XCTestCase {
    private let fm = FileManager.default
    private var base = "", model: LauncherModel!, run: BenchmarkRun!
    private var root: String { base + "/launcher/benchmark" }
    private var called: String { base + "/wineserver-called" }

    override func setUpWithError() throws {
        base = (fm.temporaryDirectory.path as NSString).resolvingSymlinksInPath + "/zverdvd-run-\(UUID().uuidString)"
        for file in ["repo/target/wine-cx/bin/wine", "repo/target/wine-cx/bin/wineserver", "repo/target/metal-forja/x86_64-windows/victory_metal.dll",
                     "repo/target/metal-forja/x86_64-unix/victory_metal.so", "repo/target/x86_64-pc-windows-gnullvm/release/victory.exe",
                     "repo/target/wine-cx/lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib", "game.exe"] {
            try write(file, "#!/bin/sh\necho \"$@\" >> '\(called)'\n")
        }
        try write("data/AAAA/saves/u/slot/v1/0", String(repeating: "s", count: 70_000))
        model = LauncherModel(snapshot: true)
        model.settings.playNow = false
        model.settings.repoRoot = base + "/repo"
        model.settings.exePath = base + "/game.exe"
        model.settings.dataDir = base + "/data"
        run = model.benchmark
        run.root = root
        run.gameRuns = { false }
    }

    override func tearDown() {
        guard base.contains("/zverdvd-run-") else { return }
        try? fm.removeItem(atPath: base)
    }

    private func write(_ rel: String, _ text: String) throws {
        let path = base + "/" + rel
        try fm.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        try text.write(toFile: path, atomically: true, encoding: .utf8)
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: path)
    }

    /// The launch script of the made-up checkout: it notes what it was given and what lay in the data folder, writes
    /// `log`, and then does `after`.
    private func script(_ log: String, after: String) throws {
        try write("lines.txt", log)
        try write("repo/tools/macos/forjavi-play.sh", """
        #!/bin/sh
        env | grep '^VICTORY_' | sort > '\(base)/given.txt'
        ls -A '\(root)'/copy-* > '\(base)/copied.txt'
        echo "ForjaVI ($1). Log: \(base)/run.log"
        cat '\(base)/lines.txt' > '\(base)/run.log'
        \(after)
        """)
    }

    private func wait(_ seconds: Double = 20, until done: () -> Bool) {
        let end = Date().addingTimeInterval(seconds)
        while !done(), Date() < end { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) }
    }

    private func copies() -> [String] { (try? fm.contentsOfDirectory(atPath: root)) ?? [] }

    private let head = "forjavi-play: commit 0123abcd\nscenario run   VICTORY_RUSH=1: 88 script handlers verified\n"
    private let whole = """
    2026-12-22T10:00:00.000000Z  INFO x: rush: armed frame=10
    2026-12-22T10:01:00.000000Z  INFO x: rush: measuring begin frame=1000
    2026-12-22T10:01:00.000000Z  INFO x: metal frame summary frame=1000 worst_ms=60 frame_hist=50:0,55:100,+:0 waits=
    2026-12-22T10:01:01.000000Z  INFO x: Rush hour t=1.0 wall=1
    2026-12-22T10:01:05.000000Z  INFO x: metal frame summary frame=1100 worst_ms=60 frame_hist=50:0,55:100,+:0 waits=
    2026-12-22T10:01:10.000000Z  INFO x: metal frame summary frame=1200 worst_ms=60 frame_hist=50:0,55:100,+:0 waits=
    2026-12-22T10:01:11.000000Z  INFO x: Rush hour t=11.0 wall=11
    2026-12-22T10:01:12.000000Z  INFO x: rush: measuring end frame=1240
    2026-12-22T10:01:17.000000Z  INFO x: rush: complete frame=1340

    """

    func testAWholeRunGivesTheNumbersAndLeavesNoCopy() throws {
        try script(head + whole, after: "sleep 2; exit 0")
        run.start()
        XCTAssertTrue(run.isRunning)
        wait { !self.run.isRunning }
        guard case .finished(let r) = run.phase else { return XCTFail("\(run.phase)") }
        XCTAssertEqual(r.average, 20, accuracy: 0.01)
        XCTAssertEqual(r.commit, "0123abcd")
        // The run was a benchmark, on a marked copy, and nothing of it is left; the player's folder is as it was.
        let given = try String(contentsOfFile: base + "/given.txt", encoding: .utf8)
        for (k, v) in Benchmark.switches { XCTAssertTrue(given.contains("\(k)=\(v)\n"), k) }
        XCTAssertTrue(given.contains("VICTORY_DATA_DIR=Z:" + root.replacingOccurrences(of: "/", with: "\\") + "\\copy-"), given)
        XCTAssertEqual(try String(contentsOfFile: base + "/copied.txt", encoding: .utf8), ".victory-rush-copy\nAAAA\n")
        XCTAssertEqual(copies(), [])
        XCTAssertEqual(try fm.contentsOfDirectory(atPath: base + "/data"), ["AAAA"])
        XCTAssertFalse(fm.fileExists(atPath: called), "a game that ends by itself is not closed")
    }

    /// The scenario does not begin: after its time the game is closed, and the person told what the game said it waited for.
    func testAGameThatDoesNotBeginIsClosed() throws {
        let start = ProcessInfo.processInfo.systemUptime
        run.clock = { start + (ProcessInfo.processInfo.systemUptime - start) * 300 }
        try script(head + "2026-12-22T10:00:00.000000Z  INFO x: rush: waiting: for the world to load\n", after: "exec sleep 60")
        run.start()
        wait { !self.run.isRunning }
        guard case .failed(let title, let why) = run.phase else { return XCTFail("\(run.phase)") }
        XCTAssertEqual(title, model.t("bench.did_not_start"))
        XCTAssertEqual(why, model.t("bench.fail.not_started") + " " + model.t("bench.fail.game_said", "for the world to load"))
        wait(3) { self.fm.fileExists(atPath: self.called) }
        XCTAssertEqual(try String(contentsOfFile: called, encoding: .utf8), "-k\n")
        XCTAssertEqual(copies(), [])
    }

    func testAGameWithoutTheScenarioIsClosedAndSaysWhy() throws {
        try script("forjavi-play: commit 0123abcd\nscenario run   VICTORY_RUSH: not applied: another build\n", after: "exec sleep 60")
        run.start()
        wait { !self.run.isRunning }
        guard case .failed(_, let why) = run.phase else { return XCTFail("\(run.phase)") }
        // (A test has no compiled strings, and is given their keys: that each has room for the game's words is asked of the catalog.)
        XCTAssertEqual(why, model.t("bench.fail.not_applied", "another build"))
        let catalog = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../Localizable.xcstrings")
        let strings = try XCTUnwrap((JSONSerialization.jsonObject(with: Data(contentsOf: catalog)) as? [String: Any])?["strings"] as? [String: [String: Any]])
        for key in ["bench.fail.not_applied", "bench.fail.game_said"] {
            let languages = try XCTUnwrap(strings[key]?["localizations"] as? [String: [String: [String: String]]], key)
            XCTAssertEqual(languages.count, 4, key)
            for (language, unit) in languages {
                let text = try XCTUnwrap(unit["stringUnit"]?["value"], "\(key), \(language)")
                XCTAssertEqual(String(format: text, "another build").components(separatedBy: "another build").count, 2, "\(key), \(language): \(text)")
            }
        }
    }

    /// A run that broke off after the scene began is to be tried again; the save is not at fault, nor spoken of.
    func testABrokenSceneAsksForAnotherTryNotForASave() throws {
        for f in [BenchmarkFailure.scenario("rush: failed off the route"), .stalled, .gameEnded(1)] {
            run.show(.failure(f))
            guard case .failed(let title, let why) = run.phase else { return XCTFail("\(run.phase)") }
            XCTAssertEqual(title, model.t("bench.no_result"))
            XCTAssertFalse(why.isEmpty)
        }
        // Its texts, in every language, ask for another try.
        let catalog = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../Localizable.xcstrings")
        let strings = (try JSONSerialization.jsonObject(with: Data(contentsOf: catalog)) as? [String: Any])?["strings"] as? [String: Any]
        for key in ["bench.fail.scenario", "bench.fail.stalled", "bench.fail.ended"] {
            let said = (strings?[key] as? [String: Any])?["localizations"] as? [String: [String: [String: String]]]
            for (lang, again) in [("en-GB", "ry once more"), ("ru", "опробуйте ещё раз"), ("pt-BR", "ente mais uma vez")] {
                XCTAssertTrue(said?[lang]?["stringUnit"]?["value"]?.contains(again) ?? false, "\(key) \(lang)")
            }
        }
    }

    /// Stopped by the person; and while a game still runs the copy stays, for the next test to remove.
    func testStoppedByHandWithTheGameStillClosing() throws {
        try script(head, after: "exec sleep 60")
        run.start()
        wait { self.fm.fileExists(atPath: self.base + "/run.log") }
        run.gameRuns = { true }
        run.cancel()
        wait { !self.run.isRunning }
        guard case .failed(let title, _) = run.phase else { return XCTFail("\(run.phase)") }
        XCTAssertEqual(title, model.t("bench.no_result"))
        XCTAssertEqual(copies().count, 1)
        run.again()
        XCTAssertEqual(run.ready.blocked, model.t("bench.blocked.game"))
        run.start()
        XCTAssertFalse(run.isRunning, "no test beside a running game")
        run.gameRuns = { false }
        try script(head + whole, after: "exit 0")
        run.start()
        wait { !self.run.isRunning }
        XCTAssertEqual(copies(), [])
    }

    /// Wine that died twice before the game's window: the main window is told, after a run of its own alone; a start without a
    /// window for long is asked about, until the window is there; and what is closed for it is started anew.
    func testAStartThatComesToNothing() throws {
        try write("repo/tools/macos/forjavi-play.sh", "#!/bin/sh\nexit 6\n")
        model.start([], shown: "")
        wait { !self.model.running }
        XCTAssertEqual(model.startTrouble, .diedTwice)
        model.start([], shown: "") { _ in }
        XCTAssertNil(model.startTrouble)
        wait { !self.model.running }
        XCTAssertNil(model.startTrouble, "the performance test speaks for itself")
        try write("repo/tools/macos/forjavi-play.sh", """
        #!/bin/sh
        echo "forjavi-play: no window for 300 s: still waiting"
        while [ ! -e '\(base)/window' ]; do sleep 0.1; done
        echo "forjavi-play: the game's window is there"
        exec sleep 60
        """)
        model.start([], shown: "")
        wait { self.model.startTrouble != nil }
        XCTAssertEqual(model.startTrouble, .noWindow)
        try write("window", "")
        wait { self.model.startTrouble == nil }
        XCTAssertNil(model.startTrouble)
        XCTAssertTrue(model.running)
        model.stop()
        wait { !self.model.running }
        XCTAssertNil(model.startTrouble)
    }

    /// The script refuses (a stale build): its words are shown, and no log is waited for.
    func testAScriptThatRefuses() throws {
        try write("repo/tools/macos/forjavi-play.sh", "#!/bin/sh\necho 'forjavi-play: NOT STARTED: stale'\nexit 3\n")
        run.start()
        wait { !self.run.isRunning }
        guard case .failed(let title, _) = run.phase else { return XCTFail("\(run.phase)") }
        XCTAssertEqual(title, model.t("bench.did_not_start"))
        XCTAssertEqual(model.output.last { $0.hasPrefix("forjavi-play:") }, "forjavi-play: NOT STARTED: stale")
        XCTAssertEqual(copies(), [])
    }

    func testWithoutASaveNothingStarts() throws {
        try script(head, after: "exit 0")
        model.settings.dataDir = base + "/empty"
        try fm.createDirectory(atPath: base + "/empty", withIntermediateDirectories: true)
        run.start()
        XCTAssertFalse(run.isRunning)
        XCTAssertEqual(run.ready.blocked, model.t("bench.blocked.no_save"))
        XCTAssertFalse(fm.fileExists(atPath: root))
    }

    /// Stop is for this window's own run: with none, no Wine server is told to end.
    func testStopWithoutARunTouchesNothing() {
        model.stop()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        XCTAssertFalse(fm.fileExists(atPath: called))
    }
}
