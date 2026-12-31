import XCTest
import ZverCore
@testable import ZverDVD

/// "Build for ARM" with a stand-in for ./setup.sh in a checkout made up for it: nothing is built, and nothing of the Mac's is touched.
final class BuildTests: XCTestCase {
    private var base = ""
    private var model: LauncherModel!
    private var setup: SetupModel { model.setup }

    override func setUpWithError() throws {
        base = (FileManager.default.temporaryDirectory.path as NSString).resolvingSymlinksInPath + "/zverdvd-build-\(UUID().uuidString)"
        for file in ["tools/macos/forjavi-play.sh", "target/wine-cx/bin/wine"] { try put(file, "#!/bin/sh\n") }
        try put("check", "CHECK rosetta ok\nCHECK tools ok\nCHECK brew ok\nCHECK space 17 40\nCHECK toolkit there\nCHECK place ok\nCHECK game none\nCHECK end\n")
        try put("setup.sh", """
        #!/bin/zsh
        here=${0:A:h}
        print -r -- "$*" >> $here/asked
        if [[ $1 == --check ]]; then cat $here/check; exit 0; fi
        print "STEP 1 6 Looking"
        case $(cat $here/how) in
          ready)
            mkdir -p $here/target/wine-arm64/bin $here/target/wineprefix-arm64
            cp $here/target/wine-cx/bin/wine $here/target/wine-arm64/bin/wine
            print libcrossarchitecture.dll > $here/target/wineprefix-arm64/system.reg
            print "STEP 6 6 First start"; print READY ;;
          long) sleep 300 & print $! > $here/child; print "STEP 4 6 Building Wine"; wait ;;
          last) sleep 300 & print $! > $here/child; print "STEP 6 6 First start"; wait ;;
          *) print "ERROR $(cat $here/how)"; exit 1 ;;
        esac
        """)
        model = LauncherModel(snapshot: true)
        model.settings.repoRoot = base
        (model.settings.winePrefix, model.settings.dataDir, model.settings.exePath) = ("", "", "/no/such/game.exe")
        (model.settings.controls, model.macOS, model.outerExe) = (.pad, 27, nil)
        model.reloadCatalog()
        setup.logFile = base + "/log/setup.log"
    }

    override func tearDown() {
        setup.stopBuild()
        if let child { kill(child, SIGKILL) }
        guard base.contains("/zverdvd-build-") else { return }
        try? FileManager.default.removeItem(atPath: base)
    }

