import Foundation

/// Whether a run is ARM or x86 code, as the main window says before it, and why it is x86 on a Mac that can do the other. The
/// choice is forjavi-play.sh's (which Wine, and which victory.exe); this is the same rule, and a test compares the two.
public struct HowItRuns: Equatable, Sendable {
    public enum Kind: String, CaseIterable, Sendable {
        /// The native victory.exe in the ARM64 Wine: the game's own code alone is translated.
        case arm
        /// The x86-64 victory.exe in the ARM64 Wine: ours is translated as well.
        case translated
        /// The Wine under Rosetta 2, which has the x86-64 one alone.
        case rosetta

        /// The same words in every language.
        public var title: String {
            switch self {
            case .arm: "ARM"
            case .translated: "x86 (ARM Wine)"
            case .rosetta: "x86 (Rosetta)"
            }
        }

        /// The parts by their names, as the script's line has them: for the performance test's report.
        public var parts: String {
            switch self {
            case .arm: "victory.exe native, Wine arm64"
            case .translated: "victory.exe x86_64, Wine arm64"
            case .rosetta: "victory.exe x86_64, Wine rosetta"
            }
        }

        /// The script's own line in a run's log: "forjavi-play: runs as: victory.exe native, Wine arm64".
        public init?(line: String) {
            let begins = "forjavi-play: runs as: "
            guard line.hasPrefix(begins), let kind = Self.allCases.first(where: { $0.parts == line.dropFirst(begins.count) }) else { return nil }
            self = kind
        }
    }

    /// What would have to be otherwise for ARM; each has its words in the window ("runs.why.<it>").
    public enum Why: String, CaseIterable, Sendable {
        /// FORJAVI_EXE names the x86-64 one.
        case exe
        /// The checkout has no ARM64 Wine.
        case built
        /// A Wine folder was chosen by hand: that is the other Wine's.
        case folder
        /// The ready-made engine is the one for Rosetta 2.
        case engine
    }

    public var kind: Kind
    /// nil: it is ARM, or this macOS has x86 alone (before 27), where nothing is wrong.
    public var why: Why?

    public init(kind: Kind, why: Why? = nil) { (self.kind, self.why) = (kind, why) }

    /// - exe: FORJAVI_EXE.
    /// - built: whether the checkout has the ARM64 Wine; engine: whether it is a ready-made engine and no checkout.
    public init(wine: Engine.Kind, macOS major: Int, exe: String?, built: Bool, engine: Bool) {
        if wine == .rosetta {
            self.init(kind: .rosetta, why: Engine.Kind(macOS: major) == .rosetta ? nil : engine ? .engine : built ? .folder : .built)
        } else if exe == "x86_64" {
            self.init(kind: .translated, why: .exe)
        } else {
            self.init(kind: .arm)
        }
    }
}
