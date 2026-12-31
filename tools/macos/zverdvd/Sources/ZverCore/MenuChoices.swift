import Foundation

/// What the player chose in the menu over the game (fn+F10): `menu.ini` in the game's data folder, lines of `key = value`
/// (victory-hle's settings/choices.rs writes it). A variable given for the start wins over it, and it wins over the modes. The
/// launcher says what is there, takes lines out of it, and writes none.
public struct MenuChoices: Equatable, Sendable {
    public static let file = "menu.ini"

    /// The rows, by their keys in the file, with the strings that name them here (Localizable.xcstrings). A test compares the
    /// keys with the game's own table (settings/options.rs).
    public static let names: [(key: String, string: String)] = [
        ("frame_counter", "menu.row.counter"), ("frame_generation", "main.framegen"), ("hdr", "menu.row.hdr"),
        ("hdr_brightness", "menu.row.brightness"), ("hdr_dark_areas", "menu.row.dark"), ("sky_light", "menu.row.sky"),
        ("sky_light_limit", "menu.row.cap"), ("depth_of_field", "menu.row.dof"), ("vignette", "menu.row.vignette"),
        ("dark_edges", "menu.row.edges"), ("heat_haze", "menu.row.haze"), ("aim_vignette", "menu.row.aim"), ("mouse_speed", "menu.row.mouse"),
        ("first_person", "menu.row.firstperson"), ("first_person_angle", "menu.row.angle"),
    ]

    public let text: String
    public init(text: String) { self.text = text }

    private static func key(of line: Substring) -> String? {
        guard let eq = line.firstIndex(of: "=") else { return nil }
        let key = line[..<eq].trimmingCharacters(in: .whitespaces)
        return key.hasPrefix("#") || !names.contains { $0.key == key } ? nil : key
    }

    /// The strings of the rows chosen, in the menu's order.
    public var chosen: [String] {
        let there = Set(text.split(separator: "\n").compactMap(Self.key))
        return Self.names.filter { there.contains($0.key) }.map(\.string)
    }

    /// Without the lines of `keys` (nil: of all rows); every other line stays.
    public func without(_ keys: Set<String>? = nil) -> MenuChoices {
        let left = text.split(separator: "\n", omittingEmptySubsequences: false).filter { line in
            guard let key = Self.key(of: line) else { return true }
            return keys.map { !$0.contains(key) } ?? false
        }
        return MenuChoices(text: left.joined(separator: "\n"))
    }

    public static func load(_ folder: String) -> MenuChoices? {
        (try? String(contentsOfFile: (folder as NSString).appendingPathComponent(file), encoding: .utf8)).map(MenuChoices.init(text:))
    }

    /// Takes the lines of `keys` out of the file in `folder` (nil: of all rows), if any is there.
    public static func forget(_ keys: Set<String>? = nil, in folder: String) {
        guard let was = load(folder) else { return }
        let now = was.without(keys)
        if now != was { try? now.text.write(toFile: (folder as NSString).appendingPathComponent(file), atomically: true, encoding: .utf8) }
    }

    /// What the game's menu is told by a start: which switches the player set by hand (these win over it), its language and the
    /// mode's name.
    public static func told(flags: [String: String], lang: Lang, mode: String) -> [(String, String)] {
        [("VICTORY_GIVEN", flags.keys.sorted().joined(separator: " ")), ("VICTORY_LANG", lang.rawValue), ("VICTORY_MODE_NAME", mode)]
    }
}
