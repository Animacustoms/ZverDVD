import Foundation

/// A picture in memory, a number a dot: 0xffRRGGBB.
public struct Dots: Equatable, Sendable {
    public let width: Int, height: Int
    public private(set) var dots: [UInt32]

    init(_ width: Int, _ height: Int, _ color: UInt32 = 0) {
        (self.width, self.height) = (width, height)
        dots = [UInt32](repeating: 0xff00_0000 | color, count: width * height)
    }

    subscript(x: Int, y: Int) -> UInt32 {
        get { dots[y * width + x] & 0xff_ffff }
        set {
            guard x >= 0, y >= 0, x < width, y < height else { return }
            dots[y * width + x] = 0xff00_0000 | newValue
        }
    }

    /// Fills from one corner to the other, both included; what is outside the picture is left out.
    mutating func fill(_ x0: Int, _ y0: Int, _ x1: Int, _ y1: Int, _ color: UInt32) {
        let (left, right, top, bottom) = (max(0, x0), min(width - 1, x1), max(0, y0), min(height - 1, y1))
        guard left <= right, top <= bottom else { return }
        for y in top...bottom {
            for i in y * width + left...y * width + right { dots[i] = 0xff00_0000 | color }
        }
    }

    /// Each dot `n` by `n`.
    func larger(_ n: Int) -> Dots {
        var out = Dots(width * n, height * n)
        for y in 0..<out.height {
            for x in 0..<out.width { out.dots[y * out.width + x] = dots[y / n * width + x / n] }
        }
        return out
    }
}

/// The launcher's picture: a road by the sea at sunset, drawn dot by dot in code. The world is 379 by 120 dots, shown twice
/// as large; the car on it is drawn at the full size, 758 by 240.
public enum Sunset {
    public static let width = 379, height = 120
    /// The size of what `frame` gives.
    public static let fullWidth = width * 2, fullHeight = height * 2
    static let horizon = 84, road = 95
    static let sun = (x: 318, y: 45, r: 30)

    /// Where the car stands by itself (its left edge, in dots of the full size).
    public static let carPlace = 236

    /// The picture `t` seconds on.
    /// - levels: how loud the music's bands are now, 0 to 1 (`Levels`): the near houses' windows go by them. Empty: they
    ///   are lit as they are.
    /// - car: the car's left edge.
    /// - broken: the car stands with its hazard lights on, and so does the world.
    public static func frame(at time: Double, levels: [Double] = [], car: Int = carPlace, broken: Bool = false) -> Dots {
        let t = broken ? 3.4 : time
        var im = still
        stars(&im, t)
        houses(&im, far, period: 460, shift: t * 7, base: horizon, body: 0xe8586c, edge: 0xf27a6a, lit: 0xffa070, dim: 0xe8586c, levels: [])
        houses(&im, near, period: 520, shift: t * 16, base: horizon + 2, body: 0x8c2f74, edge: 0xb03c80, lit: 0xffd86a, dim: 0xa53d7c, levels: levels)
        shore(&im, t)
        street(&im, t)
        word(&im, t)
        var out = im.larger(2)
        if !broken { streaks(&out, t, behind: car) }
        drive(&out, t, car, broken: broken, blink: broken && sin(time * 6) >= 0)
        return out
    }

    // MARK: What never moves

