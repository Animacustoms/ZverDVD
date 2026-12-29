import Foundation

/// What this Mac can carry, by its chip and its memory, and what the main window offers it. The owner's decisions of
/// 27 December 2026: three levels; no buttons that are of no use to a Mac; "Ultra" and "Quality" offered to no Mac with less than 32 GB
/// and to none without a Max chip; a Pro with 16 or 18 GB is of the base level, which has "Balanced" and
/// "Speed"; "Speed" is on every Mac without exception (28 December); and all of it, on any Mac, in Advanced.
public struct MacLevel: Equatable, Sendable {
    /// (The highest first.)
    public enum Tier: String, CaseIterable, Sendable { case max, pro, base }

    public let tier: Tier
    /// The memory of the whole Mac, in bytes.
    public let memory: UInt64

    /// - chip: `machdep.cpu.brand_string`, "Apple M1 Max".
    /// - gpuCores: `gpu-core-count` of the graphics, for an "Apple M…" whose name says no more. Any other name is `base`.
    public init(chip: String, gpuCores: Int?, memory: UInt64) {
        let chips = Tier(chip: chip) ?? (chip.hasPrefix("Apple M") ? Tier(gpuCores: gpuCores) : nil) ?? .base
        // The chip's own level, or the first below it that this much memory is enough for.
        tier = Tier.allCases.drop { $0 != chips }.first { memory >= (Self.offers[$0]?.memory ?? 0) << 30 } ?? .base
        self.memory = memory
    }

    /// What the main window shows: its modes, and its rows and buttons beside those that are always there (Frame
    /// generation, in every mode by the owner's word of 28 December; HDR, Controls, Play, Folders, Music, Advanced). What is
    /// not shown there is in Advanced.
    public struct Offer: Equatable, Sendable {
        /// The least memory of the level, in GB.
        var memory: UInt64
        public var modes: [PlayMode]
        public var parts: Set<Part>
        /// Everything, as in the approved picture.
        public var full: Bool { parts.count == Part.allCases.count }
    }

    public enum Part: CaseIterable, Sendable { case render, output, benchmark }

    /// The modes of the base level, of the one above it, and of any Mac that is not known.
    static let baseModes: [PlayMode] = [.play, .speed]

    /// The one place that says which level is offered what.
    static let offers: [Tier: Offer] = [
        .max: Offer(memory: 32, modes: PlayMode.allCases, parts: Set(Part.allCases)),
        .pro: Offer(memory: 24, modes: baseModes, parts: []),
        .base: Offer(memory: 0, modes: baseModes, parts: []),
    ]

    public var offer: Offer { Self.offers[tier] ?? Offer(memory: 0, modes: Self.baseModes, parts: []) }
}

extension MacLevel.Tier {
    /// By the whole name, "Apple M" with a number and nothing or one of three words after it: an "Apple A18 Pro" (MacBook Neo,
    /// 5 graphics cores) is no Pro of these. nil: another name.
    init?(chip: String) {
        guard let m = chip.wholeMatch(of: #/Apple M\d+(?: (Pro|Max|Ultra))?/#) else { return nil }
        switch m.1 {
        case nil: self = .base
        case "Pro"?: self = .pro
        default: self = .max
        }
    }

    /// From how many graphics cores on such a chip counts as which level, the most first.
    static let fromCores: [(Int, MacLevel.Tier)] = [(24, .max), (14, .pro)]

    init?(gpuCores: Int?) {
        guard let gpuCores, let found = Self.fromCores.first(where: { gpuCores >= $0.0 }) else { return nil }
        self = found.1
    }
}
