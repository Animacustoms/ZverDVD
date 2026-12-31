import Foundation

/// What ZverDVD keeps between runs (~/Library/Application Support/ZverDVD/settings.json).
public struct Settings: Codable, Equatable, Sendable {
    /// The repository checkout (the folder with tools/macos/forjavi-play.sh); empty: found from where the app is.
    public var repoRoot: String = ""
    /// "system", "ru", "pt-BR", "en-GB" or "uk".
    /// The interface language: English unless another is chosen (since 0.3.1: before it the system's language was
    /// taken where it was one of the three). "system" follows the system, and is a choice like the others.
    public var language: String = Lang.enGB.rawValue
    /// series-s (the scripts' default, not passed) or series-x (VICTORY_CONSOLE=series-x).
    public var console: String = "series-s"
    /// forjavi-play.sh's profile: zverdvd unless zverdvd_eco is chosen. (Before 0.3, 22 December 2026, it was one
    /// of four others: settings with one of those load, and get zverdvd.)
    public var profile: String = ScriptProfile.name
    /// VICTORY_OUTPUT; empty: the script's profile's.
    public var output: String = ""
    /// VICTORY_UI_SIZE; empty: the script's profile's.
    public var uiSize: String = ""
    /// The size drawn, VICTORY_FFX_SCALE; empty: the mode's own.
    public var renderSize: String = ""
    /// VICTORY_METAL_TEX_MIP_DROP; empty: the script's profile's.
    public var mipDrop: String = ""
    /// The game-time slider (`TimeStep.stops` id).
    public var timeStep: String = TimeStep.defaultID
    /// 2 since the default became "as on the console" (12 December 2026); settings without it are older.
    public var timeStepVersion: Int = 2
    /// The game's executable, as a macOS path.
    public var exePath: String = ""
    public var dataDir: String = ""
    public var cacheDir: String = ""
    /// WINEPREFIX, as a macOS path; empty: <repo>/target/wineprefix-play (the scripts' own). The prefix holds the
    /// game's data and caches where the fields above are empty, so a run in another prefix starts cold.
    public var winePrefix: String = ""
    /// VICTORY_METAL_CACHE, as a macOS path (the bridge is a Mac library: it takes the path as it is); empty: the
    /// launcher's own folder (`EnvBuilder.metalCacheDefault`), or, where a cache folder outside the prefix is
    /// chosen above, not passed (the bridge then keeps its Metal cache in that folder, as it did before the
    /// field existed).
    public var metalCacheDir: String = ""
    /// FORJA_LOG_DIR; empty: <repo>/runs.
    public var logDir: String = ""
    /// FORJA_TAG.
    public var tag: String = ""
    /// The preset last picked (the shown one is worked out from the values).
    public var preset: String = "recommended"
    /// The switches the launcher sets, by name; one not here is left to the scripts.
    public var flags: [String: String] = [:]
    public var showHidden: Bool = false
    /// The DualSense switch: the pad's and the controls' switches the script's profiles leave to the user
    /// (`EnvBuilder.dualSense`).
    public var dualSense: Bool = false
    /// The HDR switch, as chosen: kept while the screen there is now is no HDR one, and not passed then
    /// (`EnvBuilder.build`).
    public var hdr: Bool = false
    /// "Balanced" (`PlayNow`): what is above, but the folders, is then not passed, and stays.
    public var playNow: Bool = true
    /// "Speed" was chosen, the one mode of zverdvd_eco by itself (nothing with the other profile). Before version 6 there were two of them.
    public var speed: Bool = false
    /// The console the game is told in the three modes with settings: in "Speed" a Series S whatever is chosen (as a Series X the game draws the whole
    /// output, and the fastest mode would be a slow one). The choice stays, for "Quality" and "Ultra". ("Balanced" passes none at all.)
    public var consoleTold: String { (speed && profile == ScriptProfile.ecoName) || console.isEmpty ? "series-s" : console }
    /// Of the two modes of zverdvd the one with nothing over it, "Ultra" (nothing with the other profile). Who had chosen "Quality" in
    /// 0.6.0 or before has no such line, and stays with "Quality".
    public var ultra: Bool = false
    /// The mode was chosen in Advanced: it stays on a Mac the main window does not offer it to (`MacLevel`).
    public var modeByHand: Bool = false
    /// HDR in "Balanced": its own choice, off unless turned on.
    public var playHDR: Bool = false
    /// Generated frames in that mode: its own choice too, off unless turned on (the owner's decision of 28 December 2026: each
    /// player decides).
    public var playFrameGen: Bool = false
    /// The output in that mode, one of `PlayNow.outputs`; empty: the mode's own.
    public var playOutput: String = ""
    /// Generated frames in the other modes.
    public var frameGen: Bool = false
    /// The version whose shaders are built for the most part: one long run of it has been (`LauncherModel.isNew`).
    public var settled: String = ""
    /// The window's music.
    public var music: Bool = false
    /// What the player holds, in every mode (`Controls`).
    public var controls: Controls = .pad
    /// 3 since the launcher sets no switch of its own by default (0.2.0, 21 December 2026: the script's
    /// profile is the set); 4 since there is one profile, the console is Series S unless chosen anew and the
    /// language English unless chosen (0.3.1, 22 December 2026); 5 since zverdvd_eco is two modes, each with its own sizes
    /// (0.6); 6 since "Recommended" and "Balanced" are one, with generated frames and HDR off at first (0.6.5). Settings with a lower number, or none, are an older launcher's.
    public var settingsVersion: Int = 6

