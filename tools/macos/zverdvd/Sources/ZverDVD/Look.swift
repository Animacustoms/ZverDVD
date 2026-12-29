import AppKit
import SwiftUI
import ZverCore

/// The windows' look: pixels of an evening in the 80s. Colours, shapes and styles only.
enum Look {
    static let back = color(0x1a1240), steel = color(0x2a1c5c), edge = color(0x5a3f98), dark = color(0x120a2a), panel = color(0x1d1347)
    static let amber = color(0xffb070), claw = color(0xff7fa8), aqua = color(0x6fe3f2)
    static let text = color(0xf7ecff), soft = color(0xc3b2e4), dim = color(0xa493c9), warm = color(0xffd9a8), value = color(0x8ff0fa)
    static let line = color(0x43307a), low = color(0x1b1142), ink = color(0x2a0f3f), ink2 = color(0x4a1d48)

    static func color(_ rgb: UInt32) -> Color {
        Color(.sRGB, red: Double(rgb >> 16 & 255) / 255, green: Double(rgb >> 8 & 255) / 255, blue: Double(rgb & 255) / 255)
    }

    /// Menlo comes with macOS (nothing of it is in the app) and has the Cyrillic letters.
    static func font(_ size: CGFloat, bold: Bool = false) -> Font { .custom(bold ? "Menlo-Bold" : "Menlo", fixedSize: size) }

    /// The sunset of a chosen or a main button: four bands, no blend.
    static let sunset = bands([0xffd07a, 0xffb070, 0xff8f78, 0xff6f96])
    /// The same with gold in it, of the chosen "Ultra" alone (the owner's choice of 28 December 2026).
    static let gold = bands([0xffe79a, 0xffd06a, 0xffae5e, 0xf78a6e])
    /// The same of one that went wrong.
    static let trouble = bands([0xff9a8a, 0xff7a86, 0xf0588a, 0xd8437f])

    private static func bands(_ c: [UInt32]) -> LinearGradient {
        var stops: [Gradient.Stop] = []
        for (i, from) in [0, 0.22, 0.46, 0.72].enumerated() {
            let to = [0.22, 0.46, 0.72, 1][i]
            stops += [Gradient.Stop(color: color(c[i]), location: from), Gradient.Stop(color: color(c[i]), location: to)]
        }
        return LinearGradient(stops: stops, startPoint: .top, endPoint: .bottom)
    }
}

/// A rectangle whose corners go in steps of 2 points, as one of large pixels.
struct Stepped: Shape {
    func path(in r: CGRect) -> Path {
        Path { p in
            let (l, t, e, b) = (r.minX, r.minY, r.maxX, r.maxY)
            p.addLines([
                CGPoint(x: l, y: t + 4), CGPoint(x: l + 2, y: t + 4), CGPoint(x: l + 2, y: t + 2), CGPoint(x: l + 4, y: t + 2), CGPoint(x: l + 4, y: t),
                CGPoint(x: e - 4, y: t), CGPoint(x: e - 4, y: t + 2), CGPoint(x: e - 2, y: t + 2), CGPoint(x: e - 2, y: t + 4), CGPoint(x: e, y: t + 4),
                CGPoint(x: e, y: b - 4), CGPoint(x: e - 2, y: b - 4), CGPoint(x: e - 2, y: b - 2), CGPoint(x: e - 4, y: b - 2), CGPoint(x: e - 4, y: b),
                CGPoint(x: l + 4, y: b), CGPoint(x: l + 4, y: b - 2), CGPoint(x: l + 2, y: b - 2), CGPoint(x: l + 2, y: b - 4), CGPoint(x: l, y: b - 4),
            ])
            p.closeSubpath()
        }
    }
}

/// A key's body: a dark outline, and within it a light edge above and a shade below.
struct Key<Fill: ShapeStyle>: View {
    var fill: Fill
    var top: Color, left: Color, bottom: Color, right: Color
    var foot: CGFloat = 4

    var body: some View {
        ZStack {
            Stepped().fill(Look.dark)
            Rectangle().fill(fill)
                .overlay(alignment: .trailing) { right.frame(width: 2) }
                .overlay(alignment: .bottom) { bottom.frame(height: foot) }
                .overlay(alignment: .leading) { left.frame(width: 2) }
                .overlay(alignment: .top) { top.frame(height: 2) }
                .clipShape(Stepped()).padding(2)
        }
    }
}

extension Key where Fill == Color {
    static var plain: Key { Key(fill: Look.steel, top: Look.edge, left: Look.line, bottom: Look.low, right: Look.low) }
    /// A sunk board, for what is read and set.
    static var board: Key { Key(fill: Look.panel, top: Look.color(0x140c35), left: Look.color(0x140c35), bottom: Look.color(0x4a3585), right: Look.color(0x3a2a70), foot: 2) }
}

