import Foundation

/// tools/macos/zverdvd/about.json: one line on what each switch does, for every switch the profiles, the modes and the launch
/// script set (`{"NAME": {"ru": …, "en-GB": …, "pt-BR": …, "uk": …}}`). Shown under the switch in Advanced.
public enum About {
    public static let path = "tools/macos/zverdvd/about.json"

    /// The checkout's texts over the app's copy: an older checkout has none, or not all of them.
    public static func load(root: String, bundled: URL?) -> [String: LText] {
        let own = root.isEmpty ? nil : URL(fileURLWithPath: root).appendingPathComponent(path)
        return [bundled, own].compactMap { $0 }.reduce(into: [:]) { all, url in
            guard let data = try? Data(contentsOf: url), let texts = try? JSONDecoder().decode([String: LText].self, from: data) else { return }
            all.merge(texts) { _, own in own }
        }
    }

    public struct Row: Identifiable, Hashable, Sendable {
        public var id: String { name }
        public var name: String
        public var value: String
        public var text: String
    }

    /// The switches of `values` by name, each with its line; with `search` those that have it in the name or in the line.
    public static func rows(_ values: [String: String], texts: [String: LText], search: String, lang: Lang) -> [Row] {
        let wanted = search.trimmingCharacters(in: .whitespaces)
        return values.sorted { $0.key < $1.key }
            .map { Row(name: $0.key, value: $0.value, text: texts[$0.key]?(lang) ?? "") }
            .filter { row in wanted.isEmpty || [row.name, row.text].contains { $0.localizedCaseInsensitiveContains(wanted) } }
    }
}
