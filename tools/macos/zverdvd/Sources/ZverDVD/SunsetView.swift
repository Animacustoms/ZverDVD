import CoreGraphics
import ZverCore
import SwiftUI

/// The launcher's picture (`Sunset`). It moves only while `moving`; else it is one still picture.
struct SunsetView: View {
    var moving: Bool
    /// Where the car is to be; it drives there.
    var car = Sunset.carPlace
    var broken = false
    /// The music's bands now (none: no music).
    var levels: () -> [Double] = { [] }
    @State private var began = Date()
    @State private var from = Sunset.carPlace
    @State private var left = Date.distantPast

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30, paused: !moving)) { line in
            let t = moving ? line.date.timeIntervalSince(began) : Self.stillAt
            if let image = Sunset.frame(at: t, levels: moving ? levels() : [], car: place(at: line.date), broken: broken).image {
                Image(decorative: image, scale: 1).interpolation(.none).resizable()
            }
        }
        .frame(width: CGFloat(Sunset.fullWidth), height: CGFloat(Sunset.fullHeight))
        .onAppear { from = car }
        .onChange(of: car) { old, _ in (from, left) = (place(at: .now, to: old), .now) }
        .accessibilityElement().accessibilityLabel(Text(verbatim: "ZverDVD"))
    }

    /// The moment a still picture shows.
    static let stillAt = 2.3

    private func place(at now: Date, to end: Int? = nil) -> Int {
        let end = end ?? car, part = min(1, max(0, now.timeIntervalSince(left) / 1.2))
        guard moving, part < 1 else { return end }
        return from + Int(Double(end - from) * part * part * (3 - 2 * part))
    }
}

/// The sea under the road, for the window's lower part; below it, its deepest colour.
struct SeaView: View {
    private static let image = Sunset.sea.image

    var body: some View {
        // (Laid over the colour, which has the place's own size: a place lower than the picture shows its upper part, and the
        // picture does not go up over the road.)
        Look.color(Sunset.deep).overlay(alignment: .top) {
            if let image = Self.image {
                Image(decorative: image, scale: 1).interpolation(.none).resizable()
                    .frame(width: CGFloat(Sunset.sea.width * 2), height: CGFloat(Sunset.sea.height * 2))
            }
        }
        .clipped()
    }
}

extension Dots {
    /// As Core Graphics has it, a dot a pixel.
    var image: CGImage? {
        let data = dots.withUnsafeBytes { Data($0) }
        guard let provider = CGDataProvider(data: data as CFData), let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        let info = CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
        return CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4, space: space,
                       bitmapInfo: info, provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
    }
}