    public init() {}

    public init(from decoder: Decoder) throws {
        // Every field optional, so settings of an older launcher still load.
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let d = Settings()
        repoRoot = try c.decodeIfPresent(String.self, forKey: .repoRoot) ?? d.repoRoot
        language = try c.decodeIfPresent(String.self, forKey: .language) ?? d.language
        console = try c.decodeIfPresent(String.self, forKey: .console) ?? d.console
        // (Whichever of the four of before 0.3 an older launcher saved, it is zverdvd now.)
        let saved = try c.decodeIfPresent(String.self, forKey: .profile) ?? d.profile
        profile = ScriptProfile.names.contains(saved) ? saved : d.profile
        output = try c.decodeIfPresent(String.self, forKey: .output) ?? d.output
        uiSize = try c.decodeIfPresent(String.self, forKey: .uiSize) ?? d.uiSize
        renderSize = try c.decodeIfPresent(String.self, forKey: .renderSize) ?? d.renderSize
        mipDrop = try c.decodeIfPresent(String.self, forKey: .mipDrop) ?? d.mipDrop
        timeStep = try c.decodeIfPresent(String.self, forKey: .timeStep) ?? d.timeStep
        // Before version 2, "0.25" was the default and was not passed (the scripts set it): it meant "the
        // default", which is now "as on the console".
        if (try c.decodeIfPresent(Int.self, forKey: .timeStepVersion) ?? 1) < 2, timeStep == "0.25" {
            timeStep = d.timeStep
        }
        timeStepVersion = d.timeStepVersion
        exePath = try c.decodeIfPresent(String.self, forKey: .exePath) ?? d.exePath
        dataDir = try c.decodeIfPresent(String.self, forKey: .dataDir) ?? d.dataDir
        cacheDir = try c.decodeIfPresent(String.self, forKey: .cacheDir) ?? d.cacheDir
        logDir = try c.decodeIfPresent(String.self, forKey: .logDir) ?? d.logDir
        winePrefix = try c.decodeIfPresent(String.self, forKey: .winePrefix) ?? d.winePrefix
        metalCacheDir = try c.decodeIfPresent(String.self, forKey: .metalCacheDir) ?? d.metalCacheDir
        tag = try c.decodeIfPresent(String.self, forKey: .tag) ?? d.tag
        preset = try c.decodeIfPresent(String.self, forKey: .preset) ?? d.preset
        flags = try c.decodeIfPresent([String: String].self, forKey: .flags) ?? d.flags
        showHidden = try c.decodeIfPresent(Bool.self, forKey: .showHidden) ?? d.showHidden
        // The slider owns the time step now; an older launcher kept it among the flags.
        flags.removeValue(forKey: "VICTORY_TIME_STEP_MAX")
        dualSense = try c.decodeIfPresent(Bool.self, forKey: .dualSense) ?? d.dualSense
        hdr = try c.decodeIfPresent(Bool.self, forKey: .hdr) ?? d.hdr
        playNow = try c.decodeIfPresent(Bool.self, forKey: .playNow) ?? d.playNow
        speed = try c.decodeIfPresent(Bool.self, forKey: .speed) ?? d.speed
        ultra = try c.decodeIfPresent(Bool.self, forKey: .ultra) ?? d.ultra
        modeByHand = try c.decodeIfPresent(Bool.self, forKey: .modeByHand) ?? d.modeByHand
        playHDR = try c.decodeIfPresent(Bool.self, forKey: .playHDR) ?? d.playHDR
        playFrameGen = try c.decodeIfPresent(Bool.self, forKey: .playFrameGen) ?? d.playFrameGen
        playOutput = try c.decodeIfPresent(String.self, forKey: .playOutput) ?? d.playOutput
        frameGen = try c.decodeIfPresent(Bool.self, forKey: .frameGen) ?? d.frameGen
        settled = try c.decodeIfPresent(String.self, forKey: .settled) ?? d.settled
        music = try c.decodeIfPresent(Bool.self, forKey: .music) ?? d.music
        // (A word of a later launcher's is no reason to lose the rest.)
        controls = (try? c.decodeIfPresent(Controls.self, forKey: .controls)) ?? d.controls
        // Before version 3 the launcher carried the set itself (the preset's switches, the output, the mip
        // drop): those values would now override the script's profile with an older set. They go; the paths,
        // the language, the console and the time step stay.
        if (try c.decodeIfPresent(Int.self, forKey: .settingsVersion) ?? 2) < 3 {
            // (A DualSense turned on among the old switches stays on, as the new switch.)
            if flags["VICTORY_DUALSENSE"] == "1" { dualSense = true }
            flags = [:]
            output = d.output
            uiSize = d.uiSize
            mipDrop = d.mipDrop
            preset = d.preset
        }
        // Before version 4 (0.3.0 and older): the console goes back to Series S, the one the profile is measured
        // on (an older launcher kept Series X where it had once been chosen, and the one profile is not for it),
        // and a language that followed the system becomes English; a language chosen by name stays. So a new
        // user and one who updates start from the same working defaults.
        if (try c.decodeIfPresent(Int.self, forKey: .settingsVersion) ?? 2) < 4 {
            console = d.console
            if Lang(rawValue: language) == nil { language = d.language }
        }
        // Before version 5 Pro was one mode with a size to choose, 1080p or 720p. Now the size is the mode's: who had 720p has
        // "Speed", anyone else "Balanced". (Those sizes would be passed over the mode's own, and some of them the game would
        // refuse with it.) A size chosen in Max stays. The size drawn goes in either: it was passed as VICTORY_RENDER_SIZE, which
        // does nothing beside MetalFX, so nobody has seen the one they chose.
        if (try c.decodeIfPresent(Int.self, forKey: .settingsVersion) ?? 2) < 5 {
            renderSize = d.renderSize
            if profile == ScriptProfile.ecoName {
                speed = output == "1280x720"
                (output, uiSize) = (d.output, d.uiSize)
            }
        }
        // Before version 6 "Balanced" was zverdvd_eco by itself, beside "Recommended". The two are one mode now, that of `playNow`: who
        // had the first gets it with the generated frames and the HDR chosen there; who had the second gets it with
        // both off, as a new player does. (There they were on by themselves, and a file that says so does not tell whether
        // the player wanted it: turned off by hand they stay off.) What was set under the modes stays saved.
        if (try c.decodeIfPresent(Int.self, forKey: .settingsVersion) ?? 2) < 6 {
            (playHDR, playFrameGen) = (d.playHDR, d.playFrameGen)
            if profile == ScriptProfile.ecoName, !speed {
                if !playNow { (playNow, modeByHand, playHDR, playFrameGen) = (true, false, hdr, frameGen) }
                // (The sizes were of that mode; the profile is the next one's to choose.)
                (profile, output, uiSize, renderSize) = (d.profile, d.output, d.uiSize, d.renderSize)
            }
        }
        settingsVersion = d.settingsVersion
    }