extension Key where Fill == LinearGradient {
    static var sunset: Key { Key(fill: Look.sunset, top: Look.color(0xfff0c0), left: Look.color(0xffdca0), bottom: Look.color(0xb83a78), right: Look.color(0xd85a88)) }
    static var gold: Key { Key(fill: Look.gold, top: Look.color(0xfff8d8), left: Look.color(0xfff0c0), bottom: Look.color(0xb0503c), right: Look.color(0xd0704c)) }
    static var trouble: Key { Key(fill: Look.trouble, top: Look.color(0xffd0c0), left: Look.color(0xffb0a8), bottom: Look.color(0x9a2a68), right: Look.color(0xb83a78)) }
}

/// A button's answer to the pointer and to a press; dimmed while it cannot be pressed, unless its own look says so.
private struct Pressed: ViewModifier {
    var down: Bool
    var dims = true
    @State private var over = false
    @Environment(\.isEnabled) private var enabled

    func body(content: Content) -> some View {
        content
            .brightness(over && enabled ? 0.06 : 0)
            .offset(y: down ? 2 : 0)
            .opacity(enabled || !dims ? 1 : 0.45)
            .onHover { over = $0 }
    }
}

/// An ordinary key.
struct SteelButton: ButtonStyle {
    var height: CGFloat = 28
    var mark: Color = Look.color(0xeaddfb)

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(Look.font(height > 40 ? 12.5 : 11.5)).foregroundStyle(mark).lineLimit(1).fixedSize()
            .padding(.horizontal, height > 40 ? 15 : 12).padding(.bottom, 3).frame(height: height)
            .background(Key.plain)
            .contentShape(Rectangle())
            .modifier(Pressed(down: configuration.isPressed))
    }
}

/// A button that is only its words, underlined with dots.
struct QuietButton: ButtonStyle {
    var color: Color
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(Look.font(11)).foregroundStyle(color.opacity(!enabled ? 0.4 : configuration.isPressed ? 0.6 : 1)).lineLimit(1).fixedSize()
            .padding(.vertical, 4)
            .overlay(alignment: .bottom) { DottedLine() }
            .contentShape(Rectangle())
    }
}

/// The one main key of a window.
struct PlayButton: ButtonStyle {
    var size: CGFloat = 19

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(Look.font(size, bold: true)).tracking(size > 18 ? 5 : 3).foregroundStyle(Look.ink).lineLimit(1).minimumScaleFactor(0.5)
            .padding(.horizontal, 15).padding(.bottom, 3).frame(maxWidth: .infinity).frame(height: 52)
            .background(Key.sunset)
            .contentShape(Rectangle())
            .modifier(Pressed(down: configuration.isPressed))
    }
}

/// A cassette on the shelf: a mode, or a step of the setup.
struct TapeButton: ButtonStyle {
    var chosen: Bool
    var gold = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.horizontal, 14).padding(.bottom, 2)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .background { if chosen { gold ? Key.gold : Key.sunset } else { Key.plain } }
            .contentShape(Rectangle())
            .modifier(Pressed(down: configuration.isPressed))
    }
}

