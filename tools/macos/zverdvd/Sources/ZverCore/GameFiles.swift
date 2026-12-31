import Foundation

/// Whether the game's large files are all there and look whole: a hint for who copied or downloaded them, and no more. Nothing is
/// forbidden by it and nothing written. A file that a mod has changed is not told of: there is no list of sizes or sums here.
///
/// - Missing: the game's folder has a list of its own files (layout_….xml, for whichever version it is); an archive or a set of
///   textures named there is not.
/// - Not whole, by what no finished archive we know looks like: empty, zeros where it begins or in all of its last
///   part (room taken beforehand, not filled yet), or a length of whole 64 KiB blocks (a copy that was broken off; a finished
///   archive has such a length once in 4096). One cut off at another length is not seen: the archives do not say in the open how
///   long they are.
public struct GameFiles: Equatable, Sendable {
    /// Paths in the game's folder, as its list has them.
    public var missing: [String] = []
    public var cut: [String] = []

    public init(missing: [String] = [], cut: [String] = []) { (self.missing, self.cut) = (missing, cut) }

    public var isWhole: Bool { missing.isEmpty && cut.isEmpty }

    /// Looks in the folder of the game's program. Nil: it cannot be read. (Some 80 names and 1 MB at each archive's end; yet not for
    /// the main thread: the disk may be an outer one that sleeps.)
    public static func look(beside exe: String) -> GameFiles? {
        let folder = (exe as NSString).deletingLastPathComponent
        guard exe.hasPrefix("/"), FileManager.default.fileExists(atPath: exe) else { return nil }
        var names = Names()
        guard let top = names.of(folder) else { return nil }
        // (Two lists: of two editions, and it is not known which this is.)
        let lists = top.values.filter { $0.lowercased().hasPrefix("layout_") && $0.lowercased().hasSuffix(".xml") }
        var wanted = lists.count == 1 ? listed(in: (folder as NSString).appendingPathComponent(lists[0])) : []
        if wanted.isEmpty { wanted = top.values.filter { $0.lowercased().hasSuffix(".rpf") }.sorted() }
        var out = GameFiles()
        for file in wanted {
            switch names.find(file, in: folder) {
            case .missing: out.missing.append(file)
            case .unknown: break
            case .there(let path):
                switch state(path) {
                case .missing: out.missing.append(file)
                case .cut: out.cut.append(file)
                case .whole: break
                }
            }
        }
        return out
    }

    /// The archives and sets of textures a layout_….xml names, as paths in the game's folder. (Pictures and libraries are left out:
    /// the game runs without the first, and has ours for most of the others.)
    static func listed(in file: String) -> [String] {
        guard let data = FileManager.default.contents(atPath: file), data.count < 4 << 20 else { return [] }
        let text = String(decoding: data, as: UTF8.self)
        var out: [String] = []
        for group in text.matches(of: #/<FileGroup\b[^>]*>/#) {
            guard let into = group.0.firstMatch(of: #/\bDestinationPath\s*=\s*"([^"]*)"/#)?.1,
                  let name = group.0.firstMatch(of: #/\bInclude\s*=\s*"([^"]+)"/#)?.1 else { continue }
            let parts = "\(into)\\\(name)".replacingOccurrences(of: "\\", with: "/").split(separator: "/").map(String.init).filter { $0 != "." }
            let path = parts.joined(separator: "/")
            guard !parts.contains(".."), !path.contains("*"), [".rpf", ".ttpf"].contains(where: path.lowercased().hasSuffix), !out.contains(path) else { continue }
            out.append(path)
        }
        return out
    }

    enum State { case missing, cut, whole }

    /// (What cannot be read is taken for whole.)
    static func state(_ path: String) -> State {
        var s = stat()
        // (A link to a disk that is not there: the game does not find it either.)
        guard stat(path, &s) == 0 else { return errno == ENOENT ? .missing : .whole }
        guard s.st_mode & S_IFMT == S_IFREG else { return .whole }
        let size = Int(s.st_size)
        if size == 0 { return .cut }
        guard path.lowercased().hasSuffix(".rpf") else { return .whole }
        if size % (64 << 10) == 0 { return .cut }
        // (SF_DATALESS: the file is in iCloud, and reading it would fetch all of it.)
        guard s.st_flags & 0x4000_0000 == 0, let h = FileHandle(forReadingAtPath: path) else { return .whole }
        defer { try? h.close() }
        let last = min(size, 1 << 20)
        guard let head = try? h.read(upToCount: 4), (try? h.seek(toOffset: UInt64(size - last))) != nil, let tail = try? h.read(upToCount: last) else { return .whole }
        if head.count == 4, head.allSatisfy({ $0 == 0 }) { return .cut }
        return tail.count >= 64 << 10 && tail.allSatisfy { $0 == 0 } ? .cut : .whole
    }

    /// The names in the folders looked into, by their small letters: the game does not tell the two kinds apart, a Mac's disk may.
    private struct Names {
        enum Found { case there(String), missing, unknown }
        private var known: [String: [String: String]?] = [:]

        mutating func of(_ folder: String) -> [String: String]? {
            if let names = known[folder] { return names }
            let names = (try? FileManager.default.contentsOfDirectory(atPath: folder)).map { Dictionary($0.map { ($0.lowercased(), $0) }, uniquingKeysWith: { a, _ in a }) }
            known[folder] = .some(names)
            return names
        }

        mutating func find(_ file: String, in folder: String) -> Found {
            var path = folder
            for part in file.split(separator: "/") {
                guard let names = of(path) else { return .unknown }
                guard let name = names[part.lowercased()] else { return .missing }
                path = (path as NSString).appendingPathComponent(name)
            }
            return .there(path)
        }
    }
}
