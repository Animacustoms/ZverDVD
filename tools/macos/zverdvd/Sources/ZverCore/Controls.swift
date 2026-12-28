/// What the player holds: the window's switch "Controls" and the value of VICTORY_MOUSE it stands for.
public enum Controls: String, CaseIterable, Codable, Sendable {
    /// The profile as it is, made for a pad: nothing is passed.
    case pad
    /// The game's own mouse and keyboard, no stand-in pad between.
    case keyboard

    public static let variable = "VICTORY_MOUSE"

    /// What a run is given for it.
    public var value: String? {
        switch self {
        case .pad: nil
        case .keyboard: "full"
        }
    }

    /// Which of the two a value set by hand is; nil: neither (`direct`, the mouse beside the pad; `1`, as the right stick).
    public init?(value: String) {
        switch value {
        case "0": self = .pad
        case "full": self = .keyboard
        default: return nil
        }
    }

    /// The mouse without the keyboard was a third choice here for a while: whoever has it saved gets the two.
    public init(from decoder: any Decoder) throws {
        let word = try decoder.singleValueContainer().decode(String.self)
        guard let known = word == "mouse" ? .keyboard : Controls(rawValue: word) else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "controls: \(word)"))
        }
        self = known
    }

    /// What of a checkout has to be there for the mouse and keyboard (an older game takes no notice of them).
    public static let sources = ["crates/victory-hle/src/mouse/mod.rs", "crates/victory-hle/src/full/mod.rs"]
}