/// A row of values of which one is lit; `chosen` nil: none of them.
struct Choice<Value: Hashable>: View {
    var options: [(Value, String)]
    var chosen: Value?
    var lit: Color = Look.amber
    var pick: (Value) -> Void
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        HStack(spacing: 0) {
            ForEach(options, id: \.0) { option in
                let on = option.0 == chosen
                Button { pick(option.0) } label: {
                    Text(option.1).font(Look.font(11, bold: on)).foregroundStyle(on ? Look.ink : Look.color(0x8d7bb8)).lineLimit(1).fixedSize()
                        .padding(.horizontal, 10).padding(.top, 4).padding(.bottom, 5)
                        .background {
                            if on {
                                lit.overlay(alignment: .top) { Color.white.opacity(0.6).frame(height: 2) }
                                    .overlay(alignment: .bottom) { Look.color(0x7a2f80).opacity(0.55).frame(height: 2) }
                            } else {
                                Look.dark
                            }
                        }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
        .opacity(enabled ? 1 : 0.5)
    }
}

/// A picture of a few large dots: `#` is one.
struct DotIcon: View {
    var rows: [String]
    var color: Color
    var dot: CGFloat = 2

    static let tick = [".......#", "......##", "#....##.", "##..##..", ".####...", "..##...."]
    static let cross = ["##..##", ".####.", "..##..", "..##..", ".####.", "##..##"]
    static let play = ["##......", "####....", "#####...", "#######.", "########", "########", "#######.", "#####...", "####....", "##......"]
    static let stop = ["########", "########", "########", "########", "########", "########", "########", "########"]
    static let warn = ["...##...", "...##...", "..#..#..", "..#..#..", ".##..##.", ".######.", "###..###", "########"]
    static let folder = ["####.....", "#########", "#.......#", "#.......#", "#.......#", "#########"]
    static let down = ["#####", ".###.", "..#.."]
    /// A camera with rounded corners: the lens, and the light of the finder above it.
    static let camera = ["..#########..", ".#.........#.", "#........#..#", "#....###....#", "#...#...#...#", "#..#.....#..#", "#..#.....#..#",
                         "#..#.....#..#", "#...#...#...#", "#....###....#", "#...........#", ".#.........#.", "..#########.."]

    var body: some View {
        Canvas { g, _ in
            for (j, row) in rows.enumerated() {
                for (i, c) in row.enumerated() where c == "#" {
                    g.fill(Path(CGRect(x: CGFloat(i) * dot, y: CGFloat(j) * dot, width: dot, height: dot)), with: .color(color))
                }
            }
        }
        .frame(width: CGFloat(rows.first?.count ?? 0) * dot, height: CGFloat(rows.count) * dot)
        .accessibilityHidden(true)
    }
}

/// A small cassette, 21 by 14 dots, with a stripe of its own.
struct Tape: View {
    var stripe: Color

    var body: some View {
        Canvas { g, _ in
            func fill(_ x: Int, _ y: Int, _ w: Int, _ h: Int, _ c: Color) {
                g.fill(Path(CGRect(x: x * 2, y: y * 2, width: w * 2, height: h * 2)), with: .color(c))
            }
            let white = Look.color(0xf4ebff)
            fill(0, 0, 21, 14, Look.dark)
            fill(1, 1, 19, 12, white)
            fill(1, 2, 19, 2, stripe)
            fill(1, 4, 19, 1, Look.color(0xa05ac0))
            fill(4, 6, 13, 4, Look.dark)
            fill(5, 7, 2, 2, white)
            fill(14, 7, 2, 2, white)
            fill(9, 7, 3, 2, Look.color(0x6b4a9a))
            fill(6, 12, 9, 1, Look.dark)
        }
        .frame(width: 42, height: 28)
        .accessibilityHidden(true)
    }

    /// Of the setup's steps, in their order.
    static let steps = [Look.color(0xffc46e), Look.color(0xff7fa8), Look.color(0x6fe3f2), Look.color(0xb48cff)]
    static let stripes: [PlayMode: Color] = [.ultra: Look.color(0xffc83c), .max: Look.color(0xff7fa8), .play: Look.color(0x6fe3f2),
                                             .speed: Look.color(0xb48cff)]
}

/// The dotted line under a row.
struct DottedLine: View {
    var body: some View {
        Canvas { g, size in
            for x in stride(from: CGFloat(0), to: size.width, by: 6) { g.fill(Path(CGRect(x: x, y: 0, width: 2, height: 2)), with: .color(Look.line)) }
        }
        .frame(height: 2).accessibilityHidden(true)
    }
}

/// The boxes of Advanced, Folders and Extra flags in the same frame.
struct FramedBox: GroupBoxStyle {
    func makeBody(configuration: Configuration) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            configuration.label.font(Look.font(12.5, bold: true)).foregroundStyle(Look.amber)
            configuration.content
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Look.panel).overlay { Rectangle().strokeBorder(Look.line, lineWidth: 2) }
    }
}

extension View {
    /// The look for a window or a sheet other than the main one.
    func dressed() -> some View {
        self.font(Look.font(12)).foregroundStyle(Look.text).tint(Look.claw)
            .groupBoxStyle(FramedBox()).buttonStyle(SteelButton())
            .background(Look.back)
            .preferredColorScheme(.dark)
    }
}

extension View {
    /// Drawn from the window's upper edge, under its title bar, which is not seen. (With ignoresSafeArea the window was made
    /// higher than the picture by that bar, and had an empty strip at its foot.)
    func underTheTitle() -> some View { padding(.top, Snapshot.folder == nil ? -WindowFrame.title : 0) }
}

/// The main window itself: no system frame, only what is drawn, and moved by any place of it that is no control. Tells
/// whether it can be seen.
struct WindowFrame: NSViewRepresentable {
    /// The height of a window's title bar.
    static let title = NSWindow.frameRect(forContentRect: .zero, styleMask: [.titled]).height
    var seen: (Bool) -> Void

    final class Probe: NSView {
        var seen: (Bool) -> Void = { _ in }
        private var watches: [NSObjectProtocol] = []

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            watches.forEach(NotificationCenter.default.removeObserver)
            watches = []
            guard let window, Snapshot.folder == nil else { return }
            window.styleMask.insert(.fullSizeContentView)
            window.styleMask.remove(.resizable)
            window.titlebarAppearsTransparent = true
            window.titleVisibility = .hidden
            for b in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] { window.standardWindowButton(b)?.isHidden = true }
            window.isOpaque = false
            window.backgroundColor = .clear
            window.isMovableByWindowBackground = true
            window.collectionBehavior.insert(.fullScreenNone)
            let tell = { [weak self, weak window] in
                guard let self, let window else { return }
                self.seen(window.occlusionState.contains(.visible) && !window.isMiniaturized)
            }
            for name in [NSWindow.didChangeOcclusionStateNotification, NSWindow.didMiniaturizeNotification, NSWindow.didDeminiaturizeNotification] {
                watches.append(NotificationCenter.default.addObserver(forName: name, object: window, queue: .main) { _ in tell() })
            }
        }

        deinit { watches.forEach(NotificationCenter.default.removeObserver) }
    }

    func makeNSView(context: Context) -> Probe {
        let v = Probe()
        v.seen = seen
        return v
    }

    func updateNSView(_ v: Probe, context: Context) { v.seen = seen }
}