    public static var fileURL: URL { named(in: CommandLine.arguments) ?? file(in: "ZverDVD") }

    /// `--settings <file>`: settings of their own for one start (another checkout, other folders); the usual ones are
    /// neither read nor written then.
    static func named(in arguments: [String]) -> URL? {
        guard let i = arguments.firstIndex(of: "--settings"), i + 1 < arguments.count else { return nil }
        return URL(fileURLWithPath: arguments[i + 1])
    }
    public static var areNamed: Bool { named(in: CommandLine.arguments) != nil }

    /// Where the launcher kept its settings before it was called ZverDVD; read only while fileURL does not exist.
    public static var oldFileURL: URL { file(in: "ForjaLauncher") }

    static func file(in folder: String) -> URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return base.appendingPathComponent(folder, isDirectory: true).appendingPathComponent("settings.json")
    }

    public static func load() -> Settings? {
        guard let data = (try? Data(contentsOf: fileURL)) ?? (areNamed ? nil : try? Data(contentsOf: oldFileURL)) else { return nil }
        return try? JSONDecoder().decode(Settings.self, from: data)
    }

    public func save() {
        let url = Settings.fileURL
        try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        let enc = JSONEncoder()
        enc.outputFormatting = [.prettyPrinted, .sortedKeys]
        if let data = try? enc.encode(self) { try? data.write(to: url, options: .atomic) }
    }
}

