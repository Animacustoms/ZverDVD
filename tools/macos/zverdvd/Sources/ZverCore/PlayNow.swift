import Foundation

/// The window's three modes.
public enum PlayMode: String, CaseIterable, Sendable {
    /// Everything is set already; only generated frames and HDR can be turned off.
    case play
    /// The profile zverdvd, with what the person sets.
    case max
    /// The profile zverdvd_eco, the same way.
    case pro
    /// The same profile, drawn smaller still: with the line of `PlayNow.speedPath` over it.
    case speed

    /// Its name in the window, the same in every language (the owner's words of 27 December 2026; the names of the cases are
    /// those of before, "i just want to play now", Max and Pro).
    public var title: String {
        switch self {
        case .play: "Recommended"
        case .max: ScriptProfile.title(ScriptProfile.name)
        case .pro: ScriptProfile.title(ScriptProfile.ecoName)
        case .speed: "Speed"
        }
    }

    /// The launch script's profile.
    public var profile: String { self == .pro || self == .speed ? ScriptProfile.ecoName : ScriptProfile.name }

    var letters: String {
        switch self {
        case .play: "RECO"
        case .max: "QUAL"
        case .pro: "BALA"
        case .speed: "FAST"
        }
    }
}

/// "Recommended": the zverdvd profile with the lines of tools/macos/zverdvd/play-now.txt over it (on a Mac
/// with little memory another set, where `onSmallMacs` says so), and nothing of what the person has set under the
/// others but the folders. Those settings stay as they are, for the way back.
public enum PlayNow {
    /// What this mode is on a Mac with 24 GB or less: `.pro`, the profile zverdvd_eco with `smallSet` over it; `.max`
    /// would be the same as on every other. Generated frames and HDR are the switches either way. The owner's decision of 25 December 2026.
    public static let onSmallMacs = PlayMode.pro

    /// The mode whose profile a run has here.
    public static func base(memory: UInt64, hasEco: Bool, onSmallMacs: PlayMode = onSmallMacs) -> PlayMode {
        hasEco && memory > 0 && memory <= 25_769_803_776 ? onSmallMacs : .max
    }

    /// The sizes there: today those zverdvd_eco has itself.
    /// Not seen in the game yet, with generated frames or without, nor has Pro been run with HDR on record.
    static let smallSizes = ["VICTORY_OUTPUT": "1664x936", "VICTORY_UI_SIZE": "1664x936", "VICTORY_FFX_SCALE": "1024x576"]

    /// All that is passed over zverdvd_eco there: the sizes, and the list's lines for generated frames, for the pad and
    /// for how the picture is put on the screen (its pixels, its shape).
    static func smallSet(_ list: [String: String]) -> [String: String] {
        let named = Set(EnvBuilder.dualSense.map(\.0) + ["VICTORY_PRESENT_SCALE", "VICTORY_PRESENT_FIT"])
        return smallSizes.merging(list.filter { $0.key.hasPrefix("VICTORY_FRAMEGEN") || named.contains($0.key) }) { size, _ in size }
    }

    /// What this mode passes over the profile of `base`; nil: no list was found.
    public static func set(base: PlayMode, list: [String: String]?) -> [String: String]? { base == .pro ? list.map(smallSet) : list }

    /// The list, from the repository's root.
    public static let listPath = "tools/macos/zverdvd/play-now.txt"
    /// The same of what "Speed" sets over zverdvd_eco.
    public static let speedPath = "tools/macos/zverdvd/speed.txt"

    /// The list each level of Mac takes. One and the same so far: a set for the weaker Macs is still to be made with the owner,
    /// and is then a file beside this one, named here and copied into the app by build.sh. (Whose profile is under it is
    /// `base`'s to say, by the memory, as before.)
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

    /// What a run in this mode is given: the list, without its lines for generated frames where they are turned off, HDR
    /// where it is on and the screen has it, what the player holds, and the folders.
    public static func environment(_ s: Settings, list: [String: String], prefix: String, hdrScreen: Bool) -> [(String, String)] {
        var own = Settings()
        own.flags = list
        if !s.playFrameGen { for name in frameGeneration(list).keys { own.flags.removeValue(forKey: name) } }
        own.flags.removeValue(forKey: "VICTORY_HDR")
        own.hdr = s.playHDR
        own.controls = s.controls
        (own.dataDir, own.cacheDir, own.metalCacheDir, own.winePrefix) = (s.dataDir, s.cacheDir, s.metalCacheDir, s.winePrefix)
        (own.logDir, own.tag) = (s.logDir, s.tag)
        return EnvBuilder.build(own, prefix: prefix, numeric: [], renderSizeOK: false, hdrScreen: hdrScreen)
    }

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