    private static let still: Dots = {
        var im = Dots(width, height)
        for y in 0..<horizon + 2 { for x in 0..<width { im[x, y] = sky(x, y) } }
        for dy in -sun.r...sun.r {
            let w = Int(Double(sun.r * sun.r - dy * dy).squareRoot()), k = Double(dy + sun.r) / Double(2 * sun.r)
            im.fill(sun.x - w, sun.y + dy, sun.x + w, sun.y + dy, k < 0.30 ? 0xfff0a0 : k < 0.55 ? 0xffd65a : k < 0.78 ? 0xffa848 : 0xff7a50)
        }
        // Three marks of claws go through the sun: the sky is seen in them.
        for dx in [-13, 1, 15] {
            for i in (3 - sun.r)..<(sun.r - 2) {
                let swell = 3.6 * sin(Double.pi * Double(i + sun.r) / Double(2 * sun.r)) + Double(wrap(i * 7, 3)) * 0.4
                let w = max(1, Int(swell.rounded(.toNearestOrEven)))
                let from = Int((Double(sun.x + dx) - Double(i) * 0.42).rounded(.toNearestOrEven))
                for x in from..<from + w where (x - sun.x) * (x - sun.x) + i * i <= sun.r * sun.r { im[x, sun.y + i] = sky(x, sun.y + i) }
            }
        }
        return im
    }()

