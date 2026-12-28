import Foundation

/// The game's program in the folder a player chooses: they know the folder, not which .exe of it is the one. Only reads.
public enum GameFinder {
    public enum Result: Equatable, Sendable {
        case found(String)
        /// No folder or file there, no .exe in it, or none that is a 64-bit program.
        case unreadable, nothing, notAProgram
    }

    /// The program that the folder's MicrosoftGame.config names (a console's game has one beside it), else the largest .exe,
    /// at the top or up to two folders below. An .exe chosen directly is taken as it is.
    public static func look(at path: String) -> Result {
        let fm = FileManager.default
        var isDir: ObjCBool = false
        guard fm.fileExists(atPath: path, isDirectory: &isDir) else { return .unreadable }
        guard isDir.boolValue else {
            guard path.lowercased().hasSuffix(".exe") else { return .nothing }
            return isProgram(path) ? .found(path) : .notAProgram
        }
        guard (try? fm.contentsOfDirectory(atPath: path)) != nil else { return .unreadable }
        var programs: [(path: String, size: Int)] = []
        var named: [String] = []
        var folders = [(path, 0)]
        var seen = 0
        while !folders.isEmpty, seen < 20_000 {
            let (folder, depth) = folders.removeFirst()
            for name in ((try? fm.contentsOfDirectory(atPath: folder)) ?? []).sorted() where !name.hasPrefix(".") {
                seen += 1
                let file = (folder as NSString).appendingPathComponent(name)
                var dir: ObjCBool = false
                guard fm.fileExists(atPath: file, isDirectory: &dir) else { continue }
                if dir.boolValue {
                    if depth < 2 { folders.append((file, depth + 1)) }
                } else if name.lowercased() == "microsoftgame.config" {
                    named += executables(in: file).map { (folder as NSString).appendingPathComponent($0) }
                } else if name.lowercased().hasSuffix(".exe") {
                    programs.append((file, ((try? fm.attributesOfItem(atPath: file))?[.size] as? NSNumber)?.intValue ?? 0))
                }
            }
        }
        if let program = named.first(where: isProgram) { return .found(program) }
        guard !programs.isEmpty else { return .nothing }
        let largest = programs.sorted { $0.size > $1.size }.first { isProgram($0.path) }
        return largest.map { .found($0.path) } ?? .notAProgram
    }

    /// The names in <Executable Name="..."> of a MicrosoftGame.config, as paths beside it.
    static func executables(in file: String) -> [String] {
        guard let data = FileManager.default.contents(atPath: file), data.count < 1 << 20 else { return [] }
        let text = String(decoding: data, as: UTF8.self)
        return text.matches(of: #/<Executable\b[^>]*?\bName\s*=\s*"([^"]+)"/#)
            .map { String($0.1).replacingOccurrences(of: "\\", with: "/") }
            .filter { !$0.hasPrefix("/") && !$0.contains("..") }
    }

    /// Whether the file is a Windows program for x86-64 (its headers say so).
    static func isProgram(_ path: String) -> Bool {
        guard let h = FileHandle(forReadingAtPath: path) else { return false }
        defer { try? h.close() }
        guard let head = try? h.read(upToCount: 4096), head.count >= 0x40, head[0] == 0x4d, head[1] == 0x5a else { return false }
        let at = Int(head[0x3c]) | Int(head[0x3d]) << 8 | Int(head[0x3e]) << 16 | Int(head[0x3f]) << 24
        guard (try? h.seek(toOffset: UInt64(at))) != nil, let pe = try? h.read(upToCount: 6), pe.count == 6 else { return false }
        return Array(pe) == [0x50, 0x45, 0, 0, 0x64, 0x86]
    }
}
