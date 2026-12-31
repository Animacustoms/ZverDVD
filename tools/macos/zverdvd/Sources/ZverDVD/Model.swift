import AppKit
import ZverCore
import Foundation
import Observation
import UniformTypeIdentifiers

struct Check: Identifiable {
    var id: String { name }
    var name: String
    var ok: Bool
    var detail: String
    /// A failed check that does not stop the run.
    var warning: Bool = false
}

struct Warning: Identifiable, Hashable {
    var id: String { message }
    var message: String
    var info: Bool = false
}

@Observable
final class LauncherModel {
    var settings: Settings { didSet { if !snapshotMode, settings != oldValue { settings.save() } } }
    let mac = MacInfo.collect()
    var catalog: Catalog?
    var catalogURL: URL?
    /// What each switch does, in a line (`About`).
    private(set) var about: [String: LText] = [:]
    var catalogError: String?
    /// The profiles of the checkout by name, from the lists the launch script reads too
    /// (tools/macos/profile-zverdvd.txt and profile-zverdvd_eco.txt).
    var scripts: [String: ScriptProfile] = [:]
    /// The profile a run gets: the one chosen, or zverdvd where the checkout has no zverdvd_eco (the window shows
    /// this one, so what is shown is what runs).
    var profile: String {
        if settings.playNow { return playSmall ? ScriptProfile.ecoName : ScriptProfile.name }
        return settings.profile == ScriptProfile.ecoName && hasEco ? ScriptProfile.ecoName : ScriptProfile.name
    }
    /// The mode shown and run. Choosing one changes nothing of what is set in another.
    var mode: PlayMode {
        get { settings.playNow ? .play : !isEco ? (settings.ultra || qualityList == nil ? .ultra : .max) : .speed }
        set { if level.offer.modes.contains(newValue) { set(newValue, byHand: false) } }
    }
    /// (The sizes belong to the mode: another of the three begins with its own. "Balanced" leaves them, for the way back.)
    private func set(_ mode: PlayMode, byHand: Bool) {
        settings.playNow = mode == .play
        if mode != .play {
            if (settings.profile, settings.speed, settings.ultra) != (mode.profile, mode == .speed, mode == .ultra) {
                (settings.output, settings.uiSize, settings.renderSize) = ("", "", "")
            }
            (settings.profile, settings.speed, settings.ultra) = (mode.profile, mode == .speed, mode == .ultra)
        }
        settings.modeByHand = byHand && mode != .play
    }
    /// Whether the checkout has what the mode is made of.
    func has(_ mode: PlayMode) -> Bool { mode.profile == ScriptProfile.name ? mode != .max || qualityList != nil : hasEco && (mode != .speed || speedList != nil) }
    /// Choosing in Advanced: any mode on any Mac, and it is kept.
    func chooseByHand(_ mode: PlayMode) { set(mode, byHand: true) }
    /// Whether the run differs from what the main window shows: a mode it does not offer here, or, in the three with settings, something
    /// set in Advanced alone. (Not the DualSense: that is what the player holds.)
    var hasOwnSettings: Bool {
        guard !settings.playNow else { return false }
        let (s, plain, parts) = (settings, ZverCore.Settings(), level.offer.parts)
        // (A size left empty is passed as this one.)
        let size = { [scriptOutput] (chosen: String) in chosen.isEmpty ? scriptOutput : chosen }
        return !level.offer.modes.contains(mode) || !s.flags.isEmpty || s.consoleTold != plain.consoleTold || s.mipDrop != plain.mipDrop
            || s.timeStep != plain.timeStep || size(s.uiSize) != size(s.output) || (!parts.contains(.output) && size(s.output) != size(""))
            || (!parts.contains(.render) && !s.renderSize.isEmpty)
    }
    /// The way back in one press. What was set stays saved, for Advanced.
    func leaveOwnSettings() { set(.play, byHand: false) }
    /// The list of "Balanced" (`PlayNow.listPath`); nil: none was found.
    var playList: [String: String]?
    /// Those of "Quality" (`PlayNow.qualityPath`) and "Speed" (`PlayNow.speedPath`), and what the mode shown sets by its own.
    var qualityList: [String: String]?
    var speedList: [String: String]?
    var modeSet: [String: String] { (mode == .speed ? speedList : mode == .max ? qualityList : nil) ?? [:] }
    /// Whether that mode is the smaller one on this Mac (`PlayNow.isSmall`), and what it passes over its profile; nil: it cannot start.
    var playSmall: Bool { PlayNow.isSmall(memory: level.memory, hasEco: hasEco) }
    var playSet: [String: String]? { PlayNow.set(small: playSmall, list: playList, output: settings.playOutput) }
    /// What this Mac can carry, and so what the main window offers it (`MacLevel.offers`).
    var level: MacLevel { asMac ?? MacLevel(chip: mac.chip, gpuCores: mac.gpuCores, memory: mac.memoryBytes) }
    /// For the pictures and the tests: as on another Mac; nil: as on this one.
    var asMac: MacLevel? { didSet { reloadCatalog() } }
    /// The height a window may have (`Room`); for the pictures, that of another screen.
    @MainActor var room: CGFloat { asRoom ?? Room.height }
    var asRoom: CGFloat?
    /// A mode left from older settings on a Mac that is not offered it ("Ultra" and "Quality"), or "Speed" of a checkout
    /// without its profile or its list, becomes "Balanced"; no other setting is touched, and nothing chosen in Advanced is.
    private func keepToOffer() {
        guard !settings.playNow, !settings.modeByHand else { return }
        if settings.profile == ScriptProfile.ecoName ? ScriptProfile.isCheckout(repo) && !has(.speed) : !level.offer.modes.contains(.max) { settings.playNow = true }
    }
    var hasEco: Bool { scripts[ScriptProfile.ecoName] != nil }
    var isEco: Bool { profile == ScriptProfile.ecoName }
    var script: ScriptProfile? { scripts[profile] }
    /// The Mac's screens as they are now: looked at again whenever one is connected, taken away or changed, and before
    /// a run.
    var screens: [HDRScreen] = []
    @ObservationIgnored var lookAtScreens: () -> [HDRScreen] = {
        NSScreen.screens.map { HDRScreen(frame: $0.frame, potential: $0.maximumPotentialExtendedDynamicRangeColorComponentValue) }
    }
    @ObservationIgnored private var screensChanged: NSObjectProtocol?
    var running = false
    var output: [String] = []
    @ObservationIgnored private(set) lazy var benchmark = BenchmarkRun(model: self)
    @ObservationIgnored private(set) lazy var setup = SetupModel(model: self)
    /// How far the preparing of the shaders before the game is, 0 to 1; nil: none is going on.
    var preparing: Double?
    @ObservationIgnored private var skipFile: String?
    /// The ready-made engine that is played with; nil: a checkout.
    private(set) var engine: Engine?
    var lastExit: String?
    /// The last run ended with an error (its words are `lastExit`).
    var failed = false
    /// What the script says of a start that comes to no window, for the main window to tell.
    enum StartTrouble: Equatable {
        /// Wine ended before the game's window, and once more when it was started again (exit 6).
        case diedTwice
        /// There is no window yet, long after the start. Nothing is closed: the player is asked.
        case noWindow
    }
    var startTrouble: StartTrouble?
    @ObservationIgnored private var playAgain = false
    /// A run as long as this has built most of what the game needs at first, by a clock that stands while the Mac sleeps.
    static let settling = 600.0
    /// This version has not had such a run here: its shaders are still being built, and the picture may show it.
    var isNew: Bool { snapshotMode ? showsNew : settings.settled != Release.version }
    @ObservationIgnored var showsNew = false
    /// Whether the main window can be seen: the picture and the music stand still while it cannot, and while the game runs.
    var windowSeen = true
    var idles: Bool { windowSeen && !running }
    var playsMusic: Bool { settings.music && idles && !snapshotMode }
    @ObservationIgnored let music = Music()
    var snapshotMode = false

