import Foundation

/// A ready-made engine (tools/macos/install-engine.sh): the folder it is in, laid out as a checkout is, and what its
/// target/engine/engine.json says of it. A checkout has none, whatever lies in its target folder: it is judged by git.
public struct Engine: Decodable, Equatable, Sendable {
    /// Which Wine it was packed with.
    public enum Kind: String, Codable, Sendable {
        /// x86_64, under Rosetta 2.
        case rosetta
        /// ARM64, with Apple's translator inside the process: macOS 27 and newer.
        case arm64

        /// The one for a Mac: the ARM64 one from macOS 27 on, below it the other.
        public init(macOS major: Int) { self = major >= 27 ? .arm64 : .rosetta }

        /// The one a run from a checkout gets: the ARM64 one where macOS can and ./setup.sh built it to its end, as forjavi-play.sh
        /// chooses. `prefix`: the Wine folder chosen by hand, which was made by the other Wine and stays with it.
        public init(checkout root: String, macOS major: Int, prefix: String) {
            self = prefix.isEmpty && Kind(macOS: major) == .arm64 && ArmBuild.isReady(in: root) ? .arm64 : .rosetta
        }

        /// Its folder in the engine.
        public var folder: String { self == .arm64 ? "target/wine-arm64" : "target/wine-cx" }
        /// Its Wine folder in a checkout: forjavi-play.sh's own.
        public var checkoutPrefix: String { self == .arm64 ? "target/wineprefix-arm64" : "target/wineprefix-play" }
        /// The victory.exe a run in this Wine may take: with the ARM64 one the native one and the x86-64 one (which, is
        /// forjavi-play.sh's to say, and there alone).
        public var programs: [String] { [self == .arm64 ? Engine.native : nil, "target/x86_64-pc-windows-gnullvm/release/victory.exe"].compactMap { $0 } }
        public var bridge: String { self == .arm64 ? "target/metal-arm64" : "target/metal-forja" }
        public var bridgeLibrary: String { bridge + "/x86_64-windows/victory_metal.dll" }
        public var bridgeHalf: String { bridge + (self == .arm64 ? "/aarch64-unix/victory_metal.so" : "/x86_64-unix/victory_metal.so") }
        public var converter: String { folder + "/lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib" }
    }

    public var version: String
    public var commit: String?
    public var wine: Kind
    /// Which victory.exe it has: x86_64, or arm64ec,x86_64 (forjavi-play.sh refuses one it does not know).
    public var build: String?
    /// What this game knows and an older one does not ("hdr", "mouse"): in a checkout the sources tell.
    public var knows: [String]?

    /// The victory.exe that is ARM64 code itself.
    public static let native = "target/arm64ec-pc-windows-msvc/release/victory.exe"

    public static func installed(in root: String) -> Engine? {
        let at = { (rel: String) in (root as NSString).appendingPathComponent(rel) }
        guard !root.isEmpty, !FileManager.default.fileExists(atPath: at(".git")),
              let data = FileManager.default.contents(atPath: at("target/engine/engine.json")) else { return nil }
        return try? JSONDecoder().decode(Engine.self, from: data)
    }

    /// Whether the engine of `version` may take the place of what is in `root`: never of a newer one.
    public static func mayInstall(_ version: String, in root: String) -> Bool {
        installed(in: root).map { !isOlder(version, than: $0.version) } ?? true
    }

    /// The engine's file in a release, as install-engine.sh names it.
    public static func archive(_ version: String, _ wine: Kind) -> String { "ZverDVD-engine-\(version)-\(wine.rawValue).tar.xz" }

    /// Where Setup keeps the engine and, apart from it, the Wine folder: an update changes the first and never the second.
    /// (No space in the path: Wine's own scripts are not fond of one.)
    public static func home(_ user: String = NSHomeDirectory()) -> String { (user as NSString).appendingPathComponent("Library/ZverDVD") }
    public static func folder(_ user: String = NSHomeDirectory()) -> String { home(user) + "/engine" }
    /// (Each Wine has a folder of its own: two must not take turns in one.)
    public static func prefix(_ wine: Kind, _ user: String = NSHomeDirectory()) -> String { home(user) + "/wine-" + wine.rawValue }
    /// Puts the engine back that a Mac which went off in the last moment of an update left set aside, with none in its place
    /// (install-engine.sh does the same when it is run).
    public static func recover(_ user: String = NSHomeDirectory()) {
        let fm = FileManager.default, to = folder(user)
        guard !fm.fileExists(atPath: to), fm.fileExists(atPath: to + ".previous/target/engine/engine.json") else { return }
        try? fm.moveItem(atPath: to + ".previous", toPath: to)
    }
    public static func logs(_ user: String = NSHomeDirectory()) -> String { (user as NSString).appendingPathComponent("Library/Logs/ZverDVD") }

    /// What a run in it is given beside the settings' own: which Wine, its folder, the converter that came from the same
    /// .dmg. What the settings already name wins.
    public func environment(root: String, prefix: String, logs: String, over own: [(String, String)]) -> [(String, String)] {
        var add = [("FORJAVI_WINE", wine.rawValue), ("WINEPREFIX", prefix), ("FORJA_LOG_DIR", logs)]
        if wine == .arm64 {
            add += [("FORJAVI_ARM64_PREFIX", prefix), ("VICTORY_MSC_LIB", (root as NSString).appendingPathComponent(wine.converter))]
        }
        return add.filter { new in !own.contains { $0.0 == new.0 } } + own
    }

