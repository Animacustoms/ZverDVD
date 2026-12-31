import AppKit
import Darwin
import ZverCore
import Foundation
import Observation

/// Setup: what a Mac lacks for the first drive, step by step, without Terminal. The work itself is install-engine.sh's; here
/// is what is shown of it. Offered only where there is an engine to be had (`source`). The same window builds in the folder
/// that is played from ("Build for ARM"): there ./setup.sh does the work (`building`).
@Observable
final class SetupModel {
    enum Step: Int, CaseIterable { case mac, toolkit, engine, game, ready }
    enum Install: Equatable {
        case idle, running, paused
        /// The script's word (`EngineProgress.error`).
        case failed(String)
    }

    /// What the first step looked at.
    struct MacCheck: Equatable {
        var macOS: String
        var systemOK: Bool
        var freeGB: Int?
        /// nil: this Mac does not need it (the ARM64 Wine has Apple's translator with it).
        var rosetta: Bool?
        var spaceOK: Bool { (freeGB ?? .max) >= 4 }
        var ok: Bool { systemOK && spaceOK && rosetta != false }
    }

    var open = false
    /// A newer engine for one that is there: one page before the engine's step, and none after.
    var updating = false
    /// ./setup.sh of the folder that is played from is at work here, or is to be, or ended with an error.
    var building = false
    var buildCheck: BuildCheck?
    /// That folder's setup.sh does not know this window: the sources are older.
    var tooOld = false
    /// A ready-made engine is really at the release's address: then it is offered beside the building.
    var engineIsOut = false
    /// When the building began.
    var began: Date?
    /// It stands still while the game runs, and goes on by itself.
    var frozen = false
    var step = Step.mac
    var check: MacCheck?
    var toolkit: Toolkit?
    var progress = EngineProgress()
    var install = Install.idle
    var gameTrouble: GameFinder.Result?
    /// The folder chosen as a build of one's own is none.
    var notABuild = false
    /// The Rosetta window was asked for, so its absence is looked at again by itself.
    var askedForRosetta = false

    @ObservationIgnored private unowned let model: LauncherModel
    @ObservationIgnored private var process: Process?
    @ObservationIgnored private var stopping = false
    @ObservationIgnored private var log = ""
    @ObservationIgnored private var looked: [String: Toolkit] = [:]
    @ObservationIgnored private var awake: NSObjectProtocol?
    @ObservationIgnored private var ending: NSObjectProtocol?
    /// The checkout that is built in: another may be chosen meanwhile.
    @ObservationIgnored private var root = ""
    @ObservationIgnored private var checking = false
    @ObservationIgnored private var aside = false

    init(model: LauncherModel) {
        self.model = model
        // An installing that goes on ends with the app: nothing is half done by it, the script puts the engine in its place last.
        ending = NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { [weak self] _ in
            self?.stopAll()
        }
    }

    deinit { ending.map(NotificationCenter.default.removeObserver) }

    /// Where the engine comes from; nil: there is none for this Mac, and then there is no Setup at all.
    static let source = address(named: Snapshot.argument("--engine-from"), wine: wine)
    /// (The release has the one for macOS 27 and newer alone.)
    static func address(named: String?, wine: Engine.Kind) -> String? {
        guard let from = named ?? (wine == .arm64 ? Release.engineAddress : nil), !from.isEmpty else { return nil }
        return from.contains("://") ? from : URL(fileURLWithPath: from).absoluteString
    }
    static let wine = Engine.Kind(macOS: ProcessInfo.processInfo.operatingSystemVersion.majorVersion)
    /// (Another in the tests.)
    @ObservationIgnored var logFile = Engine.logs() + "/setup.log"
    /// Apple's page of the toolkits; one signs in there.
    static let applesPage = URL(string: "https://developer.apple.com/download/all/?q=game%20porting%20toolkit")!

    /// At the launcher's start: opened where there is nothing to play with, or where the engine is older than this launcher.
    /// A checkout someone built is never replaced, nor spoken of here.
    func begin() {
        guard Self.source != nil else { return }
        if let engine = model.engine {
            guard Engine.isOlder(engine.version, than: Release.version) else {
                if model.settings.exePath.isEmpty { (open, step) = (true, .game) }
                return
            }
            (open, updating, step) = (true, true, .engine)
        } else if model.repo.isEmpty {
            (open, step) = (true, .mac)
            look()
        }
    }

    /// Whether a ready-made engine is offered: there is one for this Mac, and it is not older than one that is installed.
    static var offersEngine: Bool { source != nil && Engine.mayInstall(Release.version, in: Engine.folder()) }

