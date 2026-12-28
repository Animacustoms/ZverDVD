/// The launcher's version, for the window. build.sh has the same in the app's Info.plist; a test compares them.
public enum Release {
    public static let version = "0.6.0"
    /// The address of the folder that has the engines of this version and their .sha256: the release's own page (the word of this
    /// port's owner, 28 December 2026). It is asked only when an engine is installed. nil: there is none, and Setup is not offered.
    /// (`--engine-from <folder>` names another for a check.)
    public static let engineAddress: String? = "https://github.com/Animacustoms/ZverDVD_M1_Max/releases/download/zverdvd-v0.6.0"
    /// Where the camera at the foot of the main window leads, letter for letter. The player's own browser opens it; the launcher
    /// itself asks nothing of the network for it.
    public static let instagram = "https://www.instagram.com/mister.twisteer/"
    /// "0.6".
    public static var short: String { version.split(separator: ".").prefix(2).joined(separator: ".") }
}