public enum Wine {
    /// A macOS path as Wine sees it: inside the prefix's drive_c it is C:, anything else Z: (Wine's view of /).
    public static func path(_ mac: String, prefix: String? = nil) -> String {
        let p = (mac as NSString).standardizingPath
        if let prefix {
            let driveC = (prefix as NSString).appendingPathComponent("drive_c")
            if p == driveC || p.hasPrefix(driveC + "/") {
                return "C:" + String(p.dropFirst(driveC.count)).replacingOccurrences(of: "/", with: "\\")
            }
        }
        return "Z:" + p.replacingOccurrences(of: "/", with: "\\")
    }

    /// A value as the shell takes it, quoted only when it needs to be.
    public static func shellQuote(_ s: String) -> String {
        if !s.isEmpty, s.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || ",._-:/=+@%".contains($0)) }) {
            return s
        }
        return "'" + s.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }
}

/// The variables the launcher gives tools/macos/forjavi-play.sh.
public enum EnvBuilder {
    /// The Wine prefix a run uses: the one chosen, else the scripts' own in the repository.
    public static func prefix(of s: Settings, repo: String) -> String {
        s.winePrefix.isEmpty ? (repo as NSString).appendingPathComponent("target/wineprefix-play")
            : (s.winePrefix as NSString).standardizingPath
    }

    /// - numeric: the switches whose values are numbers (written with a point whatever was typed).
    /// - renderSizeOK: whether the game takes `renderSize` for the output (else it is not passed).
    /// Where the bridge's Metal cache is kept when no folder is chosen: without any folder the bridge keeps
    /// nothing between runs, and every run compiles its Metal shaders and pipelines again (since 0.3.3; the
    /// bridge makes the folder at the first run).
    public static var metalCacheDefault: String {
        (NSHomeDirectory() as NSString).appendingPathComponent("Library/Caches/ZverDVD/metal")
    }

    /// Whether the bridge keeps its Metal cache in the cache folder chosen (VICTORY_CACHE_DIR) when it is given
    /// no folder of its own: only a folder outside the prefix. The bridge is a Mac library and takes a Mac path
    /// or a `Z:\…` one; a folder inside the prefix goes to the game as `C:\…`, which the bridge drops without
    /// a word, keeping nothing.
    public static func bridgeUsesCaches(of s: Settings, prefix: String) -> Bool {
        !s.cacheDir.isEmpty && Wine.path(s.cacheDir, prefix: prefix).hasPrefix("Z:")
    }

    /// The folder passed as VICTORY_METAL_CACHE: the one chosen, else the launcher's own; nil where a cache
    /// folder the bridge can use is chosen (it keeps its Metal cache there then, and passing ours would move it).
    public static func metalCache(of s: Settings, prefix: String) -> String? {
        if !s.metalCacheDir.isEmpty { return (s.metalCacheDir as NSString).standardizingPath }
        return bridgeUsesCaches(of: s, prefix: prefix) ? nil : metalCacheDefault
    }

