import XCTest
@testable import ZverCore

final class EngineTests: XCTestCase {
    private var dir = ""
    private let fm = FileManager.default

    override func setUpWithError() throws {
        dir = NSTemporaryDirectory() + "zverdvd-engine-tests-\(UUID().uuidString)"
        try fm.createDirectory(atPath: dir, withIntermediateDirectories: true)
    }

    override func tearDown() { try? fm.removeItem(atPath: dir) }

    private func put(_ rel: String, _ data: Data = Data("x".utf8)) throws {
        let path = dir + "/" + rel
        try fm.createDirectory(atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        try data.write(to: URL(fileURLWithPath: path))
    }

    /// A folder is a ready-made engine by its engine.json, and a checkout by .git, whatever else is in it.
    func testInstalled() throws {
        XCTAssertNil(Engine.installed(in: ""))
        XCTAssertNil(Engine.installed(in: dir))
        try put("target/engine/engine.json", Data(#"{"format": 1, "version": "0.6.0", "commit": "0123abcd", "wine": "arm64", "build": "arm64ec,x86_64", "knows": ["hdr"], "files": []}"#.utf8))
        let e = try XCTUnwrap(Engine.installed(in: dir))
        XCTAssertEqual(e, Engine(version: "0.6.0", commit: "0123abcd", wine: .arm64, build: "arm64ec,x86_64", knows: ["hdr"]))
        try put(".git")
        XCTAssertNil(Engine.installed(in: dir))
    }

    /// An engine left set aside goes back to its place, and only when nothing is there.
    func testRecover() throws {
        Engine.recover(dir)
        XCTAssertFalse(fm.fileExists(atPath: Engine.folder(dir)))
        try put("Library/ZverDVD/engine.previous/target/engine/engine.json")
        Engine.recover(dir)
        XCTAssertTrue(fm.fileExists(atPath: Engine.folder(dir) + "/target/engine/engine.json"))
        try put("Library/ZverDVD/engine.previous/target/engine/engine.json", Data("older".utf8))
        Engine.recover(dir)
        XCTAssertTrue(fm.fileExists(atPath: Engine.folder(dir) + ".previous"))
    }

    /// macOS 27 and newer: the ARM64 Wine; 15 to 26 the one under Rosetta. Each has a folder of its own.
    func testTheWineOfAMac() throws {
        XCTAssertEqual([15, 26, 27, 28].map { Engine.Kind(macOS: $0) }, [.rosetta, .rosetta, .arm64, .arm64])
        // From a checkout: only where ./setup.sh built it, macOS can, and no Wine folder of the other one was chosen.
        let of = { (major: Int, prefix: String) in Engine.Kind(checkout: self.dir, macOS: major, prefix: prefix) }
        XCTAssertEqual(of(27, ""), .rosetta)
        try put("target/wine-arm64/bin/wine")
        XCTAssertEqual(of(27, ""), .rosetta, "a file that cannot be started")
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: dir + "/target/wine-arm64/bin/wine")
        XCTAssertEqual(of(27, ""), .rosetta, "its Wine folder is put in place last: until then the build is not finished")
        let reg = "target/wineprefix-arm64/system.reg"
        try put(reg, Data("another Wine's".utf8))
        XCTAssertEqual(of(27, ""), .rosetta, "a folder that does not name Apple's translator")
        try put(reg, Data(#"@="libcrossarchitecture.dll""#.utf8))
        XCTAssertEqual([of(27, ""), of(26, ""), of(27, "/Users/x/w")], [.arm64, .rosetta, .rosetta])
        try fm.removeItem(atPath: dir + "/" + reg)
        XCTAssertEqual(of(27, ""), .rosetta)
        try put(reg, Data(#"@="libcrossarchitecture.dll""#.utf8))
        XCTAssertEqual(Engine.Kind(checkout: "", macOS: 27, prefix: ""), .rosetta)
        XCTAssertNotEqual(Engine.Kind.arm64.checkoutPrefix, Engine.Kind.rosetta.checkoutPrefix)
        let folders = { (k: Engine.Kind) in k.programs.map { String($0.split(separator: "/")[1]) } }
        XCTAssertEqual(folders(.arm64), ["arm64ec-pc-windows-msvc", "x86_64-pc-windows-gnullvm"])
        XCTAssertEqual(folders(.rosetta), ["x86_64-pc-windows-gnullvm"])
        XCTAssertNotEqual(Engine.prefix(.arm64, "/Users/x"), Engine.prefix(.rosetta, "/Users/x"))
        XCTAssertFalse(Engine.prefix(.arm64, "/Users/x").hasPrefix(Engine.folder("/Users/x") + "/"), "an update would take it along")
        XCTAssertFalse(Engine.folder("/Users/x").contains(" "))
    }

    /// An engine that is installed is not replaced by an older one: neither offered nor begun.
    func testNoOlderEngineOverANewerOne() throws {
        XCTAssertTrue(Engine.mayInstall("0.6.5", in: dir), "none is there")
        try put("target/engine/engine.json", Data(#"{"version": "0.6.5", "wine": "arm64"}"#.utf8))
        XCTAssertFalse(Engine.mayInstall("0.6.0", in: dir))
        XCTAssertTrue(Engine.mayInstall("0.6.5", in: dir) && Engine.mayInstall("0.7", in: dir))
        XCTAssertTrue(Engine.mayInstall(Release.version, in: dir) && Engine.isOlder("0.6.5", than: Release.version), "this launcher's own over 0.6.5")
    }

    /// No download goes by the player's own ~/.curlrc: -q, and as the first word, else curl does not take it.
    func testCurlReadsNoSettingsOfThePlayers() throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../../../..").standardized.path
        let call = try NSRegularExpression(pattern: #"curl"?'?,? \[?["']?-(\S*)"#)
        var calls = 0
        for file in ["install-engine.sh", "build-deps.sh", "build-wine-arm64.sh", "build-crossover-wine.sh", "get-llvm-mingw.sh", "fetch-arm64ec-sdk.sh", "zverdvd/Sources/ZverDVD/Setup.swift"] {
            for line in try String(contentsOfFile: root + "/tools/macos/" + file, encoding: .utf8).components(separatedBy: "\n") {
                for m in call.matches(in: line, range: NSRange(line.startIndex..., in: line)) {
                    calls += 1
                    XCTAssertTrue(line[Range(m.range(at: 1), in: line)!].hasPrefix("q"), "\(file): \(line)")
                }
            }
        }
        XCTAssertGreaterThanOrEqual(calls, 11)
    }

    func testTheRunsVariables() {
        let arm = Engine(version: "1", wine: .arm64), cx = Engine(version: "1", wine: .rosetta)
        let env = { (e: Engine, own: [(String, String)]) in Dictionary(uniqueKeysWithValues: e.environment(root: "/e", prefix: "/w", logs: "/l", over: own)) }
        XCTAssertEqual(env(arm, [("VICTORY_X", "1")]), [
            "FORJAVI_WINE": "arm64", "WINEPREFIX": "/w", "FORJAVI_ARM64_PREFIX": "/w", "FORJA_LOG_DIR": "/l", "VICTORY_X": "1",
            "VICTORY_MSC_LIB": "/e/target/wine-arm64/lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib"])
        XCTAssertEqual(env(cx, []), ["FORJAVI_WINE": "rosetta", "WINEPREFIX": "/w", "FORJA_LOG_DIR": "/l"])
        XCTAssertEqual(env(cx, [("FORJA_LOG_DIR", "/mine")])["FORJA_LOG_DIR"], "/mine")
    }

    func testOlder() {
        XCTAssertTrue(Engine.isOlder("0.6.0", than: "0.7.0"))
        XCTAssertTrue(Engine.isOlder("0.9", than: "0.10.0"))
        XCTAssertFalse(Engine.isOlder("0.6.0", than: "0.6"))
        XCTAssertFalse(Engine.isOlder("1.0", than: "0.9.9"))
    }

    func testProgress() {
        var p = EngineProgress(), last = 0.0
        for line in ["STEP 1 5 Downloading", "PROGRESS 10", "PROGRESS 100", "noise", "STEP 2 5 Checking", "STEP 3 5 x", "STEP 4 5 x", "STEP 5 5 x", "READY 0.6.0 arm64"] {
            p.read(line)
            XCTAssertGreaterThanOrEqual(p.share, last, line)
            last = p.share
        }
        XCTAssertEqual(p.share, 1)
        XCTAssertNil(p.error)
        p.read("STEP 9 5 x"); p.read("PROGRESS 400"); p.read("ERROR network")
        XCTAssertEqual([p.step, p.percent], [5, 100])
        XCTAssertEqual(p.error, "network")
    }

    /// ./setup.sh --app counts to six; its words are those of the engine's script.
    func testTheBuildingsProgress() {
        var p = EngineProgress(steps: 6)
        for line in ["STEP 6 6 First start", "noise", "STEP 7 6 x"] { p.read(line) }
        XCTAssertEqual(p.step, 6)
        p.read("ERROR brew_tools")
        XCTAssertEqual(p.error, "brew_tools")
        XCTAssertFalse(p.ready)
    }

    func testWhatAMacLacksForBuilding() throws {
        let well = ["rosetta ok", "tools ok", "brew ok", "space 17 40", "toolkit needed", "place ok", "game none", "end"]
        let check = { (lines: [String]) in BuildCheck(lines.map { "CHECK " + $0 }.joined(separator: "\n") + "\n") }
        XCTAssertEqual(check(well), BuildCheck(lacks: [], needs: 17, free: 40, hasToolkit: false))
        for (line, by, lack) in [(0, "rosetta missing", BuildCheck.Lack.rosetta), (1, "tools missing", .tools), (1, "tools licence", .licence), (1, "tools old", .toolsOld),
                                 (2, "brew missing", .brew), (3, "space 17 16", .space), (5, "place foreign", .foreign), (6, "game running", .running)] {
            var lines = well
            lines[line] = by
            XCTAssertEqual(check(lines)?.lacks, [lack], by)
        }
        XCTAssertEqual(check(well.map { $0 == "toolkit needed" ? "toolkit there" : $0 })?.hasToolkit, true)
        XCTAssertEqual(check(well.map { $0.replacingOccurrences(of: " ok", with: " missing") })?.lacks, [.rosetta, .tools, .brew, .foreign])
        // Cut short, or a setup.sh that knows no --check: nothing is known, and nothing is taken for well.
        XCTAssertNil(check(well.dropLast()))
        XCTAssertNil(BuildCheck("error: usage: ./setup.sh [--wine arm64|rosetta]\n"))
        // The script says each of them so.
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../../../..").standardized.path
        let setup = try String(contentsOfFile: root + "/setup.sh", encoding: .utf8)
        for said in ["CHECK rosetta missing", "CHECK tools $(apples_tools)", "print licence", "print old", "CHECK brew missing", "CHECK space $need_gb $free_gb",
                     "CHECK toolkit there", "CHECK place foreign", "CHECK game running", "CHECK end"] { XCTAssertTrue(setup.contains(said), said) }
        // (And the engine's file has the name its installer looks for.)
        XCTAssertEqual(Engine.archive("$version", .arm64), "ZverDVD-engine-$version-arm64.tar.xz")
        XCTAssertTrue(try String(contentsOfFile: root + "/tools/macos/install-engine.sh", encoding: .utf8).contains("name=ZverDVD-engine-$version-$wine.tar.xz"))
    }

    /// What a setup was cut off from putting in place is put there, by the script itself.
    func testPutInPlace() throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../../../..").standardized.path
        ArmBuild.putInPlace(in: dir)
        guard Programs.run("/usr/bin/pgrep", ["-f", #"victory\.exe (run|translate) "#])?.status == 1 else { throw XCTSkip("a game runs on this Mac") }
        try put("tools/macos/setup-place.sh", Data(contentsOf: URL(fileURLWithPath: root + "/tools/macos/setup-place.sh")))
        try put("target/wine-arm64/bin/wine", Data("old".utf8))
        try put("target/wine-arm64.new/bin/wine", Data("new".utf8))
        try put("target/setup-place", Data("wine-arm64.new wine-arm64\n".utf8))
        ArmBuild.putInPlace(in: dir)
        XCTAssertEqual(fm.contents(atPath: dir + "/target/wine-arm64/bin/wine"), Data("new".utf8))
        for gone in ["wine-arm64.new", "wine-arm64.old", "setup-place"] { XCTAssertFalse(fm.fileExists(atPath: dir + "/target/" + gone), gone) }
    }

    func testTheToolkit() throws {
        XCTAssertEqual(Toolkit(path: "/a.dmg", said: "TOOLKIT ok 4.0 beta 4\n"), Toolkit(path: "/a.dmg", kind: .ok, version: "4.0 beta 4"))
        XCTAssertEqual(Toolkit(path: "/a.dmg", said: "TOOLKIT other \n"), Toolkit(path: "/a.dmg", kind: .other, version: ""))
        XCTAssertEqual(Toolkit(path: "/a.dmg", said: "TOOLKIT busy 4.0 beta 4\n")?.kind, .busy)
        XCTAssertNil(Toolkit(path: "/a.dmg", said: ""))
        for (n, name) in ["Game_Porting_Toolkit_4.0_beta_3.dmg", "Game_Porting_Toolkit_4.0_beta_4.dmg", "Game_Porting_Toolkit_5.dmg.crdownload", "Other.dmg"].enumerated() {
            try put(name)
            try fm.setAttributes([.modificationDate: Date(timeIntervalSince1970: Double(n) * 1000)], ofItemAtPath: dir + "/" + name)
        }
        XCTAssertEqual(Toolkit.files(in: dir), ["4", "3"].map { dir + "/Game_Porting_Toolkit_4.0_beta_\($0).dmg" })
    }

    func testTheShadersProgress() {
        XCTAssertEqual(ShaderProgress.share("forjavi-play: shaders: 120 of 300 containers (40%)"), 0.4)
        for line in ["forjavi-play: shaders: no further for 2 min, still at work", "forjavi-play: engine (40%)", ""] { XCTAssertNil(ShaderProgress.share(line), line) }
        XCTAssertTrue(ShaderProgress.ends("forjavi-play: translate ahead: skipped after 3 s; the game translates the rest as it goes"))
    }

    /// The script's own words are the ones looked for here.
    func testTheScriptsSaySo() throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../../../..").standardized.path
        let play = try String(contentsOfFile: root + "/tools/macos/forjavi-play.sh", encoding: .utf8)
        XCTAssertTrue(play.contains(#"echo "forjavi-play: shaders: $now""#) && play.contains("containers ([0-9]*%)"))
        XCTAssertTrue(play.contains(#"echo "forjavi-play: translating the shaders before the first start"#))
        XCTAssertTrue(play.contains(#"echo "forjavi-play: translate ahead: $verdict""#))
        let install = try String(contentsOfFile: root + "/tools/macos/install-engine.sh", encoding: .utf8)
        for said in [#"echo "STEP $1 5 $2""#, #"echo "PROGRESS $(("#, #"echo "ERROR $1""#, #"echo "READY $version $wine""#, #"echo "TOOLKIT $kind "#] { XCTAssertTrue(install.contains(said), said) }
        // The one address is the app's, of this version's release; the script has none.
        XCTAssertEqual(Release.engineAddress, "https://github.com/Animacustoms/ZverDVD/releases/download/zverdvd-v" + Release.version)
        XCTAssertFalse(install.contains("https://"))
    }

    /// What is copied for us names neither the home folder nor the account.
    func testTheReportHidesTheHomeFolder() {
        let log = "a /Users/petya/Library/x\nZ:\\Users\\petya\\Games\\y\n/private/var/petya/z\nplain"
        let text = SetupReport.text(version: "0.6.0", mac: "Apple M1", wine: .arm64, error: "start", log: log, home: "/Users/petya")
        XCTAssertFalse(text.lowercased().contains("petya"), text)
        for part in ["~/Library/x", "~\\Games\\y", "plain", "Error: start", "Wine: arm64"] { XCTAssertTrue(text.contains(part), part) }
        XCTAssertEqual(SetupReport.hiding("/", in: "a/b"), "a/b")
    }

    /// The saves a player has, when a new engine comes: named where they are, never touched. Nothing before; saves before; a
    /// folder chosen by hand; saves beside the new engine already.
    func testTheSavesOfBefore() throws {
        try put("old/1/saves/user/a"); try put("empty/1/saves/.keep"); try put("new/1/saves/user/b")
        let (old, new, none) = (dir + "/old", dir + "/new", dir + "/none")
        XCTAssertNil(DataFolder.keep(chosen: "", earlier: nil, new: none))
        XCTAssertNil(DataFolder.keep(chosen: "", earlier: dir + "/empty", new: none))
        XCTAssertEqual(DataFolder.keep(chosen: "", earlier: old, new: none), old)
        XCTAssertNil(DataFolder.keep(chosen: "/mine", earlier: old, new: none))
        XCTAssertNil(DataFolder.keep(chosen: "", earlier: old, new: new))
        XCTAssertNil(DataFolder.keep(chosen: "", earlier: old, new: old))
        // Told of as long as they are there, also once the new folder has saves; not where a folder was chosen.
        let other = { (chosen: String, earlier: String?, new: String) in DataFolder.other(chosen: chosen, earlier: earlier, new: new).map { "\($0.folder) \($0.count)" } }
        XCTAssertEqual([other("", old, new), other("", old, none)], [old + " 1", old + " 1"])
        XCTAssertEqual([other("/mine", old, new), other("", nil, new), other("", old, old), other("", dir + "/empty", new)], [nil, nil, nil, nil])
        XCTAssertEqual(DataFolder.saves(in: old), 1)
        XCTAssertFalse(fm.fileExists(atPath: none))
    }

    /// The headers of a Windows program for a processor (0x8664: x86-64).
    private func program(_ machine: UInt16, size: Int = 512) -> Data {
        var d = Data(count: max(size, 128))
        (d[0], d[1], d[0x3c]) = (0x4d, 0x5a, 0x40)
        d.replaceSubrange(0x40..<0x46, with: [0x50, 0x45, 0, 0, UInt8(machine & 255), UInt8(machine >> 8)])
        return d
    }

    /// The game's folder against its own list, and archives that were not copied to their end. What a mod changes is not told of.
    func testTheGamesFiles() throws {
        let exe = dir + "/game/game.exe"
        let archive = Data("RPF".utf8) + Data(repeating: 7, count: 100_000)
        let look = { GameFiles.look(beside: exe) }
        XCTAssertNil(look(), "no such program")
        try put("game/game.exe", program(0x8664))
        XCTAssertEqual(look(), GameFiles(), "neither a list nor archives: nothing to tell")
        try put("game/layout_a.xml", Data(#"""
        <Package><Chunk Id="1000">
          <FileGroup DestinationPath="\" Include="picture.png" />
          <FileGroup DestinationPath="\" Include="Big.rpf" />
          <FileGroup DestinationPath="\extra\one\" Include="one.rpf" />
          <FileGroup DestinationPath="\sets\" Include="set.ttpf" />
          <FileGroup DestinationPath="\..\" Include="outside.rpf" />
          <FileGroup DestinationPath="\" Include="*.rpf" />
        </Chunk></Package>
        """#.utf8))
        XCTAssertEqual(look()?.missing, ["Big.rpf", "extra/one/one.rpf", "sets/set.ttpf"])
        // Another case of the letters is the same file; a set of textures may have any length but none.
        try put("game/big.RPF", archive); try put("game/extra/One/one.rpf", archive); try put("game/sets/set.ttpf", Data(count: 64 << 10))
        XCTAssertEqual(look(), GameFiles())
        // A mod: another length, other bytes, an archive the list has not.
        try put("game/big.RPF", Data("RPF".utf8) + Data(repeating: 9, count: 71_234)); try put("game/mods.rpf", Data())
        XCTAssertEqual(look(), GameFiles())
        // Not to the end: empty, room without its beginning, room without its end, a copy broken off at a block.
        for broken in [Data(), Data(count: 4) + archive, archive + Data(count: 1_100_001), Data(repeating: 7, count: 3 * 64 << 10)] {
            try put("game/big.RPF", broken)
            XCTAssertEqual(look(), GameFiles(cut: ["Big.rpf"]), "\(broken.count)")
        }
        // Zeros at the end, yet not only: some archives may be padded.
        try put("game/big.RPF", archive + Data(count: 5000))
        XCTAssertEqual(look(), GameFiles())
        try put("game/sets/set.ttpf", Data())
        XCTAssertEqual(look(), GameFiles(cut: ["sets/set.ttpf"]))
        // A link to a disk that is not there.
        try fm.removeItem(atPath: dir + "/game/extra/One/one.rpf")
        try fm.createSymbolicLink(atPath: dir + "/game/extra/One/one.rpf", withDestinationPath: "/Volumes/not there/one.rpf")
        XCTAssertEqual(look(), GameFiles(missing: ["extra/one/one.rpf"], cut: ["sets/set.ttpf"]))
        // Two lists: neither is gone by, only what is there is looked at.
        try put("game/layout_b.xml", Data("<Package/>".utf8))
        XCTAssertEqual(look(), GameFiles(cut: ["mods.rpf"]))
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: dir + "/game/big.RPF")), archive + Data(count: 5000), "only read")
    }

    func testFindingTheGame() throws {
        XCTAssertEqual(GameFinder.look(at: dir + "/none"), .unreadable)
        XCTAssertEqual(GameFinder.look(at: dir), .nothing)
        try put("game/setup.exe", Data("text".utf8))
        XCTAssertEqual(GameFinder.look(at: dir), .notAProgram)
        try put("game/small.exe", program(0x8664))
        try put("game/old.exe", program(0x14c, size: 9000))
        try put("game/bin/big.exe", program(0x8664, size: 5000))
        XCTAssertEqual(GameFinder.look(at: dir), .found(dir + "/game/bin/big.exe"))
        try put("game/a/b/c/deep.exe", program(0x8664, size: 9000))
        XCTAssertEqual(GameFinder.look(at: dir), .found(dir + "/game/bin/big.exe"), "too deep to be it")
        try put("game/MicrosoftGame.config", Data(#"<Game><ExecutableList><Executable Name="small.exe" Id="Game"/><Executable Name="..\up.exe"/></ExecutableList></Game>"#.utf8))
        XCTAssertEqual(GameFinder.look(at: dir + "/game"), .found(dir + "/game/small.exe"))
        XCTAssertEqual(GameFinder.look(at: dir + "/game/bin/big.exe"), .found(dir + "/game/bin/big.exe"))
        XCTAssertEqual(GameFinder.look(at: dir + "/game/setup.exe"), .notAProgram)
        XCTAssertEqual(GameFinder.look(at: dir + "/game/MicrosoftGame.config"), .nothing)
    }
}