    private func put(_ path: String, _ text: String) throws {
        let file = base + "/" + path
        try FileManager.default.createDirectory(atPath: (file as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        try text.write(toFile: file, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file)
    }

    private func text(_ path: String) -> String { (try? String(contentsOfFile: base + "/" + path, encoding: .utf8)) ?? "" }
    private var child: pid_t? { pid_t(text("child").trimmingCharacters(in: .whitespacesAndNewlines)) }
    private func state(_ pid: pid_t) -> String { Programs.run("/bin/ps", ["-o", "state=", "-p", "\(pid)"])?.output ?? "" }

    /// Lets the main thread work until it is so.
    private func wait(_ what: String, line: UInt = #line, until so: () -> Bool) {
        let end = Date().addingTimeInterval(20)
        while !so(), Date() < end { RunLoop.main.run(until: Date().addingTimeInterval(0.02)) }
        XCTAssertTrue(so(), what, line: line)
    }

    /// Opens the page, waits for the check and goes on.
    private func begin(_ how: String) throws {
        try put("how", how)
        setup.openBuild()
        wait("the check") { setup.buildCheck != nil }
        XCTAssertEqual(setup.buildCheck?.lacks, [])
        setup.goOn()
    }

    func testFromX86ToARM() throws {
        XCTAssertEqual(model.runs, .init(kind: .rosetta, why: .built))
        XCTAssertTrue(model.canBuild && model.offersBuild)
        try begin("ready")
        wait("the end") { !setup.building }
        XCTAssertEqual(model.runs, .init(kind: .arm))
        XCTAssertFalse(setup.open)
        // (Each first word is the one an older setup.sh does not know, and then does nothing.)
        XCTAssertEqual(text("asked").split(separator: "\n").map(String.init), ["--check --wine arm64", "--app --wine arm64"])
        XCTAssertTrue(text("log/setup.log").contains("READY"))
    }

    /// Each word it may end with: one that the first page has a key for goes back there, the others are told; what is played with stays.
    func testHowItMayEnd() throws {
        for word in ["build", "network", "silent", "brew_tools", "running"] {
            try begin(word)
            wait(word) { setup.install == .failed(word) }
            XCTAssertTrue(setup.building && setup.open)
            XCTAssertEqual(model.runs, .init(kind: .rosetta, why: .built))
            // Closed and opened again it is still told, and "Try again" goes on.
            setup.close()
            setup.openBuild()
            XCTAssertEqual(setup.install, .failed(word))
            try put("how", "ready")
            setup.startBuild()
            wait("the next") { !setup.building }
            XCTAssertEqual(model.runs?.kind, .arm)
            try FileManager.default.removeItem(atPath: base + "/target/wine-arm64")
        }
        for lack in BuildCheck.Lack.allCases where lack != .running {
            try begin(lack.rawValue)
            wait(lack.rawValue) { setup.step == .mac && setup.install == .idle && setup.buildCheck != nil }
            setup.endBuilding()
        }
    }

    func testCancelEndsAllOfIt() throws {
        try begin("long")
        wait("its child") { child != nil && setup.progress.step == 4 }
        let child = try XCTUnwrap(child)
        setup.close()
        XCTAssertTrue(setup.building && !setup.open, "it goes on behind the main window")
        setup.freeze(true)
        setup.stopBuild()
        wait("the end") { !setup.building }
        wait("the child's end") { kill(child, 0) != 0 }
        XCTAssertEqual(setup.install, .idle)
        XCTAssertEqual(model.runs, .init(kind: .rosetta, why: .built))
    }

    /// It stands still while the game runs, with all it has started, and goes on afterwards.
    func testItWaitsForTheGame() throws {
        try begin("long")
        wait("its child") { child != nil && setup.progress.step == 4 }
        let child = try XCTUnwrap(child)
        try put("tools/macos/forjavi-play.sh", "#!/bin/sh\nsleep 1\n")
        model.start([], shown: "x")
        XCTAssertTrue(model.running && setup.frozen && setup.watch != nil)
        wait("it stands still") { state(child).hasPrefix("T") }
        wait("the game's end") { !model.running }
        XCTAssertTrue(!setup.frozen && setup.watch == nil)
        wait("it goes on") { !state(child).hasPrefix("T") && !state(child).isEmpty }
    }

    /// ZverDVD is gone while it stands still, and with it its end of the pipe: the building ends, with all it has started.
    func testItEndsWithoutZverDVD() throws {
        try begin("long")
        wait("its child") { child != nil && setup.progress.step == 4 }
        let child = try XCTUnwrap(child)
        setup.freeze(true)
        wait("it stands still") { state(child).hasPrefix("T") }
        try XCTUnwrap(setup.watch).line.fileHandleForWriting.close()
        wait("the child's end") { kill(child, 0) != 0 }
        wait("the building's end") { setup.install == .failed("unknown") }
        XCTAssertNil(setup.watch)
        XCTAssertEqual(model.runs, .init(kind: .rosetta, why: .built))
    }

    /// While the new build is tried, no game is started beside it.
    func testNoGameBesideTheTrial() throws {
        try begin("last")
        wait("the trial") { setup.tries }
        XCTAssertFalse(model.canPlay)
        XCTAssertTrue(model.blockers.contains { $0.name == "ARM" })
        setup.stopBuild()
        wait("the end") { !setup.building }
        XCTAssertFalse(model.blockers.contains { $0.name == "ARM" })
    }

    func testAnOlderSetup() throws {
        try put("setup.sh", "#!/bin/zsh\nprint 'error: usage' >&2\nexit 1\n")
        setup.openBuild()
        wait("the answer") { setup.tooOld }
        XCTAssertNil(setup.buildCheck)
        // No dead end: a folder that is none is told of, and in a newer one it goes on.
        setup.take(build: base + "/log")
        XCTAssertTrue(setup.notABuild && setup.tooOld && setup.open)
        XCTAssertEqual(model.repo, base)
        for file in ["tools/macos/forjavi-play.sh", ScriptProfile.listPath] { try put("newer/" + file, "") }
        try put("newer/setup.sh", "#!/bin/zsh\ncat ${0:A:h}/../check\n")
        setup.take(build: base + "/newer")
        XCTAssertEqual(model.repo, base + "/newer")
        XCTAssertTrue(setup.open && setup.building && !setup.tooOld && !setup.notABuild)
        wait("the newer one's answer") { setup.buildCheck != nil }
        XCTAssertEqual(setup.buildCheck?.lacks, [])
        setup.close()
        XCTAssertFalse(setup.building)
    }

    /// Without a setup.sh there is nothing to offer; before macOS 27 only where something is missing.
    func testWhereItIsOffered() throws {
        model.macOS = 26
        XCTAssertTrue(model.offersBuild, "the bridge is not there")
        for file in [Engine.Kind.rosetta.converter, Engine.Kind.rosetta.bridgeHalf, Engine.Kind.rosetta.bridgeLibrary] + Engine.Kind.rosetta.programs { try put(file, "x") }
        XCTAssertFalse(model.offersBuild)
        model.macOS = 27
        XCTAssertTrue(model.offersBuild)
        try FileManager.default.removeItem(atPath: base + "/setup.sh")
        XCTAssertFalse(model.offersBuild)
    }
}