    /// The order in which dots of two colours mix.
    static let mix: [Double] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5].map { $0 / 16 }

    private static let skies: [UInt32] = [0x1a1238, 0x2b1a55, 0x4a2370, 0x7a2f80, 0xb03c80, 0xdc4f74, 0xf5705e, 0xff9a52, 0xffc65e]
    private static func sky(_ x: Int, _ y: Int) -> UInt32 {
        let wave = Double(y) + 2.5 * sin(Double(x) / 43) + 1.5 * sin(Double(x) / 17 + 2)
        let v = wave / Double(horizon + 2) * Double(skies.count - 1)
        let i = Int((v + (mix[y % 4 * 4 + x % 4] - 0.5) * 0.55 + 0.5).rounded(.down))
        return skies[min(max(i, 0), skies.count - 1)]
    }

    // MARK: The sky and the town

    /// x, y and how a star is.
    private static let starList = numbers("""
        343 25 18,266 1 595,94 19 224,1 21 776,88 25 155,20 28 302,96 20 292,314 21 299,122 18 583,234 22 747,258 4 350,0 9 81,209 5 489,262 25 526,
        364 19 168,121 27 499,362 15 652,64 12 280,217 31 159,220 26 643,75 9 334,260 33 835,302 21 922,176 30 316,310 19 974,78 13 551,120 6 702,
        58 24 443,257 4 699,256 28 776,254 27 702,343 6 205,94 7 17,79 27 573,229 11 958,123 25 156,153 9 652,11 9 286,263 29 230,206 5 421,277 4 544,
        153 1 495,58 31 711,335 23 278,227 25 35,260 0 773,85 7 788,1 0 703,323 30 374,378 23 29,80 14 428,266 15 635,61 4 22,267 1 540,187 16 865,
        45 13 93,62 29 953,335 32 585,27 3 954,294 16 358,161 9 894,327 24 141,270 11 762,52 31 471,154 22 153,239 32 761,176 22 268,182 3 161,
        259 3 56,71 15 767
        """)

    private static func stars(_ im: inout Dots, _ t: Double) {
        for s in starList {
            let (x, y, p) = (s[0], s[1], Double(s[2]) / 1000)
            if sin(t * (1.5 + p * 2) + p * 40) > -0.5 { im[x, y] = p > 0.75 ? 0x7fe9ff : 0xb79be0 }
            if p > 0.94 {
                im.fill(x - 1, y, x + 1, y, 0xfff0a0)
                im.fill(x, y - 1, x, y + 1, 0xfff0a0)
            }
        }
    }

    /// Houses: x, width, height, and what is on the roof (1 a storey, 2 a mast, 3 a slope).
    private static let far = numbers("""
        0 23 11 0,23 14 22 3,38 12 11 1,51 20 17 1,71 21 21 0,92 18 16 3,111 17 16 2,129 14 21 3,145 23 14 1,169 21 21 3,190 25 10 0,217 25 14 0,
        242 12 24 2,255 15 17 0,272 18 10 1,292 19 15 1,311 20 20 2,333 24 13 2,358 15 14 1,375 16 21 2,391 17 23 3,409 12 20 0,423 24 16 3
        """)
    private static let near = numbers("""
        0 18 10 3,19 25 20 2,44 23 11 1,69 24 9 2,93 28 27 3,122 29 15 0,152 23 21 3,175 29 10 1,206 19 22 1,226 31 25 3,258 31 28 0,289 20 19 3,
        310 31 15 3,342 27 12 2,371 30 26 3,401 28 17 2,429 16 9 3,447 20 17 0,467 29 22 0,496 24 26 3
        """)

    private static func houses(_ im: inout Dots, _ list: [[Int]], period: Int, shift: Double, base: Int,
                               body: UInt32, edge: UInt32, lit: UInt32, dim: UInt32, levels: [Double]) {
        let moved = wrap(shift, Double(period))
        for (n, house) in list.enumerated() {
            let (x, w, h) = (house[0], house[1], house[2])
            for q in [0, period] {
                let a = Int((Double(x) - moved).rounded(.toNearestOrEven)) + q
                if a > width || a + w < 0 { continue }
                let y = base - h
                im.fill(a, y, a + w - 1, base, body)
                im.fill(a + w - 1, y, a + w - 1, base, edge)
                switch house[3] {
                case 1: im.fill(a + w / 4, y - 4, a + 3 * w / 4, y, body)
                case 2: im.fill(a + w / 2, y - 8, a + w / 2, y, body)
                case 3: for i in 0..<w { im.fill(a + i, y - 5 * i / (w - 1), a + i, y, body) }
                default: break
                }
                let rows = max(1, (h - 4) / 4)
                for r in 0..<rows {
                    for c in 0..<(w - 4) / 4 {
                        let on = levels.isEmpty ? (n * 31 + r * 17 + c * 7) % 5 < 2
                            : Double(rows - r) <= levels[n % levels.count] * Double(rows) && (n + r * 3 + c * 5) % 7 != 0
                        im.fill(a + 3 + c * 4, y + 3 + r * 4, a + 4 + c * 4, y + 4 + r * 4, on ? lit : dim)
                    }
                }
            }
        }
    }

    // MARK: The shore and the road

    private static let palms = [(20, 52, 1), (44, 40, -1), (150, 60, 1), (236, 46, -1), (262, 58, 1), (372, 50, 1), (420, 38, -1), (520, 62, -1)]
    private static let leaves: [(Double, Int)] = [(-2.95, 17), (-2.35, 16), (-1.75, 12), (-1.2, 13), (-0.7, 16), (-0.1, 17), (2.75, 13), (0.4, 13)]

    private static func shore(_ im: inout Dots, _ t: Double) {
        im.fill(0, horizon + 2, width, road, 0x5b2a80)
        for i in 0..<46 {
            let y = horizon + 3 + i % 7
            let x = Int(wrap(Double(i * 83) - t * Double(18 + i % 7 * 5), Double(width + 30)) - 20)
            im.fill(x, y, x + 5 + i % 6, y, abs(x - sun.x) < 34 ? 0xffb060 : 0x9a4296)
        }
        for q in [0, 600] {
            for (x, h, lean) in palms {
                let a = Double(x) - wrap(t * 62, 600) + Double(q)
                if a > -30, a < Double(width + 30) { palm(&im, a, h, Double(lean) * 5, sway: 0.8 * sin(t * 1.7 + Double(x))) }
            }
        }
        for x in 0..<width {
            let u = Int(Double(x) + t * 62)
            im.fill(x, road - 2 - u * 7919 % 11 % 4 - (u % 23 < 9 ? 2 : 0), x, road, 0x3a1450)
        }
    }

    private static func palm(_ im: inout Dots, _ x: Double, _ h: Int, _ lean: Double, sway: Double) {
        let c: UInt32 = 0x3a1450, base = road - 1
        for i in 0..<h {
            let k = Double(i) / Double(h), px = Int(x + lean * k * k + sway * k * k * 2)
            im.fill(px, base - i, px + (k < 0.5 ? 2 : 1), base - i, c)
        }
        let tx = x + lean + sway * 2, ty = Double(base - h)
        for (a, long) in leaves {
            for i in 0..<long {
                let k = Double(i) / Double(long), fx = tx + cos(a) * Double(i), fy = ty + sin(a) * Double(i) * 0.75 + 11 * k * k + sway * k
                im.fill(Int(fx), Int(fy - 1), Int(fx), Int(fy), c)
                if i > 2 { im.fill(Int(fx), Int(fy), Int(fx), Int(fy + 2 + Double(i % 2) * 2 * (1 - abs(k - 0.5))), c) }
            }
        }
        for (dy, w) in [(-1, 1), (0, 2), (1, 2), (2, 2), (3, 1)] { im.fill(Int(tx) - w, Int(ty) + dy, Int(tx) + w, Int(ty) + dy, c) }
    }

    private static func street(_ im: inout Dots, _ t: Double) {
        im.fill(0, road, width, height, 0x43307a)
        im.fill(0, road, width, road, 0xff7a6a)
        im.fill(0, road + 1, width, road + 1, 0x2a1a4e)
        for i in 0..<80 {
            let y = road + 3 + i * 37 % (height - road - 3), v = Double(120 + (y - road) * 7)
            im[Int(wrap(Double(i) * 61.7 - t * v, Double(width))), y] = i % 2 != 0 ? 0x5a449a : 0x33235f
        }
        for k in -1..<6 {
            let x = Int((Double(k * 78) - wrap(t * 250, 78)).rounded(.down))
            for row in 0..<4 { im.fill(x + 3 - row, height - 8 + row, x + 37 - row, height - 8 + row, 0xffd070) }
        }
        for q in 0..<3 {
            let x = Int((Double(q * 300) - wrap(t * 150, 300)).rounded(.down)) + 40
            im.fill(x, road - 44, x, road, 0x2a0f45)
            for i in 0...11 { im[x + i, road - 44 - i * 2 / 11] = 0x2a0f45 }
            im.fill(x + 9, road - 46, x + 14, road - 45, 0x7ff0ff)
        }
    }

    // MARK: The word

    private static let letters: [Character: [String]] = [
        "Z": ["11111", "00011", "00110", "00100", "01100", "11000", "11111"], "V": ["10001", "10001", "10001", "10001", "11011", "01110", "00100"],
        "E": ["11111", "10000", "10000", "11110", "10000", "10000", "11111"], "R": ["11110", "10001", "10001", "11110", "10110", "10011", "10001"],
        "D": ["11110", "11001", "11001", "11001", "11001", "11001", "11110"],
    ]
    private static let cell = 5
    private static let wordCells: [(x: Int, y: Int, row: Int)] = {
        var out: [(x: Int, y: Int, row: Int)] = []
        for (n, letter) in "ZVERDVD".enumerated() {
            for (j, row) in (letters[letter] ?? []).enumerated() {
                for (i, dot) in row.enumerated() where dot == "1" {
                    out.append((x: 16 + n * (6 * cell + 2) + i * cell + 6 - j, y: 17 + j * cell, row: j))
                }
            }
        }
        return out
    }()

    private static func word(_ im: inout Dots, _ t: Double) {
        let rows: [UInt32] = [0xffffff, 0xbdf6ff, 0x5fdcf5, 0x2a6fc0, 0xff5fb0, 0xff8fd0, 0xffe3f4]
        for c in wordCells {
            im.fill(c.x - 1, c.y - 1, c.x + cell, c.y + cell, 0x2a0f45)
            im.fill(c.x + 2, c.y + 2, c.x + cell + 1, c.y + cell + 1, 0x2a0f45)
        }
        // A light runs over the letters now and then.
        let light = wrap(t * 150, 700) - 60
        for c in wordCells {
            im.fill(c.x, c.y, c.x + cell - 1, c.y + cell - 1, abs(Double(c.x + c.row * cell) - light) < 8 ? 0xffffff : rows[c.row])
            im.fill(c.x, c.y, c.x + cell - 1, c.y, 0xffffff)
        }
    }

    // MARK: The car

    static let car: [(x: Int, y: Int, color: UInt32)] = {
        var out: [(x: Int, y: Int, color: UInt32)] = []
        for (y, row) in CarPicture.rows.split(separator: "\n", omittingEmptySubsequences: false).enumerated() {
            for (x, letter) in row.enumerated() {
                if let color = CarPicture.palette[letter] { out.append((x: x, y: y, color: color)) }
            }
        }
        return out
    }()
    private static let wheels = (at: [209, 50], y: 53, reach: 12.4)

    /// The lines of speed behind the car.
    private static func streaks(_ im: inout Dots, _ t: Double, behind x: Int) {
        for i in 0..<5 {
            let end = x + 14 - Int(wrap(t * 340 + Double(i * 58), 190)), y = 176 + i * 10
            im.fill(end - 18 - i * 4, y, end, y + 1, i % 2 != 0 ? 0xff7ab0 : 0x7fe9ff)
        }
    }

    private static func drive(_ im: inout Dots, _ t: Double, _ x: Int, broken: Bool, blink: Bool) {
        let y = !broken && sin(t * 9) > 0.8 ? 155 : 156
        for dy in 0...11 {
            let k = (Double(dy) - 5.5) / 6, w = Int(127 * (1 - k * k).squareRoot())
            im.fill(x + 137 - w, y + 64 + dy, x + 137 + w, y + 64 + dy, 0x1c0f30)
        }
        for d in car { im[x + d.x, y + d.y] = d.color }
        for cx in wheels.at {
            for dy in -13...13 {
                for dx in -13...13 {
                    if let c = wheel(dx, dy, turn: broken ? 0 : t * 8) { im[x + cx + dx, y + wheels.y + dy] = c }
                }
            }
        }
        guard blink else { return }
        for (hx, hy) in [(x + 14, y + 38), (x + 236, y + 40)] {
            for (r, c) in [(7, 0x8a4a3a), (4, 0xffa848)] as [(Int, UInt32)] {
                im.fill(hx - r, hy - 1, hx + r, hy + 1, c)
                im.fill(hx - 1, hy - r, hx + 1, hy + r, c)
            }
            im.fill(hx - 2, hy - 2, hx + 2, hy + 2, 0xfff0a0)
        }
    }

    /// A wheel's dot from its middle: the tyre's edge, five petals, the nut.
    private static func wheel(_ x: Int, _ y: Int, turn: Double) -> UInt32? {
        let r = Double(x * x + y * y).squareRoot(), fifth = 2 * Double.pi / 5, line: UInt32 = 0x120a22
        if r > wheels.reach { return nil }
        if r > 11.2 { return y < 3 ? 0x6d6488 : 0xa79ec2 }
        if r > 10.2 { return y < 0 ? 0x8f86aa : 0xcfc7e2 }
        if r < 1.2 { return 0xffc04a }
        var a = wrap(atan2(Double(y), Double(x)) - turn, fifth)
        a = min(a, fifth - a)
        if r > 6.6, a > 0.40 { return line }
        if r > 5, r < 7.2, a * r < 1 { return line }
        return x + y < -5 ? 0xf4f0fc : x + y < 7 ? 0xd9d2ea : 0xb3a9cf
    }

    // MARK: The sea under the road

    /// What the window's lower part stands on: the evening sea, 379 by 215 dots, shown twice as large. Its last rows are one
    /// colour, `deep`, so that a taller window goes on with it.
    public static let sea: Dots = {
        let colors: [UInt32] = [0x3a2a72, 0x33256a, 0x2c1f60, 0x251a55, 0x1f164a, deep]
        var im = Dots(width, 215)
        for y in 0..<im.height {
            for x in 0..<width {
                let v = min(1, Double(y) / (Double(im.height) * 0.8)) * Double(colors.count - 1)
                let i = Int((v + (mix[y % 4 * 4 + x % 4] - 0.5) * 0.9 + 0.5).rounded(.down))
                im[x, y] = colors[min(max(i, 0), colors.count - 1)]
            }
        }
        im.fill(0, 0, width, 1, 0x2a1a4e)
        im.fill(0, 2, width, 2, 0xff9a86)
        im.fill(0, 3, width, 3, 0x6a3c8c)
        for g in glints {
            let share = 0.62 * (1 - Double(g[0]) / Double(im.height))
            for x in g[1]..<min(width, g[1] + g[2]) { im[x, g[0]] = blend(im[x, g[0]], g[3] == 1 ? 0xffa07a : 0x8a4aa8, share) }
        }
        return im
    }()
    public static let deep: UInt32 = 0x1a1240

    private static func blend(_ a: UInt32, _ b: UInt32, _ share: Double) -> UInt32 {
        var out: UInt32 = 0
        for shift: UInt32 in [16, 8, 0] {
            let (x, y) = (Double((a >> shift) & 255), Double((b >> shift) & 255))
            out |= UInt32(x * (1 - share) + y * share) << shift
        }
        return out
    }

    /// The glints on it: row, place, length, and whether the sun's.
    private static let glints = numbers("""
        86 228 8 1,208 141 6 0,44 255 7 0,7 46 10 0,205 3 9 0,7 340 10 1,63 291 4 0,21 319 4 1,12 204 4 0,65 52 5 0,60 120 5 0,86 172 5 0,
        180 351 5 1,176 378 10 1,180 378 10 1,146 322 11 1,153 262 7 0,31 57 7 0,34 306 3 1,87 199 8 0,114 31 4 0,67 66 11 0,144 186 10 0,108 321 3 1,
        94 306 4 1,160 158 10 0,7 145 10 0,173 250 9 1,17 201 6 0,32 374 7 0,10 78 11 0,23 309 9 0,21 328 6 1,145 378 8 1,14 174 5 0,21 366 7 0,
        95 227 4 1,89 163 9 0,67 283 5 1,148 335 3 0,26 15 6 0,98 29 5 0,123 330 6 1,180 123 6 0,47 363 11 1,91 342 6 0,141 288 5 1,5 305 6 1,
        32 15 11 0,13 114 9 0,46 292 10 0,86 264 5 0,102 334 10 1,106 235 11 0,8 38 11 0,63 43 5 0,173 325 6 1,16 93 6 0,17 322 10 1,39 292 4 0,
        97 366 4 0,67 291 10 1,111 123 7 0,135 334 11 1,121 305 10 0,31 204 3 0,40 339 8 1,105 131 3 0,73 369 11 1,151 306 9 0,25 313 4 1,69 21 3 0,
        197 319 6 1,167 234 7 0,28 330 11 1,61 300 4 1,32 198 11 0,158 164 5 0,150 174 3 0,166 111 4 0,21 325 7 0,9 294 10 0,133 305 10 1,115 196 10 0,
        120 269 8 0,19 345 6 1,171 214 3 0,183 160 3 0,149 270 10 1,127 359 6 1,164 309 10 1,8 119 10 0,69 323 9 1,121 227 8 1,12 32 7 0,115 157 5 0,
        126 246 10 1,117 235 10 0,10 342 4 0,39 102 8 0,163 38 11 0,34 322 6 1,7 360 9 1,110 278 10 1,60 259 10 1,27 338 8 1,77 338 6 0,206 327 5 1,
        37 120 5 0,209 142 10 0,101 327 6 0,155 252 10 0,108 222 10 0,28 296 7 1,9 147 6 0,104 255 10 1,75 306 8 1,172 53 9 0,43 352 8 0,49 341 8 1,
        9 321 4 1,8 315 3 1,78 64 8 0,10 375 7 1,171 228 6 0,170 298 11 1,8 44 8 0,6 282 9 0,207 361 7 1,193 245 3 1,120 284 7 0,63 362 8 0,
        45 56 9 0,65 339 4 0,62 341 10 0,140 222 6 0,185 71 9 0,42 313 4 1,115 344 3 1,66 233 5 0,188 297 9 0,47 287 10 1,99 215 4 0,209 59 3 0,
        156 378 9 1,192 378 4 1,65 266 8 0,166 84 3 0,186 166 5 0,27 335 8 1,189 208 7 0,135 273 11 1,47 131 9 0,27 5 9 0,83 334 10 1,168 378 10 1,
        32 263 7 0,188 123 7 0,81 19 10 0,194 310 8 0,85 284 8 1,78 317 10 1,127 289 6 1,91 73 4 0,17 296 5 1,52 332 7 1,88 311 10 1,17 279 11 0,
        5 302 7 1,163 65 4 0,138 188 10 1,175 73 6 0,194 324 7 1,70 187 7 0,32 113 8 0,47 7 8 0,9 88 8 0,10 326 6 1,6 84 3 0,12 309 5 0,
        5 324 5 1,48 323 5 1,164 140 9 0,144 360 9 1,94 342 9 1,110 268 11 1,199 276 11 1,5 293 8 1,6 311 7 1,24 296 8 1,57 332 4 1,21 274 3 0,
        197 317 9 1,118 120 9 0,81 302 4 1,112 348 10 0,209 5 6 0,79 239 3 0,47 345 10 1,14 317 7 1,70 246 6 1,22 71 5 0,180 290 3 1,17 221 11 0,
        178 373 7 1,5 238 3 0,169 105 11 0,88 378 11 1,13 305 3 1,11 160 4 0
        """)

    // MARK: Numbers

    private static func numbers(_ s: String) -> [[Int]] {
        s.split(whereSeparator: { $0 == "," || $0 == "\n" }).map { $0.split(separator: " ").compactMap { Int($0) } }.filter { !$0.isEmpty }
    }

    /// The rest of a division, never below zero.
    static func wrap(_ a: Double, _ n: Double) -> Double {
        let r = a.truncatingRemainder(dividingBy: n)
        return r < 0 ? r + n : r
    }
    static func wrap(_ a: Int, _ n: Int) -> Int { (a % n + n) % n }
}

