import Foundation

/// The window's modes, in its order: from the heaviest to the fastest (the owner's word of 28 December 2026).
public enum PlayMode: String, CaseIterable, Sendable {
    /// The profile zverdvd, with what the person sets and nothing else.
    case ultra
    /// The same profile with the lines of `PlayNow.qualityPath` over it: its sizes, a simpler world.
    case max
    /// Everything is set already; only generated frames and HDR are chosen. What a new player has.
    case play
    /// The profile zverdvd_eco with the lines of `PlayNow.speedPath` over it: drawn smaller, and the world nearer.
    case speed

    /// Its name in the window, the same in every language (the owner's words of 27 and 28 December 2026). The names of the
    /// cases are those of before: "i just want to play now" and Max. "Balanced" was "Recommended" in 0.6.0, where another mode,
    /// the profile zverdvd_eco by itself, had the name; the two are one now. "Ultra" is what "Quality" was there.
    public var title: String {
        switch self {
        case .play: "Balanced"
        case .max: "Quality"
        case .ultra: "Ultra"
        case .speed: "Speed"
        }
    }

    /// The launch script's profile. (Of "Balanced", but on a Mac with little memory: `PlayNow.isSmall`.)
    public var profile: String { self == .speed ? ScriptProfile.ecoName : ScriptProfile.name }

    var letters: String {
        switch self {
        case .play: "BALA"
        case .max: "QUAL"
        case .ultra: "ULTR"
        case .speed: "FAST"
        }
    }
}

/// "Balanced": the zverdvd profile with the lines of tools/macos/zverdvd/play-now.txt over it (on a Mac
/// with little memory another set, `isSmall`), and nothing of what the person has set under the
/// others but the folders. Those settings stay as they are, for the way back.
public enum PlayNow {
    /// Whether this mode is, on a Mac with this much memory (24 GB or less), the profile zverdvd_eco with `smallSet` over it.
    /// Generated frames and HDR are the switches either way. The owner's decision of 25 December 2026.
    public static func isSmall(memory: UInt64, hasEco: Bool) -> Bool { hasEco && memory > 0 && memory <= 25_769_803_776 }

    /// The sizes there: today those zverdvd_eco has itself.
    /// Not seen in the game yet, with generated frames or without, nor with HDR.
    static let smallSizes = ["VICTORY_OUTPUT": "1664x936", "VICTORY_UI_SIZE": "1664x936", "VICTORY_FFX_SCALE": "1024x576"]

    /// All that is passed over zverdvd_eco there: the sizes, and the list's lines for generated frames, for the pad and
    /// for how the picture is put on the screen (its pixels, its shape).
    static func smallSet(_ list: [String: String]) -> [String: String] {
        let named = Set(EnvBuilder.dualSense.map(\.0) + ["VICTORY_PRESENT_SCALE", "VICTORY_PRESENT_FIT"])
        return smallSizes.merging(list.filter { $0.key.hasPrefix("VICTORY_FRAMEGEN") || named.contains($0.key) }) { size, _ in size }
    }

    /// The outputs to choose from in this mode, but on a Mac where it is the smaller one: the list's own first.
    public static let outputs = ["1920x1080", "1664x936"]

    /// What this mode passes over its profile; nil: no list was found.
    /// - output: the one chosen of `outputs`; with it go the interface's size and how sharp far trees are, and nothing else. The
    ///   list's own stays where nothing is chosen, or something that is not among them.
    public static func set(small: Bool, list: [String: String]?, output: String = "") -> [String: String]? {
        if small { return list.map(smallSet) }
        guard outputs.contains(output), let own = list, output != own["VICTORY_OUTPUT"] else { return list }
        var over = own
        (over["VICTORY_OUTPUT"], over["VICTORY_UI_SIZE"]) = (output, output)
        if !["", "0"].contains(own["VICTORY_FAR_TREES"] ?? ""), let drawn = own["VICTORY_FFX_SCALE"].flatMap(size), let shown = size(output) {
            over["VICTORY_FAR_TREES"] = String(format: "%.2f", locale: EnvNumber.posix, log2(Double(drawn.0) / Double(shown.0)))
        }
        return over
    }

    /// The list, from the repository's root.
    public static let listPath = "tools/macos/zverdvd/play-now.txt"
    /// The same of what "Quality" sets over zverdvd, and "Speed" over zverdvd_eco.
    public static let qualityPath = "tools/macos/zverdvd/quality.txt"
    public static let speedPath = "tools/macos/zverdvd/speed.txt"

    /// What "Speed" sets on a Mac of this level. A value that begins with "max:" is for a Max chip alone: "Speed" has not run with it
    /// on another, and zverdvd_eco, which is under it, leaves it out for the same reason. (forjavi-play.sh has the same rule, for who
    /// starts from a Terminal; here it is so that the window shows what counts.)
    public static func speed(_ list: [String: String]?, on tier: MacLevel.Tier) -> [String: String]? {
        list?.compactMapValues { !$0.hasPrefix("max:") ? $0 : tier == .max ? String($0.dropFirst(4)) : nil }
    }

