import XCTest
@testable import ZverCore

final class SunsetTests: XCTestCase {
    /// The picture's size, its landmarks, and that the same moment gives the same picture.
    func testThePicture() {
        let a = Sunset.frame(at: 2.3)
        XCTAssertEqual([a.width, a.height, a.dots.count], [758, 240, 758 * 240])
        XCTAssertEqual(a, Sunset.frame(at: 2.3))
        XCTAssertNotEqual(a, Sunset.frame(at: 2.8))
        XCTAssertTrue(a.dots.allSatisfy { $0 >> 24 == 0xff })
        XCTAssertEqual(a[2 * 318, 2 * 17], 0xfff0a0, "the sun")
        XCTAssertEqual(a[10, 2 * Sunset.road], 0xff7a6a, "the road's edge")
        XCTAssertEqual(a[Sunset.carPlace + 180, 155 + 45], 0xe4dbf4, "the car's side")
    }

    /// Any time, any place of the car (also half out of the picture), any loudness: a picture, and no trap.
    func testNothingIsOutOfReach() {
        for t in [0, 0.01, 7.77, 599.9, 86_400] {
            for car in [-300, 0, Sunset.carPlace, 470, 800] {
                XCTAssertEqual(Sunset.frame(at: t, levels: [Double](repeating: 1, count: Levels.bands), car: car, broken: car == 0).dots.count, 758 * 240)
            }
        }
    }

    /// The music lights the near houses' windows; a car that broke down stands still and blinks.
    func testWindowsAndHazardLights() {
        let lit = { (levels: [Double]) in Sunset.frame(at: 1, levels: levels).dots.filter { $0 == 0xffffd86a }.count }
        XCTAssertGreaterThan(lit([Double](repeating: 1, count: 12)), lit([Double](repeating: 0.4, count: 12)))
        XCTAssertGreaterThan(lit([Double](repeating: 0.4, count: 12)), lit([Double](repeating: 0, count: 12)))
        let (on, off) = (Sunset.frame(at: 0.1, broken: true), Sunset.frame(at: 0.6, broken: true))
        XCTAssertNotEqual(on, off)
        XCTAssertEqual(on, Sunset.frame(at: 0.2, broken: true), "nothing else moves")
    }

    /// The car has every dot of its picture, and every letter of it a colour.
    func testTheCarIsWhole() {
        let rows = CarPicture.rows.split(separator: "\n", omittingEmptySubsequences: false)
        XCTAssertEqual(rows.count, CarPicture.height)
        XCTAssertLessThanOrEqual(rows.map(\.count).max() ?? 0, CarPicture.width)
        XCTAssertEqual(Set(CarPicture.rows).subtracting(CarPicture.palette.keys), [".", "\n"])
        XCTAssertEqual(Sunset.car.count, CarPicture.rows.filter { $0 != "." && $0 != "\n" }.count)
    }

    func testTheSeaGoesOnBelow() {
        XCTAssertEqual([Sunset.sea.width, Sunset.sea.height], [379, 215])
        for x in 0..<379 { XCTAssertEqual(Sunset.sea[x, 214], Sunset.deep) }
    }

    /// A tone is loud in its own band and not in the far ones; silence sinks.
    func testLevels() {
        var l = Levels()
        let tone = (0..<Levels.window).map { Float(sin(2 * Double.pi * 540 * Double($0) / 44_100)) * 0.5 }
        l.take(tone, rate: 44_100)
        let loudest = l.now.firstIndex(of: l.now.max() ?? 0)
        XCTAssertEqual(loudest, 5, "435 to 671 Hz; 540 is its middle, away from both edges")
        XCTAssertLessThan(l.now[11], 0.3)
        let before = l.now
        l.take([Float](repeating: 0, count: Levels.window), rate: 44_100)
        for (a, b) in zip(l.now, before) { XCTAssertEqual(a, b * 0.86, accuracy: 1e-9) }
        l.take([1, 2, 3], rate: 44_100)
        XCTAssertTrue(l.now.allSatisfy { (0...1).contains($0) })
    }
}