    @ObservationIgnored private var process: Process?
    @ObservationIgnored private var stopping = false
    @ObservationIgnored private var pending = ""
    @ObservationIgnored private var locs: [Lang: Loc] = [:]

    static let modes = ["1280x720", "1664x936", "1920x1080", "2560x1440", "3840x2160"]

    init(snapshot: Bool = false) {
        snapshotMode = snapshot
        // (Pictures are of the defaults, unless settings were named for them.)
        settings = (snapshot && !Settings.areNamed ? nil : Settings.load()) ?? Settings()
        if !snapshot { Engine.recover() }
        // A saved folder that is not a checkout of the one profile (an older checkout, a place that is gone) is
        // dropped, so that the folder is found or asked for anew instead of failing at Play.
        if !snapshot, !settings.repoRoot.isEmpty, !ScriptProfile.isCheckout(settings.repoRoot) { settings.repoRoot = "" }
        if settings.repoRoot.isEmpty, let found = LauncherModel.findRepo() { settings.repoRoot = found }
        reloadCatalog()
        screens = lookAtScreens()
        screensChanged = NotificationCenter.default.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main) { [weak self] _ in
            guard let self else { return }
            self.screens = self.lookAtScreens()
        }
        if Settings.load() == nil || snapshot, let catalog, settings.flags.isEmpty {
            apply(preset: "recommended", catalog: catalog)
        }
    }

    // MARK: - Language

    /// The interface language: the app's own setting (English unless another is chosen; "system" follows the
    /// system where it is one of them, else en-GB).
    var lang: Lang { Lang.resolve(settings.language) }

    /// The strings of the interface language (the compiled Localizable.xcstrings in the app's Resources).
    var t: Loc {
        let l = lang
        if let loc = locs[l] { return loc }
        let loc = Loc(l, resources: LauncherModel.stringsFolder)
        locs[l] = loc
        return loc
    }

    /// Where the <lang>.lproj folders are: the app's Resources, else those of a build next to the sources.
    static var stringsFolder: URL? {
        if let r = Bundle.main.resourceURL, FileManager.default.fileExists(atPath: r.appendingPathComponent("en-GB.lproj").path) {
            return r
        }
        if let repo = findRepo() {
            let built = URL(fileURLWithPath: repo).appendingPathComponent("tools/macos/zverdvd/build/ZverDVD.app/Contents/Resources")
            if FileManager.default.fileExists(atPath: built.appendingPathComponent("en-GB.lproj").path) { return built }
        }
        return nil
    }

    // MARK: - Repository and files

    /// The checkout the app was built in: up from the app bundle (or the binary) to tools/macos/forjavi-play.sh.
    static func findRepo() -> String? {
        var url = Bundle.main.bundleURL
        for _ in 0..<8 {
            url = url.deletingLastPathComponent()
            if FileManager.default.fileExists(atPath: url.appendingPathComponent("tools/macos/forjavi-play.sh").path) {
                return url.path
            }
        }
        return nil
    }

    var repo: String { settings.repoRoot }
    func inRepo(_ rel: String) -> String { (repo as NSString).appendingPathComponent(rel) }
    /// The Wine prefix a run uses: the one chosen under Advanced, else that of the Wine that runs: target/wineprefix-play of the
    /// repository, target/wineprefix-arm64 of the ARM64 Wine, or the engine's.
    var prefix: String {
        if settings.winePrefix.isEmpty, let engine { return Engine.prefix(engine.wine) }
        if engine == nil, kind == .arm64 { return inRepo(kind.checkoutPrefix) }
        return EnvBuilder.prefix(of: settings, repo: repo)
    }
    /// Whether it is there already (else Wine makes a new, empty one at the first run).
    var prefixExists: Bool { FileManager.default.fileExists(atPath: (prefix as NSString).appendingPathComponent("drive_c")) }
    var scriptPath: String { inRepo("tools/macos/forjavi-play.sh") }
    var logFolder: String { settings.logDir.isEmpty ? (engine == nil ? inRepo("runs") : Engine.logs()) : settings.logDir }
    /// The Wine of a run, and with it the parts of a run in the folder.
    var kind: Engine.Kind {
        engine?.wine ?? Engine.Kind(checkout: repo, macOS: macOS, prefix: settings.winePrefix)
    }
    /// (Another in the tests.)
    var macOS = ProcessInfo.processInfo.operatingSystemVersion.majorVersion

    /// Whether the next run is ARM or x86, by what it is given; nil: no checkout is chosen, or it has no launch script.
    var runs: HowItRuns? {
        if let asRuns { return asRuns }
        guard !repo.isEmpty, FileManager.default.fileExists(atPath: scriptPath) else { return nil }
        return HowItRuns(wine: kind, macOS: macOS, exe: outerExe, built: ArmBuild.isReady(in: repo), engine: engine != nil)
    }
    /// FORJAVI_EXE of the launcher's own environment, which a run started from it gets.
    var outerExe = ProcessInfo.processInfo.environment["FORJAVI_EXE"]
    /// A made-up one, for the pictures alone (`Snapshot.states`).
    var asRuns: HowItRuns?

    /// Whether ZverDVD can build in the folder that is played from: a checkout, not a ready-made engine.
    var canBuild: Bool { engine == nil && !repo.isEmpty && FileManager.default.fileExists(atPath: inRepo(ArmBuild.script)) }
    /// A part of a run that ./setup.sh makes is not there.
    var lacksBuild: Bool { canBuild && (wine == nil || ([kind.converter, kind.bridgeHalf, kind.bridgeLibrary] + kind.programs).contains { !FileManager.default.fileExists(atPath: inRepo($0)) }) }
    /// (Where the Wine under Rosetta 2 is all there is and it plays, nothing is built over it: that one has no copy beside it.)
    var offersBuild: Bool { canBuild && (Engine.Kind(macOS: macOS) == .arm64 || lacksBuild) }

    /// Back to the launcher's own Wine folder, from one chosen by hand. The data folder that was played with stays in use, where it
    /// is: the saves, and without any the game's settings and what was chosen in the menu over it.
    func useOwnWineFolder() {
        let had = settings.dataDir.isEmpty ? dataFolder : nil
        settings.winePrefix = ""
        if let had, DataFolder.stays(had, new: dataFolder) { settings.dataDir = had }
        reloadCatalog()
    }

    var wine: String? {
        let own = inRepo(kind.folder + "/bin/wine")
        return FileManager.default.isExecutableFile(atPath: own) ? own : nil
    }

    /// Where the game keeps saves and caches when the fields are empty: %LOCALAPPDATA%\victory in the prefix.
    var defaultLocalAppData: String { Self.localAppData(in: prefix) }
    private static func localAppData(in prefix: String) -> String {
        let users = (prefix as NSString).appendingPathComponent("drive_c/users")
        let names = (try? FileManager.default.contentsOfDirectory(atPath: users))?.filter { $0 != "Public" && !$0.hasPrefix(".") } ?? []
        let user = names.contains("crossover") ? "crossover" : (names.first ?? "crossover")
        return (users as NSString).appendingPathComponent("\(user)/AppData/Local/victory")
    }

    /// The data folder a run would use: the one chosen, else the game's own in the launcher's prefix.
    var dataFolder: String {
        settings.dataDir.isEmpty ? (defaultLocalAppData as NSString).appendingPathComponent("data") : settings.dataDir
    }

    /// What was chosen in the menu over the game, named in the window's language; empty: nothing.
    var menuChosen: [String] {
        _ = menuSeen
        return (Snapshot.folder == nil ? MenuChoices.load(dataFolder)?.chosen ?? [] : []).map { t($0) }
    }
    /// One more with every change made here: the file is not watched.
    private(set) var menuSeen = 0
    /// Lets the modes and the switches here count again: the lines of `keys` go, or all.
    func forgetMenu(_ keys: Set<String>? = nil) {
        guard Snapshot.folder == nil, !running else { return }
        MenuChoices.forget(keys, in: dataFolder)
        menuSeen += 1
    }

    /// The save files in it (nil: no saves folder there).
    var saves: Int? { DataFolder.saves(in: dataFolder) }

    /// The data folder of the runs under Rosetta 2, where the ARM64 Wine runs now: its Wine folder is another one.
    private var earlierData: String? {
        guard Snapshot.folder == nil, kind == .arm64 else { return nil }
        let before = engine == nil ? inRepo(Engine.Kind.rosetta.checkoutPrefix) : Engine.prefix(.rosetta)
        return (Self.localAppData(in: before) as NSString).appendingPathComponent("data")
    }

    /// Saves there that a run would not use: said in Folders for as long as they are there and no folder was chosen.
    var otherSaves: (folder: String, count: Int)? { asOtherSaves ?? DataFolder.other(chosen: settings.dataDir, earlier: earlierData, new: dataFolder) }
    /// Made-up ones, for the pictures alone (`Snapshot.states`).
    var asOtherSaves: (folder: String, count: Int)?

    /// Where the new folder has no saves, those in the one before are named, where they are. Nothing is copied. `last`: the data
    /// folder used until now, where Setup puts an engine in the place of a checkout; it goes before that of an older engine.
    private func keepSaves(last: String?) {
        for earlier in [last, earlierData] {
            if let keep = DataFolder.keep(chosen: settings.dataDir, earlier: earlier, new: dataFolder) { settings.dataDir = keep }
        }
    }

    func reloadCatalog(lastData: String? = nil) {
        scripts = [:]
        engine = Engine.installed(in: repo)
        if engine == nil, !snapshotMode { ArmBuild.putInPlace(in: repo) }
        keepSaves(last: lastData)
        let list = PlayNow.listPath(for: level.tier)
        playList = PlayNow.load(root: repo, path: list, bundled: Bundle.main.resourceURL?.appendingPathComponent((list as NSString).lastPathComponent))
        qualityList = PlayNow.load(root: repo, path: PlayNow.qualityPath, size: "VICTORY_LOD_SCALE", bundled: Bundle.main.resourceURL?.appendingPathComponent("quality.txt"))
        speedList = PlayNow.speed(PlayNow.load(root: repo, path: PlayNow.speedPath, size: "VICTORY_FFX_SCALE", bundled: Bundle.main.resourceURL?.appendingPathComponent("speed.txt")),
                                  on: level.tier)
        if !repo.isEmpty {
            for name in ScriptProfile.names { scripts[name] = ScriptProfile.load(name, root: repo) }
        }
        keepToOffer()
        about = About.load(root: repo, bundled: Bundle.main.url(forResource: "about", withExtension: "json"))
        let candidates = [repo.isEmpty ? nil : inRepo("tools/macos/zverdvd/flags.json"),
                          Bundle.main.url(forResource: "flags", withExtension: "json")?.path].compactMap { $0 }
        for path in candidates where FileManager.default.fileExists(atPath: path) {
            do {
                catalog = try Catalog.load(from: URL(fileURLWithPath: path))
                catalogURL = URL(fileURLWithPath: path)
                catalogError = nil
                return
            } catch {
                catalogError = "\(path): \(error)"
            }
        }
        if catalogError == nil { catalogError = "flags.json?" }
    }

    // MARK: - Switch values

    /// What the launch script sets by itself on this Mac when nothing is set from outside: the profile's list
    /// and the script's rules (empty without a repository). What Advanced shows; a test compares it with a dry
    /// run of the script.
    var scriptValues: [String: String] {
        // (The size drawn has a part in whether zverdvd_eco keeps its points of light.)
        var held: [String: String] = [:]
        held["VICTORY_FFX_SCALE"] = settings.playNow || settings.renderSize.isEmpty ? modeSet["VICTORY_FFX_SCALE"] : settings.renderSize
        if settings.playNow {
            return script?.environment(memory: ProcessInfo.processInfo.physicalMemory, output: playSet?["VICTORY_OUTPUT"],
                                       wine: kind, passed: held.merging(playSet ?? [:]) { _, set in set }, exe: outerExe) ?? [:]
        }
        // (An output set by hand among the flags wins in the run, so it does here.)
        let output = settings.flags["VICTORY_OUTPUT"] ?? settings.output
        return script?.environment(memory: ProcessInfo.processInfo.physicalMemory, console: settings.consoleTold,
                                   output: output.isEmpty ? nil : output, wine: kind,
                                   passed: held.merging(settings.flags) { _, set in set }, exe: outerExe) ?? [:]
    }

    /// The same with what the mode has over its profile and what the main window's own switches choose (HDR, the controls; the
    /// output): what a run in the mode gets of them.
    var modeValues: [String: String] {
        let named = Set((settings.playNow ? playSet ?? [:] : modeSet).keys).union(["VICTORY_HDR", Controls.variable, "VICTORY_OUTPUT", "VICTORY_UI_SIZE"])
        return scriptValues.merging(modeSet) { _, own in own }.merging(ownEnvironment.filter { named.contains($0.0) }) { _, own in own }
    }

    func profileSetsIt(_ f: Catalog.Flag) -> Bool {
        if script != nil { return scriptValues[f.name] != nil }
        // (Without a repository the catalogue's own record of the list stands in.)
        return f.scriptDefault != nil
    }

    /// The value the scripts give a switch the launcher leaves alone (nil: not set at all).
    func scriptValue(_ f: Catalog.Flag) -> String? {
        if let v = scriptValues[f.name] { return v }
        guard profileSetsIt(f), let v = f.scriptDefault else { return nil }
        if f.name == "VICTORY_METAL_BUDGET_GB" { return EnvBuilder.scriptBudget(memoryBytes: mac.memoryBytes) }
        return v
    }

    /// The value the run gets: the launcher's, else the scripts', else the parent switch's, else none.
    func effective(_ name: String) -> String? {
        if let v = settings.flags[name] { return v }
        // (The profile sets switches too that the catalogue does not have.)
        guard let f = catalog?.flag(name) else { return scriptValues[name] }
        if let s = scriptValue(f) { return s }
        if let parent = f.inherits, isActive(parent) { return f.on ?? "1" }
        return nil
    }

    /// The value as the program reads it, with the program's own default for none.
    func programValue(_ name: String) -> String {
        if let v = effective(name) { return v }
        return catalog?.flag(name)?.defaultValue ?? ""
    }

    func isActive(_ name: String) -> Bool {
        guard let f = catalog?.flag(name) else { return false }
        guard let v = effective(name) else { return !f.defaultValue.isEmpty && f.defaultValue != "0" && f.type == "bool" }
        if f.offIsNull { return true }
        if let off = f.off, v == off { return false }
        return !v.isEmpty && v != "0"
    }

    /// Sets a switch; a number is kept as the environment takes it (a point, whatever was typed).
    func set(_ name: String, _ value: String?) {
        guard let value else { settings.flags.removeValue(forKey: name); return }
        let numeric = catalog?.flag(name)?.isNumeric ?? false
        settings.flags[name] = numeric ? EnvNumber.normalize(value) : value
    }

    /// Turns a switch on or off: off is "0" (or its off value) where the scripts set it, else not setting it.
    func toggle(_ f: Catalog.Flag, on: Bool) {
        if on {
            set(f.name, f.on ?? "1")
            return
        }
        if f.offIsNull {
            set(f.name, nil)
        } else if profileSetsIt(f) || (f.inherits.map(isActive) ?? false) || f.defaultValue == (f.on ?? "1") {
            set(f.name, f.off ?? "0")
        } else {
            set(f.name, nil)
        }
    }

    /// A group with a master: the master and its members that are not empty or dead, on or off together.
    func toggle(group: Catalog.Group, on: Bool) {
        guard let catalog else { return }
        for f in catalog.flags where f.group == group.id && !["empty", "dead"].contains(f.status) && f.inherits == nil {
            toggle(f, on: on)
        }
    }

    // MARK: - Presets

    func apply(preset id: String, catalog: Catalog? = nil) {
        guard let catalog = catalog ?? self.catalog else { return }
        settings.preset = id
        if id == "custom" { return }
        let r = catalog.resolved(id)
        settings.flags = r.values
        if let o = r.graphics["VICTORY_OUTPUT"] { settings.output = o }
        if let u = r.graphics["VICTORY_UI_SIZE"] { settings.uiSize = u }
        if let m = r.graphics["VICTORY_METAL_TEX_MIP_DROP"] { settings.mipDrop = m }
        if !settings.renderSize.isEmpty, !renderOptions.contains(settings.renderSize) { settings.renderSize = "" }
    }

    /// The preset the current values are, or "custom".
    var currentPreset: String {
        guard let catalog else { return "custom" }
        for p in catalog.presets where p.id != "custom" {
            let r = catalog.resolved(p.id)
            if r.values == settings.flags,
               (r.graphics["VICTORY_OUTPUT"] ?? settings.output) == settings.output,
               (r.graphics["VICTORY_UI_SIZE"] ?? settings.uiSize) == settings.uiSize,
               (r.graphics["VICTORY_METAL_TEX_MIP_DROP"] ?? settings.mipDrop) == settings.mipDrop {
                if settings.preset == p.id { return p.id }
                if catalog.resolved(settings.preset).values == r.values, settings.preset != "custom" { return settings.preset }
                return p.id
            }
        }
        return "custom"
    }

    // MARK: - Graphics

    /// The output the run gets (the scripts' when the field is empty).
    var effectiveOutput: String {
        if !settings.output.isEmpty { return settings.output }
        return scriptOutput
    }

    /// The output the profile gives (1920x1080 where the list is not at hand).
    var scriptOutput: String { scriptValues["VICTORY_OUTPUT"] ?? "1920x1080" }
    var scriptMipDrop: String { scriptValues["VICTORY_METAL_TEX_MIP_DROP"] ?? "0" }

    /// The outputs to choose from: with a mode that names the size it draws, those the game takes that size for (it draws at
    /// its own 2/3 with any other, which may be more than the mode above draws).
    /// In "Balanced" the two it has.
    var outputs: [String] {
        if settings.playNow { return playSmall ? [] : PlayNow.outputs }
        guard isEco, let drawn = modeSet["VICTORY_FFX_SCALE"] ?? script?.over["VICTORY_FFX_SCALE"], Self.size(drawn) != nil else { return Self.modes }
        return Self.modes.filter { PlayNow.takes(drawn, of: $0) }
    }

    /// The render size a mode of zverdvd_eco gives for the output chosen, to be seen.
    var ecoRender: String? {
        guard isEco, let scale = modeSet["VICTORY_FFX_SCALE"] ?? scriptValues["VICTORY_FFX_SCALE"] else { return nil }
        return PlayNow.render(output: settings.flags["VICTORY_OUTPUT"] ?? effectiveOutput, scale: scale)
    }

    static func size(_ s: String) -> (Int, Int)? {
        let parts = s.lowercased().split(separator: "x")
        guard parts.count == 2, let w = Int(parts[0]), let h = Int(parts[1]) else { return nil }
        return (w, h)
    }

    /// The sizes to draw at for the output of the run (`PlayNow.drawn`).
    var renderOptions: [String] { PlayNow.drawn(for: settings.flags["VICTORY_OUTPUT"] ?? effectiveOutput) }

    // MARK: - Environment and command

    /// The variables the launcher gives the script, sorted, as the terminal runs set them.
    var environment: [(String, String)] {
        let told = MenuChoices.told(flags: settings.playNow ? [:] : settings.flags, lang: lang, mode: mode.title)
        return runEnvironment.filter { own in !told.contains { $0.0 == own.0 } } + told
    }

    private var runEnvironment: [(String, String)] {
        // (Said by name: the script would else go by WINEPREFIX, which `start` always sets, and take the other Wine.)
        guard let engine else { return (kind == .arm64 ? [("FORJAVI_WINE", kind.rawValue)] : []) + ownEnvironment }
        return engine.environment(root: repo, prefix: prefix, logs: logFolder, over: ownEnvironment)
    }

    private var ownEnvironment: [(String, String)] {
        if settings.playNow {
            return PlayNow.environment(settings, list: playSet ?? [:], prefix: prefix, hdrScreen: hasHDR && hdrScreen)
        }
        return EnvBuilder.build(settings, prefix: prefix, numeric: catalog?.numericNames ?? [],
                                renderSizeOK: renderOptions.contains(settings.renderSize) && !drawsWhole, hdrScreen: hasHDR && hdrScreen,
                                frameGeneration: PlayNow.frameGeneration(playList),
                                mode: scriptValues.filter { ["VICTORY_OUTPUT", "VICTORY_UI_SIZE"].contains($0.key) }.merging(modeSet) { _, own in own })
    }

    /// Whether the checkout's game knows HDR at all (an older one would take no notice of the switch).
    var hasHDR: Bool {
        if let engine { return engine.knows?.contains("hdr") == true }
        return !repo.isEmpty && FileManager.default.fileExists(atPath: inRepo("crates/victory-gpu/src/hdr.rs"))
    }

    /// Whether the checkout's game knows the mouse and keyboard.
    var hasMouse: Bool {
        if let engine { return engine.knows?.contains("mouse") == true }
        return !repo.isEmpty && Controls.sources.allSatisfy { FileManager.default.fileExists(atPath: inRepo($0)) }
    }

    /// What the player holds, as shown: the choice, or a value set by hand among the flags, which wins (nil: one that is
    /// neither of the two, and stays as it is).
    var controls: Controls? {
        get {
            if !settings.playNow, let byHand = settings.flags[Controls.variable] { return Controls(value: byHand) }
            return settings.controls
        }
        set {
            guard let newValue else { return }
            if !settings.playNow { settings.flags.removeValue(forKey: Controls.variable) }
            settings.controls = newValue
        }
    }

    /// Whether the screen the game opens on is an HDR one.
    var hdrScreen: Bool {
        // (Only what the launcher passes: a VICTORY_ variable of its own environment does not reach the game.)
        let secondary = settings.playNow ? playSet?["VICTORY_WINDOW_SECONDARY"] : settings.flags["VICTORY_WINDOW_SECONDARY"]
        return HDRScreen.ofTheGame(screens, secondary: secondary)?.isHDR ?? false
    }

    /// The switch as shown: off where the screen is no HDR one, whatever was chosen; the choice stays.
    var hdr: Bool {
        get { hdrScreen && (settings.playNow ? settings.playHDR : settings.hdr) }
        set {
            guard hdrScreen else { return }
            if settings.playNow { settings.playHDR = newValue } else { settings.hdr = newValue }
            forgetMenu(["hdr"])
        }
    }

    /// The switch for generated frames as shown: in "Balanced" the list's, where they are turned on there; else the
    /// one chosen, or a value set by hand among the flags, which wins.
    var frameGen: Bool {
        get {
            let of = settings.playNow ? playSet?["VICTORY_FRAMEGEN"] : settings.flags["VICTORY_FRAMEGEN"]
            if settings.playNow || of != nil { return !["", "0"].contains(of ?? "") && (settings.playFrameGen || !settings.playNow) }
            return settings.frameGen
        }
        set {
            forgetMenu(["frame_generation"])
            if settings.playNow { return settings.playFrameGen = newValue }
            settings.flags.removeValue(forKey: "VICTORY_FRAMEGEN")
            settings.frameGen = newValue
        }
    }

    /// The game draws at the output's own size: as a Series X it takes no size to draw at (but for 3840x2160, and with
    /// VICTORY_FFX_SCALE_X=1 set by hand).
    var drawsWhole: Bool {
        !settings.playNow && settings.consoleTold == "series-x" && shownOutput != "3840x2160" && settings.flags["VICTORY_FFX_SCALE_X"] != "1"
    }

    /// The sizes the main screen shows, those of the run.
    var shownOutput: String {
        settings.playNow ? playSet?["VICTORY_OUTPUT"] ?? "?" : settings.flags["VICTORY_OUTPUT"] ?? effectiveOutput
    }
    var shownRender: String {
        if settings.playNow { return PlayNow.render(output: shownOutput, scale: playSet?["VICTORY_FFX_SCALE"] ?? scriptValues["VICTORY_FFX_SCALE"]) ?? "?" }
        if drawsWhole { return shownOutput }
        // (In the order the run takes them; a size or a share the game refuses is shown as its own 2/3, which it then draws at.)
        let chosen = renderOptions.contains(settings.renderSize) ? settings.renderSize : nil
        let scale = settings.flags["VICTORY_FFX_SCALE"] ?? chosen ?? modeSet["VICTORY_FFX_SCALE"] ?? scriptValues["VICTORY_FFX_SCALE"]
        return PlayNow.render(output: shownOutput, scale: scale) ?? "?"
    }
    /// The output and the interface's layout, always together from the main screen.
    func choose(output: String) {
        // ("Balanced" has a choice of its own; the other modes' stays as it is.)
        if settings.playNow { return settings.playOutput = output }
        settings.flags.removeValue(forKey: "VICTORY_OUTPUT")
        settings.flags.removeValue(forKey: "VICTORY_UI_SIZE")
        (settings.output, settings.uiSize) = (output, output)
        if !settings.renderSize.isEmpty, !renderOptions.contains(settings.renderSize) { settings.renderSize = "" }
    }

    /// The size drawn from the main screen (empty: the mode's own): a value set by hand among the flags would win over it, so it goes.
    func choose(render: String) {
        settings.flags.removeValue(forKey: "VICTORY_FFX_SCALE")
        settings.renderSize = render
    }

    var serial: String { PlayNow.serial(mode, output: shownOutput, frameGeneration: frameGen, hdr: hdr) }

    var exeWine: String { settings.exePath.isEmpty ? "" : Wine.path(settings.exePath, prefix: prefix) }

    /// The command for a terminal in the repository root, in the form the A/B runs are started with.
    var command: String {
        EnvBuilder.command(environment, profile: profile, exe: exeWine.isEmpty ? t("command.exe_placeholder") : exeWine)
    }

    // MARK: - Checks

    var checks: [Check] {
        let fm = FileManager.default
        var out: [Check] = []
        let repoOK = !repo.isEmpty && fm.fileExists(atPath: scriptPath)
        out.append(Check(name: t("check.repo"), ok: repoOK, detail: repoOK ? repo : t("check.repo.missing")))
        guard repoOK else { return out }
        out.append(Check(name: "Wine", ok: wine != nil,
                         detail: wine != nil ? kind.folder + "/bin/wine" : t(engine == nil ? "check.wine.missing" : "check.engine.part")))
        let msc = kind.converter
        let mscOK = fm.fileExists(atPath: inRepo(msc))
        out.append(Check(name: "Metal Shader Converter", ok: mscOK, detail: mscOK ? "libmetalirconverter.dylib" : engine == nil ? t("check.msc.missing", msc) : t("check.engine.part")))
        let dll = kind.bridgeLibrary
        let so = kind.bridgeHalf
        let bridgeOK = fm.fileExists(atPath: inRepo(dll)) && fm.fileExists(atPath: inRepo(so))
        out.append(Check(name: "victory_metal.dll", ok: bridgeOK,
                         detail: bridgeOK ? t("check.built", modified(inRepo(dll))) : t("check.bridge.missing", dll, so)))
        // (All a mode may need; the first that is not there is named.)
        let lost = kind.programs.first { !fm.fileExists(atPath: inRepo($0)) }
        let vexe = lost ?? kind.programs[0]
        let vexeOK = lost == nil
        out.append(Check(name: "victory.exe", ok: vexeOK,
                         detail: vexeOK ? t("check.built", modified(inRepo(vexe))) : t(engine == nil && vexe == Engine.native ? "check.native.missing" : "check.missing_file", vexe)))
        if settings.playNow, playSet == nil {
            out.append(Check(name: PlayMode.play.title, ok: false, detail: t("check.missing_file", PlayNow.listPath)))
        }
        if settings.exePath.isEmpty {
            out.append(Check(name: t("check.exe"), ok: false, detail: t("check.exe.none")))
        } else {
            let ok = fm.fileExists(atPath: settings.exePath)
            out.append(Check(name: t("check.exe"), ok: ok, detail: ok ? exeWine : t("check.missing_file", settings.exePath)))
        }
        if let filesHint { out.append(Check(name: t("check.files"), ok: false, detail: filesHint, warning: true)) }
        for (label, path) in [(t("check.data_dir"), settings.dataDir), (t("check.cache_dir"), settings.cacheDir)] where !path.isEmpty {
            var dir: ObjCBool = false
            let ok = fm.fileExists(atPath: path, isDirectory: &dir) && dir.boolValue
            out.append(Check(name: label, ok: ok, detail: ok ? Wine.path(path, prefix: prefix) : t("check.missing_dir", path)))
        }
        if setup.tries { out.append(Check(name: "ARM", ok: false, detail: t("check.build.tries"))) }
        if !running, let others {
            out.append(Check(name: t("check.previous"), ok: false, detail: t("check.previous.alive", others), warning: true))
        }
        return out
    }

    var blockers: [Check] { checks.filter { !$0.ok && !$0.warning } }
    var canPlay: Bool { !running && blockers.isEmpty }

    private func modified(_ path: String) -> String {
        guard let d = (try? FileManager.default.attributesOfItem(atPath: path))?[.modificationDate] as? Date else { return "?" }
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd HH:mm"
        return f.string(from: d)
    }

    /// What `otherRun` found when it was last asked. The windows show this: drawing one starts no program.
    private(set) var others: String?

    /// Asks anew, off the main thread.
    @MainActor func lookForOthers() async {
        let find = otherRun
        others = await Task.detached { find() }.value
    }

    /// The pids of a victory.exe run or Wine server still alive (as forjavi-play.sh looks for them).
    /// "?": it could not be found out, which counts as one that is alive: the performance test must not run beside a game.
    @ObservationIgnored var otherRun: @Sendable () -> String? = {
        guard let said = Programs.run("/usr/bin/pgrep", ["-f", #"victory\.exe run |wine-cx/.*bin/wineserver|wine-arm64/.*bin/wineserver|wine-app-[0-9]+/bin/wineserver|/target/[^/]*\.app/.*bin/wineserver"#])?.output else { return "?" }
        let pids = said.split(separator: "\n").joined(separator: " ")
        return pids.isEmpty ? nil : pids
    }

    /// What `GameFiles` found beside the game's program, and beside which. Only told: no run is stopped by it.
    private(set) var gameFiles: (exe: String, found: GameFiles?)?
    /// Set by the snapshots.
    var asGameFiles: GameFiles?

    /// Looks anew, off the main thread.
    @MainActor func lookAtGameFiles() async {
        let exe = settings.exePath
        let found = await Task.detached { GameFiles.look(beside: exe) }.value
        if settings.exePath == exe { gameFiles = (exe, found) }
    }

    /// Nil: nothing to tell of the game's files (they look whole, or were not looked at).
    var filesHint: String? {
        guard let found = asGameFiles ?? (gameFiles?.exe == settings.exePath ? gameFiles?.found : nil), !found.isWhole else { return nil }
        let names = { (files: [String]) in files.prefix(3).joined(separator: ", ") + (files.count > 3 ? " (+\(files.count - 3))" : "") }
        var said: [String] = []
        if !found.missing.isEmpty { said.append(t("check.files.missing", names(found.missing))) }
        if !found.cut.isEmpty { said.append(t("check.files.cut", names(found.cut))) }
        return (said + [t("check.files.note")]).joined(separator: " ")
    }

    // MARK: - Warnings

    var warnings: [Warning] {
        guard let catalog, !settings.playNow else { return [] }
        var out: [Warning] = []
        let byHand = Set(settings.flags.filter { !$0.value.isEmpty }.keys)
        for rule in catalog.rules where rule.concerns(setByHand: byHand) && rule.when.allSatisfy(holds) {
            out.append(Warning(message: rule.message(lang), info: rule.level == "info"))
        }
        for f in catalog.flags where isActive(f.name) && !["dead", "empty"].contains(f.status) {
            for r in f.requires {
                if let wv = r.whenValue, effective(f.name) != wv { continue }
                let v = programValue(r.flag)
                let ok = r.isValue.map { v == $0 } ?? r.notValue.map { v != $0 } ?? true
                if !ok {
                    let need = r.isValue.map { "=\($0)" } ?? r.notValue.map { " ≠ \($0)" } ?? ""
                    let short = catalog.flag(r.flag)?.shortName ?? r.flag
                    out.append(Warning(message: t("warning.requires", f.shortName, short + need, r.why(lang))))
                }
            }
        }
        if !settings.cacheDir.isEmpty { out.append(Warning(message: t("warning.cache_dir"))) }
        if settings.consoleTold == "series-x" { out.append(Warning(message: t("warning.series_x"), info: true)) }
        return out
    }

    private func holds(_ c: Catalog.Condition) -> Bool {
        if let any = c.anyActive { return any.contains(where: isActive) }
        guard let name = c.flag else { return true }
        let v = programValue(name)
        if let isV = c.isValue { return v == isV }
        if let notV = c.notValue { return v != notV }
        return true
    }

    // MARK: - Run

    func play() {
        guard canPlay else { return }
        screens = lookAtScreens()
        start(environment, shown: command)
    }

    /// The same with the shaders translated first (ZV_TRANSLATE_AHEAD): the game starts when that is done or skipped, by itself.
    func prepareAndPlay() {
        guard canPlay else { return }
        screens = lookAtScreens()
        let skip = FileManager.default.temporaryDirectory.appendingPathComponent("zverdvd-skip-\(getpid())").path
        let env = [("ZV_TRANSLATE_AHEAD", "1"), ("ZV_TRANSLATE_SKIP", skip)] + environment
        skipFile = skip
        start(env, shown: EnvBuilder.command([("ZV_TRANSLATE_AHEAD", "1")] + environment, profile: profile, exe: exeWine))
    }

    /// Leaves the rest of the shaders to the game.
    func skipPreparing() {
        guard preparing != nil, let skipFile else { return }
        FileManager.default.createFile(atPath: skipFile, contents: nil)
    }

    /// What the launch script is given: the launcher's own environment without what would change the run unseen, and the variables.
    static func given(_ variables: [(String, String)], prefix: String, outside: [String: String]) -> [String: String] {
        // (Which Wine and which Wine folder is said in the variables, or is the script's own choice: one named outside would run,
        // with its own saves, while the window showed the other.)
        let named: Set = ["FORJAVI_WINE", "WINE", "FORJAVI_ARM64_PREFIX"]
        var env = outside.filter { !$0.key.hasPrefix("VICTORY_") && !$0.key.hasPrefix("FORJA_") && !named.contains($0.key) }
        env["PATH"] = "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin"
        for (k, v) in variables { env[k] = v }
        // Always the prefix the window shows: a WINEPREFIX of the launcher's own environment (the app started
        // from a terminal) would else reach the scripts while the window showed another prefix's saves.
        env["WINEPREFIX"] = prefix
        return env
    }

    /// Starts the launch script with these variables. `done`: its exit code, when it has ended.
    func start(_ variables: [(String, String)], shown: String, done: ((Int) -> Void)? = nil) {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = [scriptPath, profile, exeWine]
        p.currentDirectoryURL = URL(fileURLWithPath: repo)
        // (What the window says of the run is what it gets: `outerExe` may have been let go of there.)
        var outside = ProcessInfo.processInfo.environment
        outside["FORJAVI_EXE"] = outerExe
        p.environment = Self.given(variables, prefix: prefix, outside: outside)
        setup.freeze(true)
        let pipe = Pipe()
        p.standardOutput = pipe
        p.standardError = pipe
        output = ["$ " + shown]
        startTrouble = nil
        let (began, watched) = (ProcessInfo.processInfo.systemUptime, done != nil)
        (lastExit, failed) = (nil, false)
        pipe.fileHandleForReading.readabilityHandler = { [weak self] h in
            let data = h.availableData
            guard !data.isEmpty else { return }
            let text = String(decoding: data, as: UTF8.self)
            DispatchQueue.main.async { self?.append(text) }
        }
        p.terminationHandler = { [weak self] proc in
            DispatchQueue.main.async {
                pipe.fileHandleForReading.readabilityHandler = nil
                guard let self else { return }
                self.running = false
                self.setup.freeze(false)
                self.preparing = nil
                self.process = nil
                self.lastExit = self.t("run.exit", Int(proc.terminationStatus))
                self.failed = proc.terminationStatus != 0 && !self.stopping
                self.stopping = false
                // (The performance test has words of its own for its game.)
                self.startTrouble = proc.terminationStatus == 6 && !watched ? .diedTwice : nil
                if ProcessInfo.processInfo.systemUptime - began >= Self.settling { self.settings.settled = Release.version }
                self.append("\n[exit \(proc.terminationStatus)]\n")
                done?(Int(proc.terminationStatus))
                if self.playAgain { self.playAgain = false; self.play() }
            }
        }
        do {
            try p.run()
            process = p
            running = true
        } catch {
            setup.freeze(false)
            output.append(t("run.failed", "\(error)"))
            (lastExit, failed) = (t("run.failed", "\(error)"), true)
            done?(-1)
        }
    }

    private func append(_ text: String) {
        pending += text
        var lines = pending.components(separatedBy: "\n")
        pending = lines.removeLast()
        output.append(contentsOf: lines)
        for line in lines {
            // (Nothing is shown of it before the script says it begins: where all is prepared already, it does not.)
            if ShaderProgress.begins(line) { preparing = 0 } else if ShaderProgress.ends(line) { preparing = nil }
            if line.hasPrefix("forjavi-play: no window for ") {
                if !benchmark.isRunning { startTrouble = .noWindow }
            } else if line.hasPrefix("forjavi-play: the game's window is there"), startTrouble == .noWindow {
                startTrouble = nil
            }
            if preparing != nil, let share = ShaderProgress.share(line) { preparing = share }
        }
        if output.count > 400 { output.removeFirst(output.count - 400) }
    }

    /// Stops the run: tells the prefix's Wine server to end (that ends victory.exe and the game), then the script.
    /// Only a run of this window's own: with none going on there is nothing here to stop.
    func stop() {
        guard let process, process.isRunning else { return }
        stopping = true
        let server = inRepo(kind.folder + "/bin/wineserver")
        if FileManager.default.isExecutableFile(atPath: server) {
            let k = Process()
            k.executableURL = URL(fileURLWithPath: server)
            k.arguments = ["-k"]
            var env = ProcessInfo.processInfo.environment
            env["WINEPREFIX"] = prefix
            k.environment = env
            try? k.run()
        }
        process.terminate()
        append("\n[wineserver -k: \(prefix)]\n")
    }

    /// Closes the start that has come to nothing and makes another.
    func startAgain() {
        startTrouble = nil
        guard running else { return play() }
        playAgain = true
        stop()
    }

    func openLogs() {
        try? FileManager.default.createDirectory(atPath: logFolder, withIntermediateDirectories: true)
        NSWorkspace.shared.open(URL(fileURLWithPath: logFolder))
    }

    func copyCommand() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(command, forType: .string)
    }

    func choose(file: Bool, start: String, types: [String] = []) -> String? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = file
        panel.canChooseDirectories = !file
        panel.allowsMultipleSelection = false
        panel.canCreateDirectories = !file
        if !start.isEmpty { panel.directoryURL = URL(fileURLWithPath: start).deletingLastPathComponent() }
        if file, !types.isEmpty { panel.allowedContentTypes = types.compactMap { .init(filenameExtension: $0) } }
        return panel.runModal() == .OK ? panel.url?.path : nil
    }
}