    /// From Folders: the ready-made engine for someone who plays from a checkout, which stays as it is.
    func openByHand() {
        guard Self.offersEngine, process == nil else { return }
        (open, updating, building, step, install, progress) = (true, false, false, .mac, .idle, EngineProgress())
        look()
    }

    // MARK: The Mac

    /// Looks at the Mac (again).
    func look() {
        let v = ProcessInfo.processInfo.operatingSystemVersion
        let free = (try? URL(fileURLWithPath: NSHomeDirectory()).resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]))?
            .volumeAvailableCapacityForImportantUsage
        check = MacCheck(macOS: "\(v.majorVersion).\(v.minorVersion)", systemOK: v.majorVersion >= 15, freeGB: free.map { Int($0 >> 30) },
                         rosetta: Self.wine == .arm64 ? nil : Self.hasRosetta())
    }

    static func hasRosetta() -> Bool {
        Programs.run("/usr/bin/arch", ["-x86_64", "/usr/bin/true"])?.status == 0
    }

    /// Opens a program for Intel that does nothing: macOS itself then offers to install Rosetta 2, with Apple's licence and its
    /// own window for the password. (Apple's article 102527. Nothing is agreed to here for anyone.)
    func installRosetta() {
        guard let app = Bundle.main.url(forResource: "ZverDVD Rosetta Check", withExtension: "app") else { return }
        askedForRosetta = true
        NSWorkspace.shared.openApplication(at: app, configuration: NSWorkspace.OpenConfiguration())
    }

    // MARK: Apple's toolkit

    /// Looks through Downloads once; a file that was looked into is not opened again unless it changed. The page calls this every
    /// two seconds while it is shown.
    @MainActor
    func lookForToolkit() async {
        let folder = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first?.path ?? NSHomeDirectory() + "/Downloads"
        var best: Toolkit?
        for path in Toolkit.files(in: folder) {
            guard let found = await inside(path) else { continue }
            if found.kind == .ok { best = found; break }
            if best == nil { best = found }
        }
        guard open, step == .toolkit, !Task.isCancelled else { return }
        if let best { take(best) }
    }

    /// A .dmg the player chose, wherever it is.
    func choose(toolkit path: String) {
        // (One the script would not have is looked into anew: the player means it.)
        looked[Self.name(of: path)] = nil
        Task { @MainActor in
            take(await inside(path) ?? Toolkit(path: path, kind: .broken, version: ""))
        }
    }

    /// The script would not have the toolkit it was given.
    var toolkitRefused: Bool { if case .failed(let word) = install { ["toolkit", "toolkit_old"].contains(word) } else { false } }

    /// Back to the toolkit's page, for another one. The refused file still lies in Downloads: it is not taken again by itself, or the
    /// same would fail over and over; the page says what is wrong with it.
    func chooseAnotherToolkit() {
        if toolkitRefused, let toolkit {
            looked[Self.name(of: toolkit.path)] = Toolkit(path: toolkit.path, kind: install == .failed("toolkit_old") ? .old : .broken, version: toolkit.version)
        }
        (toolkit, install, step) = (nil, .idle, .toolkit)
    }

    private func take(_ found: Toolkit) {
        toolkit = found
        guard found.kind == .ok, step == .toolkit else { return }
        step = .engine
        if building { startBuild() } else { startInstall() }
    }

    /// The file as it is now: another under the same name is another.
    private static func name(of path: String) -> String {
        let facts = try? FileManager.default.attributesOfItem(atPath: path)
        return "\(path)|\(facts?[.size] ?? 0)|\(facts?[.modificationDate] ?? "")"
    }

    /// What is in the file, by the script's word.
    @MainActor
    func inside(_ path: String) async -> Toolkit? {
        let key = Self.name(of: path)
        if let known = looked[key] { return known }
        guard let script = Self.script else { return nil }
        let said = await Self.output(of: "/bin/bash", [script, "--look", path, "--wine", Self.wine.rawValue])
        let found = Toolkit(path: path, said: said)
        // (Looked at again: macOS may open it the next time.)
        if found?.kind != .busy { looked[key] = found }
        return found
    }

    private static func output(of program: String, _ arguments: [String]) async -> String {
        await withCheckedContinuation { done in
            DispatchQueue.global(qos: .userInitiated).async {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: program)
                p.arguments = arguments
                p.environment = Self.environment
                let pipe = Pipe()
                p.standardInput = FileHandle.nullDevice
                p.standardOutput = pipe
                p.standardError = FileHandle.nullDevice
                guard (try? p.run()) != nil else { return done.resume(returning: "") }
                let data = pipe.fileHandleForReading.readDataToEndOfFile()
                p.waitUntilExit()
                done.resume(returning: String(decoding: data, as: UTF8.self))
            }
        }
    }

    // MARK: The engine

    /// install-engine.sh of the app itself; where it is run from the sources, theirs.
    static var script: String? {
        if let own = Bundle.main.path(forResource: "install-engine", ofType: "sh") { return own }
        guard let root = LauncherModel.findRepo() else { return nil }
        let there = root + "/tools/macos/install-engine.sh"
        return FileManager.default.fileExists(atPath: there) ? there : nil
    }

    private static var environment: [String: String] {
        let own = ProcessInfo.processInfo.environment.filter { ["HOME", "USER", "LOGNAME", "TMPDIR", "LANG"].contains($0.key) }
        return own.merging(["PATH": "/usr/bin:/bin:/usr/sbin:/sbin"]) { $1 }
    }

    var canPause: Bool { !building && install == .running && progress.step <= 1 }

    /// Starts the installing, or goes on with it.
    func startInstall() {
        guard process == nil, let source = Self.source else { return }
        // (An update needs the toolkit again: the new engine comes without Apple's files.)
        guard let toolkit, toolkit.kind == .ok else { step = .toolkit; return }
        guard let script = Self.script else { install = .failed("script"); return }
        // What was downloaded stays shown when a stopped download is gone on with.
        let had = progress.percent
        progress = EngineProgress()
        progress.percent = had
        run("/bin/bash", [script, "--to", Engine.folder(), "--version", Release.version, "--wine", Self.wine.rawValue,
                          "--wine-folder", Engine.prefix(Self.wine), "--dmg", toolkit.path, "--from", source], Self.environment)
    }

    /// Runs the script that does the work: its lines are shown as they come, and are in the log.
    private func run(_ program: String, _ arguments: [String], _ environment: [String: String]) {
        install = .running
        stopping = false
        log = ""
        let p = Process()
        p.executableURL = URL(fileURLWithPath: program)
        p.arguments = arguments
        p.environment = environment
        let pipe = Pipe()
        // (Nothing it calls may wait for an answer that nobody can give.)
        p.standardInput = FileHandle.nullDevice
        p.standardOutput = pipe
        p.standardError = pipe
        try? FileManager.default.createDirectory(atPath: (logFile as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: logFile, contents: nil)
        let file = FileHandle(forWritingAtPath: logFile)
        do {
            try p.run()
        } catch {
            install = .failed("script")
            return
        }
        process = p
        awake = ProcessInfo.processInfo.beginActivity(options: [.userInitiated, .idleSystemSleepDisabled], reason: "Installing the engine")
        // Read to its end on a thread of its own, so that the last lines are here before the end is told.
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            var rest = Data()
            while true {
                let data = pipe.fileHandleForReading.availableData
                if data.isEmpty { break }
                try? file?.write(contentsOf: data)
                rest.append(data)
                var lines: [String] = []
                while let end = rest.firstIndex(of: 0x0a) {
                    lines.append(String(decoding: rest[rest.startIndex..<end], as: UTF8.self))
                    rest = Data(rest[rest.index(after: end)...])
                }
                let whole = lines
                DispatchQueue.main.async { self?.read(whole) }
            }
            p.waitUntilExit()
            try? file?.close()
            let status = p.terminationStatus
            DispatchQueue.main.async { self?.ended(status) }
        }
    }

    private func read(_ lines: [String]) {
        for line in lines {
            progress.read(line)
            if !line.hasPrefix("PROGRESS ") { log += line + "\n" }
        }
        if log.count > 200_000 { log = String(log.suffix(100_000)) }
    }

    private func ended(_ status: Int32) {
        guard process != nil else { return }
        process = nil
        endWatch()
        awake.map(ProcessInfo.processInfo.endActivity)
        awake = nil
        if building { return builtOrNot(status) }
        if status == 0, progress.ready {
            install = .idle
            finished()
        } else if stopping {
            install = .paused
        } else {
            install = .failed(progress.error ?? "unknown")
        }
    }

    /// Stops the download; what is here of it stays, and "Continue" goes on from there.
    func pause() {
        guard canPause, let process else { return }
        stopping = true
        process.terminate()
    }

    /// The engine is in its place: the launcher plays with it from here on. Saves a run used until now are named, not copied.
    private func finished() {
        let earlier = model.repo.isEmpty || model.engine != nil ? nil : model.dataFolder
        // (A Wine folder chosen for the Wine of before is not this one's: it stays where it is, and its saves are named below.)
        if model.engine == nil { model.settings.winePrefix = "" }
        model.settings.repoRoot = Engine.folder()
        model.reloadCatalog(lastData: earlier)
        if updating { close() } else { step = model.settings.exePath.isEmpty ? .game : .ready }
    }

    // MARK: Building it here

    /// "Build for ARM": in the folder that is played from. One that is under way, or ended with an error, is shown.
    func openBuild() {
        open = true
        guard process == nil, !building || install == .idle else { return }
        root = model.repo
        (updating, building, step, install, buildCheck, tooOld, aside, notABuild) = (false, true, .mac, .idle, nil, false, false, false)
        progress = EngineProgress(steps: 6)
        lookForBuilding()
        lookForEngine()
    }

    private var buildWine: Engine.Kind { Engine.Kind(macOS: model.macOS) }

    /// What the Mac lacks for it, by the script's own words. It changes nothing.
    func lookForBuilding() {
        guard building, !checking, !root.isEmpty else { return }
        checking = true
        let script = root + "/" + ArmBuild.script, wine = buildWine.rawValue
        Task { @MainActor in
            // (The word for this window comes first: a setup.sh that does not know it ends with its usage, and builds nothing.)
            let found = BuildCheck(await Self.output(of: "/bin/zsh", [script, "--check", "--wine", wine]))
            checking = false
            guard building, step == .mac else { return }
            (buildCheck, tooOld) = (found, found == nil)
        }
    }

    /// Asks the release's address whether the ready-made engine is there: only then it is offered.
    private func lookForEngine() {
        guard Snapshot.folder == nil, !model.snapshotMode, buildWine == .arm64, Self.offersEngine, let source = Self.source, !engineIsOut else { return }
        let file = source + "/" + Engine.archive(Release.version, .arm64) + ".sha256"
        DispatchQueue.global(qos: .utility).async {
            let there = Programs.run("/usr/bin/curl", ["-q", "--proto", "=https,file", "--proto-redir", "=https", "-fsSLI", "--max-time", "15", "-o", "/dev/null", file], limit: 20)?.status == 0
            DispatchQueue.main.async { self.engineIsOut = there }
        }
    }

    /// The Mac has all of it: Apple's toolkit next, if it is needed, or the building itself.
    func goOn(aside: Bool = false) {
        self.aside = aside
        step = buildCheck?.hasToolkit == true || toolkit?.kind == .ok ? .engine : .toolkit
        if step == .engine { startBuild() }
    }

    /// Starts the building, or goes on with it: what is made already is not made again.
    func startBuild() {
        guard building, process == nil, !root.isEmpty else { return }
        guard !model.running else { install = .failed("running"); return }
        progress = EngineProgress(steps: 6)
        (began, frozen) = (Date(), false)
        var given = Self.environment
        if let toolkit, toolkit.kind == .ok { given["GPTK_DMG"] = toolkit.path }
        run("/bin/zsh", [root + "/" + ArmBuild.script, "--app"] + (aside ? ["--aside"] : []) + ["--wine", buildWine.rawValue], given)
    }

    /// Words of the script that the first page has a key for.
    static let asked = Set(BuildCheck.Lack.allCases.map(\.rawValue)).subtracting(["running"])

    private func builtOrNot(_ status: Int32) {
        frozen = false
        if status == 0, progress.ready {
            install = .idle
            // (The ARM64 Wine has a folder of its own: saves of before are named in it, where they are.)
            if root == model.repo { model.reloadCatalog() }
            if model.settings.exePath.isEmpty { step = .game } else { endBuilding() }
        } else if stopping {
            install = .idle
            endBuilding()
        } else {
            let word = progress.error ?? "unknown"
            if Self.asked.contains(word) {
                (install, step, buildCheck) = (.idle, .mac, nil)
                lookForBuilding()
            } else {
                install = .failed(word)
            }
        }
    }

    func endBuilding() {
        if building, process == nil { (building, open, step) = (false, false, .mac) } else { open = false }
    }

    /// Ends the building, with all it has started. What is played with is as it was, and what is made already is used the next time.
    func stopBuild() {
        guard building, process != nil else { return endBuilding() }
        stopping = true
        stopAll()
    }

    /// The building must not take the game's processor: it stands still while one runs. (The game's own doing: `LauncherModel.start`.)
    func freeze(_ on: Bool) {
        guard building, install == .running, frozen != on else { return }
        if on { guard keepWatch() else { return } }
        tell(on ? SIGSTOP : SIGCONT)
        frozen = on
        if !on { endWatch() }
    }

    /// Beside a building that stands still: if ZverDVD ends without a word (a crash, a kill), nobody else would let it go on, and it
    /// would hold its lock until the Mac is started anew. This one waits at a pipe, whose other end is ZverDVD's alone and goes with
    /// it, and then ends the building as Cancel does. Without it nothing is stopped.
    var watch: (program: Process, line: Pipe)?

    private func keepWatch() -> Bool {
        guard watch == nil, let whom else { return watch != nil }
        let p = Process(), line = Pipe()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        // (The signals in this order: one that stands still takes the first when it goes on.)
        p.arguments = ["-c", #"read -r _; kill -TERM -- "$1"; kill -CONT -- "$1""#, "watch", "\(whom)"]
        p.standardInput = line
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        guard (try? p.run()) != nil else { return false }
        watch = (p, line)
        return true
    }

    /// (Before the pipe is closed, else it would do its work.)
    private func endWatch() {
        watch?.program.terminate()
        watch = nil
    }

    /// Whether the new build is being tried right now: a game started beside it would wait for its Wine, and then not start.
    var tries: Bool { building && install == .running && progress.step >= 6 }

    private func stopAll() {
        guard building else { process?.terminate(); return }
        tell(SIGTERM)
        // (One that stands still takes it only when it goes on.)
        tell(SIGCONT)
    }

    /// To the script and all it has started: a program started here is the first of a group of its own.
    private func tell(_ signal: Int32) {
        if let whom { kill(whom, signal) }
    }

    /// As `kill` takes it: below 0, a group.
    private var whom: pid_t? {
        guard let process, process.isRunning else { return nil }
        let pid = process.processIdentifier
        return getpgid(pid) == pid ? -pid : pid
    }

    /// What macOS or the player has to do for a building, each in a window of theirs.
    func see(to lack: BuildCheck.Lack) {
        func page(_ address: String) { if let url = URL(string: address) { NSWorkspace.shared.open(url) } }
        switch lack {
        case .space: page("x-apple.systempreferences:com.apple.settings.Storage")
        case .rosetta: installRosetta()
        case .tools: _ = Programs.run("/usr/bin/xcode-select", ["--install"])
        case .licence:
            if let xcode = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.dt.Xcode") {
                NSWorkspace.shared.openApplication(at: xcode, configuration: NSWorkspace.OpenConfiguration())
            }
        case .toolsOld: page("x-apple.systempreferences:com.apple.Software-Update-Settings.extension")
        // (Its own installer, a .pkg: no Terminal.)
        case .brew: page("https://github.com/Homebrew/brew/releases/latest")
        case .foreign: goOn(aside: true)
        case .running: lookForBuilding()
        }
    }

    // MARK: The game, and the end

    /// For someone who has a build of their own: the launcher plays from it, and nothing is installed. Chosen in place of a folder that
    /// was too old to build in, it is the one that is built in, if it is not built yet.
    func take(build folder: String) {
        notABuild = !ScriptProfile.isCheckout(folder)
        guard !notABuild else { return }
        let building = tooOld && building
        model.settings.repoRoot = folder
        model.reloadCatalog()
        close()
        if building, model.offersBuild, model.lacksBuild || !ArmBuild.isReady(in: model.repo) { openBuild() }
    }

    func take(game path: String) {
        let found = GameFinder.look(at: path)
        guard case .found(let exe) = found else { gameTrouble = found; return }
        gameTrouble = nil
        model.settings.exePath = exe
        if building { endBuilding() } else { step = .ready }
    }

    func close() {
        if building, process == nil, install == .idle { building = false }
        (open, updating) = (false, false)
    }

    /// Starts the game, with its shaders prepared before it or without.
    func play(preparing: Bool) {
        close()
        if preparing { model.prepareAndPlay() } else { model.play() }
    }

    // MARK: When it fails

    func showLog() { NSWorkspace.shared.open(URL(fileURLWithPath: logFile)) }

    var details: String {
        guard case .failed(let word) = install else { return "" }
        let gib = model.mac.memoryBytes / 1_073_741_824
        return SetupReport.text(version: Release.version, mac: "\(model.mac.chip), \(gib) GB, \(model.mac.macOS)", wine: Self.wine, error: word, log: log)
    }

    func copyDetails() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(details, forType: .string)
    }

    /// For the pictures and the tests: a state made up, nothing started.
    func pretend(_ step: Step, updating: Bool = false, check: MacCheck? = nil, toolkit: Toolkit? = nil, progress: EngineProgress = EngineProgress(), install: Install = .idle, building: BuildCheck? = nil) {
        (self.building, buildCheck, tooOld) = (building != nil, building, false)
        (open, self.step, self.updating, self.check, self.toolkit, self.progress, self.install) = (true, step, updating, check, toolkit, progress, install)
    }
}
