import Foundation

/// The game's data folder (VICTORY_DATA_DIR): one `<title id>/{saves, storage, temp}` per title. Where the field
/// is empty the game keeps it in the Wine prefix (`%LOCALAPPDATA%\victory\data`), which a new prefix has empty: a
/// run from the launcher then starts the game from its beginning (the owner's first run from 0.3.0 did, 22
/// December 2026). So the launcher shows the folder a run would use and how many saves it holds, and warns where
/// there are none.
public enum DataFolder {
    /// The data folder to name for an engine new to this player, so that they find the saves they have: `earlier` is the
    /// one their runs used until now, `new` the engine's own. nil: nothing to name. The folder is used where it is: nothing
    /// is copied, moved or written over; one chosen by hand stays chosen, and saves already beside the new engine too.
    public static func keep(chosen: String, earlier: String?, new: String) -> String? {
        guard chosen.isEmpty, let earlier, earlier != new, (saves(in: earlier) ?? 0) > 0, (saves(in: new) ?? 0) == 0 else { return nil }
        return earlier
    }

    /// Whether `earlier` stays the data folder where only the Wine folder is changed: it has something in it, and it is not that
    /// `new` alone has saves.
    public static func stays(_ earlier: String, new: String) -> Bool {
        guard earlier != new, (try? FileManager.default.contentsOfDirectory(atPath: earlier))?.contains(where: { !$0.hasPrefix(".") }) == true else { return false }
        return (saves(in: earlier) ?? 0) > 0 || (saves(in: new) ?? 0) == 0
    }

    /// Earlier saves that a run would not use, to be told of while they are there: the game saves in its new folder too as
    /// soon as it has begun anew, and who then heard no more of the old ones would think them gone. nil: none, or a folder was
    /// chosen by hand.
    public static func other(chosen: String, earlier: String?, new: String) -> (folder: String, count: Int)? {
        guard chosen.isEmpty, let earlier, earlier != new, let count = saves(in: earlier), count > 0 else { return nil }
        return (earlier, count)
    }

    /// The save files in `base`, of all its titles together; nil when no title there has a saves folder (or the
    /// folder is not there at all). Files are counted, at any depth: the game makes `saves/<user id>/` at its
    /// first start, before anything is saved, so the folders alone say nothing.
    public static func saves(in base: String) -> Int? {
        let fm = FileManager.default
        let titles = (try? fm.contentsOfDirectory(atPath: base))?.filter { !$0.hasPrefix(".") } ?? []
        var found = false
        var n = 0
        for title in titles {
            let saves = ((base as NSString).appendingPathComponent(title) as NSString).appendingPathComponent("saves")
            var isDir: ObjCBool = false
            guard fm.fileExists(atPath: saves, isDirectory: &isDir), isDir.boolValue else { continue }
            found = true
            for case let rel as String in fm.enumerator(atPath: saves) ?? FileManager.DirectoryEnumerator() {
                if (rel as NSString).lastPathComponent.hasPrefix(".") { continue }
                var d: ObjCBool = false
                if fm.fileExists(atPath: (saves as NSString).appendingPathComponent(rel), isDirectory: &d), !d.boolValue { n += 1 }
            }
        }
        return found ? n : nil
    }
}