    /// - prefix: the Wine prefix the run uses (`prefix(of:repo:)`), to name paths inside it by drive C.
    /// - hdrScreen: whether the screen the game opens on is an HDR one (`HDRScreen`); without it HDR is not passed.
    /// - frameGeneration: what the switch for generated frames sets (`PlayNow.frameGeneration`).
    /// - mode: what the mode has of its own: the two sizes where none is chosen, and what it sets over its profile.
    public static func build(_ s: Settings, prefix: String, numeric: Set<String>, renderSizeOK: Bool, hdrScreen: Bool = false,
                             frameGeneration: [String: String] = [:], mode: [String: String] = [:]) -> [(String, String)] {
        var env: [String: String] = [:]
        for (k, v) in s.flags where k != "VICTORY_TIME_STEP_MAX" {
            env[k] = numeric.contains(k) ? EnvNumber.normalize(v) : v
        }
        // The DualSense switch first: a switch set by hand in Advanced wins over it.
        if s.dualSense {
            for (k, v) in dualSense where env[k] == nil { env[k] = v }
        }
        if let v = s.controls.value, env[Controls.variable] == nil { env[Controls.variable] = v }
        if s.hdr, hdrScreen, env["VICTORY_HDR"] == nil { env["VICTORY_HDR"] = "1" }
        // (Off: the switch alone is left out, as in `PlayNow.environment`.)
        for (k, v) in frameGeneration where env[k] == nil && (s.frameGen || k != PlayNow.frameSwitch) { env[k] = v }
        // The size of the output and of the interface's layout: both always named, never left to a default
        // of the scripts (the mode's own where nothing is chosen; a size set by hand in Advanced through the flags
        // wins).
        if env["VICTORY_OUTPUT"] == nil, !s.output.isEmpty { env["VICTORY_OUTPUT"] = s.output }
        if env["VICTORY_UI_SIZE"] == nil, !s.uiSize.isEmpty { env["VICTORY_UI_SIZE"] = s.uiSize }
        // (Not VICTORY_RENDER_SIZE: with VICTORY_METAL_UPSCALER=metalfx, which the profile has, that one does nothing.)
        if env["VICTORY_FFX_SCALE"] == nil, !s.renderSize.isEmpty, renderSizeOK { env["VICTORY_FFX_SCALE"] = s.renderSize }
        for (k, v) in mode where env[k] == nil { env[k] = v }
        for k in ["VICTORY_OUTPUT", "VICTORY_UI_SIZE"] where env[k] == nil { env[k] = defaultSize }
        if !s.mipDrop.isEmpty { env["VICTORY_METAL_TEX_MIP_DROP"] = s.mipDrop }
        if let t = TimeStep.envValue(s.timeStep) { env["VICTORY_TIME_STEP_MAX"] = t }
        // series-s is the scripts' default: only another console is passed.
        if s.consoleTold != "series-s" { env["VICTORY_CONSOLE"] = s.consoleTold }
        if !s.dataDir.isEmpty { env["VICTORY_DATA_DIR"] = Wine.path(s.dataDir, prefix: prefix) }
        if !s.cacheDir.isEmpty { env["VICTORY_CACHE_DIR"] = Wine.path(s.cacheDir, prefix: prefix) }
        // (A Metal cache set by hand among the flags wins over the field.)
        if env["VICTORY_METAL_CACHE"] == nil, let folder = metalCache(of: s, prefix: prefix) { env["VICTORY_METAL_CACHE"] = folder }
        // (Emptied by hand: the console's 30 is written, not left out, for the game may keep a 60 it had in its settings file.)
        if let v = env["VICTORY_TITLE_SET"], v.trimmingCharacters(in: .whitespaces).isEmpty { env["VICTORY_TITLE_SET"] = "frame_rate_limit=30" }
        var out = env.sorted { $0.key < $1.key }
        // The prefix chosen: the scripts take WINEPREFIX from outside (theirs is target/wineprefix-play).
        if !s.winePrefix.isEmpty { out.insert(("WINEPREFIX", (s.winePrefix as NSString).standardizingPath), at: 0) }
        if !s.logDir.isEmpty { out.insert(("FORJA_LOG_DIR", s.logDir), at: 0) }
        if !s.tag.isEmpty { out.insert(("FORJA_TAG", s.tag), at: 0) }
        return out
    }

    /// The output and the interface's size where none is chosen and the mode names none: as the main list has it.
    public static let defaultSize = "1920x1080"

    /// What the DualSense switch sets: the pad itself, its triggers, motors and haptics. (The second look for a
    /// pad, the pad's prompts, and no mouse or automatic driving beside it are lines of the profile since
    /// 0.3: the profile is made for a pad.)
    public static let dualSense: [(String, String)] = [
        ("VICTORY_DUALSENSE", "1"), ("VICTORY_DS_TRIGGERS", "1"), ("VICTORY_DS_RUMBLE", "1"), ("VICTORY_DS_HAPTICS", "1"),
    ]

    /// The terminal command, in the form the A/B runs are started with (from the repository root).
    public static func command(_ env: [(String, String)], profile: String, exe: String) -> String {
        var parts = env.map { "\($0.0)=\(Wine.shellQuote($0.1))" }
        parts.append("tools/macos/forjavi-play.sh")
        parts.append(profile)
        parts.append(Wine.shellQuote(exe))
        return parts.joined(separator: " ")
    }

    /// What tools/macos/forjavi-play.sh writes into VICTORY_METAL_BUDGET_GB on Macs with 32 GB or less (45% of
    /// the memory, one decimal, with a point whatever the locale: the script sets LC_ALL=C for it).
    public static func scriptBudget(memoryBytes: UInt64) -> String? {
        guard memoryBytes > 0, memoryBytes <= 34_359_738_368 else { return nil }
        return String(format: "%.1f", locale: EnvNumber.posix, Double(memoryBytes) / 1_073_741_824 * 0.45)
    }
}