    /// The list each level of Mac takes. One and the same so far: a set for the weaker Macs is still to be made with the owner,
    /// and is then a file beside this one, named here and copied into the app by build.sh. (Whose profile is under it is
    /// `isSmall`'s to say, by the memory, as before.)
    static let lists: [MacLevel.Tier: String] = [.max: listPath, .pro: listPath, .base: listPath]
    public static func listPath(for tier: MacLevel.Tier) -> String { lists[tier] ?? listPath }

    /// Counters, logs and pictures of a run: never in the list (they cost time, and are for looking into a fault).
    public static let instruments: Set<String> = [
        "VICTORY_MEMORY_COUNT", "VICTORY_MEMORY_LEDGER", "VICTORY_METAL_ALIAS_REPORT", "VICTORY_METAL_UPSCALER_CLAMP_COUNT", "VICTORY_METAL_SHOT",
        "VICTORY_METAL_MEMLOG",
    ]

    /// The list at `path` in the checkout `root`, else the copy in the app; nil where neither is there or it does not set `size`.
    public static func load(root: String, path: String = listPath, size: String = "VICTORY_OUTPUT", bundled: URL?) -> [String: String]? {
        let own = root.isEmpty ? nil : URL(fileURLWithPath: root).appendingPathComponent(path)
        for url in [own, bundled].compactMap({ $0 }) {
            if let list = ScriptProfile.load(from: url)?.values, list[size] != nil { return list }
        }
        return nil
    }

    /// What a run in this mode is given: the list, without generated frames unless they are turned on (the lines beside the
    /// switch stay: they do nothing without it, and the menu over the game can turn it on while the game runs), HDR
    /// where it is on and the screen has it, what the player holds, and the folders.
    public static func environment(_ s: Settings, list: [String: String], prefix: String, hdrScreen: Bool) -> [(String, String)] {
        var own = Settings()
        own.flags = list
        if !s.playFrameGen { own.flags.removeValue(forKey: frameSwitch) }
        own.flags.removeValue(forKey: "VICTORY_HDR")
        own.hdr = s.playHDR
        own.controls = s.controls
        (own.dataDir, own.cacheDir, own.metalCacheDir, own.winePrefix) = (s.dataDir, s.cacheDir, s.metalCacheDir, s.winePrefix)
        (own.logDir, own.tag) = (s.logDir, s.tag)
        return EnvBuilder.build(own, prefix: prefix, numeric: [], renderSizeOK: false, hdrScreen: hdrScreen)
    }

    /// The one that turns them on; the others only say how.
    public static let frameSwitch = "VICTORY_FRAMEGEN"

    /// The list's lines about generated frames: the switch in the other modes sets the same.
    public static func frameGeneration(_ list: [String: String]?) -> [String: String] {
        (list ?? [:]).filter { $0.key.hasPrefix("VICTORY_FRAMEGEN") }
    }

    /// The size drawn for `output`: `scale` is VICTORY_FFX_SCALE, a size or a share of each side (none, or one the game
    /// refuses, below half or above all of it: its own 2/3).
    public static func render(output: String, scale: String?) -> String? {
        if let named = scale, size(named) != nil { return takes(named, of: output) ? named : render(output: output, scale: nil) }
        let share = scale.flatMap { Float($0) }.map { (0.5...1).contains($0) } == false ? nil : scale
        guard let o = size(output), let (w, h) = ScriptProfile.render(output: o, share: share) else { return nil }
        return "\(w)x\(h)"
    }

    /// Whether the game takes `drawn` as VICTORY_FFX_SCALE for `output`: of its shape, half of it to all of it, reached by one
    /// share in `Float` (resolution.rs, parse_ffx_scale).
    public static func takes(_ drawn: String, of output: String) -> Bool {
        guard let (w, h) = size(drawn), let (ow, oh) = size(output), ow > 0 else { return false }
        let first = Float(w) / Float(ow)
        return [first, first.nextUp].contains { s in
            (0.5...1).contains(s) && Int(Float(ow) * s) == w && Int(Float(oh) * s) == h
        }
    }

    /// The sizes there are to choose from for `output`, the smallest first: those the game takes, with sides that divide by 8.
    public static func drawn(for output: String) -> [String] {
        guard let (w, h) = size(output), w > 0, h > 0 else { return [] }
        return stride(from: 8, through: w, by: 8).compactMap { side in
            guard side * h % w == 0, side * h / w % 8 == 0 else { return nil }
            let named = "\(side)x\(side * h / w)"
            return takes(named, of: output) ? named : nil
        }
    }

    static func size(_ s: String) -> (Int, Int)? {
        let parts = s.lowercased().split(separator: "x")
        guard parts.count == 2, let w = Int(parts[0]), let h = Int(parts[1]) else { return nil }
        return (w, h)
    }

    /// The line at the window's foot: the version, the mode, the output's height, generated frames, HDR.
    public static func serial(_ mode: PlayMode, output: String, frameGeneration: Bool, hdr: Bool) -> String {
        let height = size(output).map { String(format: "%04d", $0.1) } ?? "AUTO"
        return ["ZV" + Release.short.filter(\.isNumber), mode.letters, height, frameGeneration ? "FGEN" : "NOFG", hdr ? "HDR1" : "HDR0"].joined(separator: "-")
    }
}