    /// Whether version `a` is older than `b`, number by number ("0.6.0" and "0.10.0"; what is missing is 0).
    public static func isOlder(_ a: String, than b: String) -> Bool {
        let n = { (s: String) in s.split(separator: ".").map { Int($0) ?? 0 } }
        let (x, y) = (n(a), n(b))
        for i in 0..<max(x.count, y.count) {
            let (p, q) = (i < x.count ? x[i] : 0, i < y.count ? y[i] : 0)
            if p != q { return p < q }
        }
        return false
    }
}

/// How far install-engine.sh is, or ./setup.sh --app, from its lines.
public struct EngineProgress: Equatable, Sendable {
    /// 0: not begun; 1 to `steps` as the script counts them.
    public var step = 0
    public let steps: Int
    /// Of the download, 0 to 100.
    public var percent = 0
    /// The script's word for why it ended, and that it ended well.
    public var error: String?
    public var ready = false

    public init(steps: Int = 5) { self.steps = steps }

    public mutating func read(_ line: String) {
        let parts = line.split(separator: " ", maxSplits: 3).map(String.init)
        guard let word = parts.first else { return }
        switch word {
        case "STEP": if parts.count >= 3, let n = Int(parts[1]), (1...steps).contains(n) { step = n }
        case "PROGRESS": if parts.count == 2, let p = Int(parts[1]) { percent = min(100, max(0, p)) }
        case "ERROR": if parts.count == 2 { error = parts[1] }
        case "READY": ready = true
        default: break
        }
    }

    /// The whole of it, 0 to 1: the download is most of the wait.
    public var share: Double {
        if ready { return 1 }
        let begins = [0, 0, 0.80, 0.82, 0.90, 0.95]
        return step == 1 ? 0.8 * Double(percent) / 100 : begins[min(5, max(0, step))]
    }
}

/// Apple's Game Porting Toolkit as install-engine.sh --look found it: "TOOLKIT ok 4.0 beta 4".
public struct Toolkit: Equatable, Sendable {
    /// busy: the file is whole, and macOS does not open it just now.
    public enum Kind: String, Sendable { case ok, old, other, broken, busy }
    public var path: String
    public var kind: Kind
    /// From its name; empty where that says none.
    public var version: String

    public init(path: String, kind: Kind, version: String) { (self.path, self.kind, self.version) = (path, kind, version) }

    public init?(path: String, said: String) {
        guard let line = said.split(separator: "\n").last(where: { $0.hasPrefix("TOOLKIT ") }) else { return nil }
        let parts = line.split(separator: " ", maxSplits: 2).map(String.init)
        guard parts.count >= 2, let kind = Kind(rawValue: parts[1]) else { return nil }
        self.init(path: path, kind: kind, version: parts.count == 3 ? parts[2].trimmingCharacters(in: .whitespaces) : "")
    }

    /// The toolkits in a folder, the newest first. (A browser gives the file this name only when all of it is there.)
    public static func files(in folder: String) -> [String] {
        let fm = FileManager.default
        let names = ((try? fm.contentsOfDirectory(atPath: folder)) ?? []).filter { $0.hasPrefix("Game_Porting_Toolkit") && $0.hasSuffix(".dmg") }
        let dated = names.map { name -> (String, Date) in
            let path = (folder as NSString).appendingPathComponent(name)
            return (path, (try? fm.attributesOfItem(atPath: path))?[.modificationDate] as? Date ?? .distantPast)
        }
        return dated.sorted { $0.1 > $1.1 }.map(\.0)
    }
}

/// How far the preparing of the shaders is, from forjavi-play.sh's lines (ZV_TRANSLATE_AHEAD=1).
public enum ShaderProgress {
    /// 0 to 1; nil: the line says nothing of it.
    public static func share(_ line: String) -> Double? {
        guard line.hasPrefix("forjavi-play: shaders: "), line.hasSuffix("%)"), let open = line.lastIndex(of: "("),
              let p = Int(line[line.index(after: open)...].dropLast(2)), (0...100).contains(p) else { return nil }
        return Double(p) / 100
    }

    public static func begins(_ line: String) -> Bool { line.hasPrefix("forjavi-play: translating the shaders before") }
    /// Done, skipped or given up: the game starts next.
    public static func ends(_ line: String) -> Bool { line.hasPrefix("forjavi-play: translate ahead: ") }
}

/// What a player may send us of a failed setup, by hand: nothing goes anywhere by itself.
public enum SetupReport {
    public static func text(version: String, mac: String, wine: Engine.Kind, error: String, log: String, home: String = NSHomeDirectory()) -> String {
        let end = log.split(separator: "\n", omittingEmptySubsequences: false).suffix(60).joined(separator: "\n")
        return hiding(home, in: "ZverDVD \(version)\n\(mac)\nWine: \(wine.rawValue)\nError: \(error)\n\n\(end)\n")
    }

    /// The text with the home folder as "~", as a Mac path and as Wine writes it, and the account's name in no other path.
    public static func hiding(_ home: String, in text: String) -> String {
        let name = (home as NSString).lastPathComponent
        guard home.hasPrefix("/"), !name.isEmpty, name != "/" else { return text }
        let wine = home.replacingOccurrences(of: "/", with: "\\")
        var out = text
        for (long, short) in [("Z:" + wine, "~"), (wine, "~"), (home, "~"), ("/\(name)/", "/~/"), ("\\\(name)\\", "\\~\\")] {
            out = out.replacingOccurrences(of: long, with: short, options: .caseInsensitive)
        }
        return out
    }
}
