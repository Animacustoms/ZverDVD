import Foundation
import os

/// Building in the folder that is played from: what ./setup.sh says of it (`--check`, `--app`), and whether what it makes for the
/// ARM64 Wine is ready.
public enum ArmBuild {
    /// What builds, in the top folder of a checkout.
    public static let script = "setup.sh"

    /// Whether the ARM64 Wine of the checkout can be played with: the same rule as in forjavi-play.sh. Its Wine folder is what
    /// ./setup.sh puts in place last, and names Apple's translator; without it that build is not finished.
    public static func isReady(in root: String) -> Bool {
        let at = { (rel: String) in (root as NSString).appendingPathComponent(rel) }
        guard !root.isEmpty, FileManager.default.isExecutableFile(atPath: at(Engine.Kind.arm64.folder + "/bin/wine")) else { return false }
        return namesTranslator(at(Engine.Kind.arm64.checkoutPrefix + "/system.reg"))
    }

    /// (Asked with every drawing of the window, and the file has some megabytes: read again only when it is another.)
    private static let known = OSAllocatedUnfairLock(initialState: [String: (Date, Int, Bool)]())
    private static func namesTranslator(_ file: String) -> Bool {
        guard let facts = try? FileManager.default.attributesOfItem(atPath: file), let date = facts[.modificationDate] as? Date, let size = facts[.size] as? Int else { return false }
        if let had = known.withLock({ $0[file] }), had.0 == date, had.1 == size { return had.2 }
        let found = (try? Data(contentsOf: URL(fileURLWithPath: file), options: .mappedIfSafe))?.range(of: Data("libcrossarchitecture.dll".utf8)) != nil
        known.withLock { $0[file] = (date, size, found) }
        return found
    }

    /// Puts in place what a setup had made and was cut off from putting there (tools/macos/setup-place.sh does it, for the launch
    /// script and for setup.sh too). Without its note there is nothing to do.
    public static func putInPlace(in root: String) {
        let at = { (rel: String) in (root as NSString).appendingPathComponent(rel) }
        guard !root.isEmpty, FileManager.default.fileExists(atPath: at("target/setup-place")) else { return }
        // (The window waits for it: where another one is at it, the launch script waits, and says so.)
        _ = Programs.run("/usr/bin/env", ["ZV_PLACING_LIMIT=1", "/bin/sh", at("tools/macos/setup-place.sh")], limit: 60)
    }
}

/// What this Mac lacks for building, from `./setup.sh --check`: lines of "CHECK <what> <word> ...", the last "CHECK end".
public struct BuildCheck: Equatable, Sendable {
    /// In the order they are asked of the player.
    public enum Lack: String, CaseIterable, Sendable {
        case running, space, rosetta, tools, licence, toolsOld = "tools_old", brew, foreign
    }

    public var lacks: [Lack] = []
    /// In GB.
    public var needs = 0, free = 0
    /// Apple's files are in the Wine already: no .dmg is asked for.
    public var hasToolkit = false

    /// nil: it did not say all of it, as a setup.sh that knows no --check does (it ends with its usage and does nothing).
    public init?(_ output: String) {
        var words: [String: [String]] = [:]
        for line in output.split(separator: "\n") where line.hasPrefix("CHECK ") {
            let parts = line.split(separator: " ").dropFirst().map(String.init)
            if let what = parts.first { words[what] = Array(parts.dropFirst()) }
        }
        guard words["end"] != nil, let space = words["space"], space.count == 2, let needs = Int(space[0]), let free = Int(space[1]) else { return nil }
        (self.needs, self.free) = (needs, free)
        hasToolkit = words["toolkit"] == ["there"]
        let said = { (what: String, word: String) in words[what] == [word] }
        lacks = Lack.allCases.filter {
            switch $0 {
            case .running: said("game", "running")
            case .space: free < needs
            case .rosetta: !said("rosetta", "ok")
            case .tools: !said("tools", "ok") && !said("tools", "licence") && !said("tools", "old")
            case .licence: said("tools", "licence")
            case .toolsOld: said("tools", "old")
            case .brew: !said("brew", "ok")
            case .foreign: !said("place", "ok")
            }
        }
    }

    public init(lacks: [Lack], needs: Int, free: Int, hasToolkit: Bool) { (self.lacks, self.needs, self.free, self.hasToolkit) = (lacks, needs, free, hasToolkit) }
}
