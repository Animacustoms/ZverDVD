import AppKit
import ZverCore
import Foundation
import Observation

/// Setup: what a Mac lacks for the first drive, step by step, without Terminal. The work itself is install-engine.sh's; here
/// is what is shown of it. Offered only where there is an engine to be had (`source`).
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

    init(model: LauncherModel) {
        self.model = model
        // An installing that goes on ends with the app: nothing is half done by it, the script puts the engine in its place last.
        ending = NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { [weak self] _ in
            self?.process?.terminate()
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
    static var logFile: String { Engine.logs() + "/setup.log" }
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

    /// From Folders: the ready-made engine for someone who plays from a checkout, which stays as it is.
    func openByHand() {
        guard Self.source != nil else { return }
        (open, updating, step, install, progress) = (true, false, .mac, .idle, EngineProgress())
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
        Task { @MainActor in
            take(await inside(path) ?? Toolkit(path: path, kind: .broken, version: ""))
        }
    }

    private func take(_ found: Toolkit) {
        toolkit = found
        guard found.kind == .ok, step == .toolkit else { return }
        step = .engine
        startInstall()
    }

    /// What is in the file, by the script's word.
    @MainActor
    private func inside(_ path: String) async -> Toolkit? {
        let facts = try? FileManager.default.attributesOfItem(atPath: path)
        let key = "\(path)|\(facts?[.size] ?? 0)|\(facts?[.modificationDate] ?? "")"
        if let known = looked[key] { return known }
        guard let script = Self.script else { return nil }
        let said = await Self.output(of: script, ["--look", path, "--wine", Self.wine.rawValue])
        let found = Toolkit(path: path, said: said)
        looked[key] = found
        return found
    }

    private static func output(of script: String, _ arguments: [String]) async -> String {
        await withCheckedContinuation { done in
            DispatchQueue.global(qos: .userInitiated).async {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: "/bin/bash")
                p.arguments = [script] + arguments
                p.environment = Self.environment
                let pipe = Pipe()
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

    var canPause: Bool { install == .running && progress.step <= 1 }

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
        install = .running
        stopping = false
        log = ""
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/bash")
        p.arguments = [script, "--to", Engine.folder(), "--version", Release.version, "--wine", Self.wine.rawValue,
                       "--wine-folder", Engine.prefix(Self.wine), "--dmg", toolkit.path, "--from", source]
        p.environment = Self.environment
        let pipe = Pipe()
        p.standardOutput = pipe
        p.standardError = pipe
        try? FileManager.default.createDirectory(atPath: Engine.logs(), withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: Self.logFile, contents: nil)
        let file = FileHandle(forWritingAtPath: Self.logFile)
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
        awake.map(ProcessInfo.processInfo.endActivity)
        awake = nil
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

    // MARK: The game, and the end

    /// For someone who has a build of their own: the launcher plays from it, and nothing is installed.
    func take(build folder: String) {
        notABuild = !ScriptProfile.isCheckout(folder)
        guard !notABuild else { return }
        model.settings.repoRoot = folder
        model.reloadCatalog()
        close()
    }

    func take(game path: String) {
        let found = GameFinder.look(at: path)
        guard case .found(let exe) = found else { gameTrouble = found; return }
        gameTrouble = nil
        model.settings.exePath = exe
        step = .ready
    }

    func close() { (open, updating) = (false, false) }

    /// Starts the game, with its shaders prepared before it or without.
    func play(preparing: Bool) {
        close()
        if preparing { model.prepareAndPlay() } else { model.play() }
    }

    // MARK: When it fails

    func showLog() { NSWorkspace.shared.open(URL(fileURLWithPath: Self.logFile)) }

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
    func pretend(_ step: Step, updating: Bool = false, check: MacCheck? = nil, toolkit: Toolkit? = nil, progress: EngineProgress = EngineProgress(), install: Install = .idle) {
        (open, self.step, self.updating, self.check, self.toolkit, self.progress, self.install) = (true, step, updating, check, toolkit, progress, install)
    }
}