/// How loud the music's twelve bands are, 0 to 1: what lights the windows of the town.
public struct Levels: Sendable {
    public static let bands = 12, window = 2048
    public private(set) var now = [Double](repeating: 0, count: bands)

    public init() {}

    /// Takes the next piece (`window` samples of one channel): a band rises at once and sinks slowly.
    public mutating func take(_ samples: [Float], rate: Double) {
        guard samples.count == Self.window, rate > 0 else { return }
        for band in 0..<Self.bands { now[band] = max(Self.level(samples, band, rate), now[band] * 0.86) }
    }

    /// The mean of up to six of the band's frequencies (50 to 9000 Hz, each band as many times higher).
    static func level(_ samples: [Float], _ band: Int, _ rate: Double) -> Double {
        let edge = { (n: Int) in 50 * pow(180, Double(n) / Double(bands)) }
        let step = rate / Double(window), first = Int((edge(band) / step).rounded(.up)), last = max(first, Int(edge(band + 1) / step))
        let bins = stride(from: first, through: last, by: max(1, (last - first + 5) / 6))
        var (sum, count) = (0.0, 0.0)
        for bin in bins {
            // (One frequency of the spectrum, by the recurrence of Goertzel.)
            let turn = 2 * cos(2 * Double.pi * Double(bin) / Double(window))
            var (a, b) = (0.0, 0.0)
            for i in 0..<window { (a, b) = (Double(samples[i]) * hann[i] + turn * a - b, a) }
            sum += max(0, a * a + b * b - turn * a * b).squareRoot()
            count += 1
        }
        return min(1, (sum / count * pow(14, Double(band) / Double(bands - 1)) / 60).squareRoot())
    }
    private static let hann: [Double] = (0..<window).map { 0.5 - 0.5 * cos(2 * Double.pi * Double($0) / Double(window - 1)) }
}
