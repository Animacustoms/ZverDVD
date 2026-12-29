import Foundation
import XCTest
@testable import ZverCore

final class MacLevelTests: XCTestCase {
    private func level(_ chip: String, _ cores: Int?, _ gib: UInt64) -> MacLevel { MacLevel(chip: chip, gpuCores: cores, memory: gib << 30) }

    func testTheLevelOfAMac() {
        let all = PlayMode.allCases, two: [PlayMode] = [.play, .speed], one: [PlayMode] = [.play, .speed]
        for (chip, cores, gib, tier, modes) in [
            ("Apple M1", 8, 8, .base, one), ("Apple M2", 10, 16, .base, one), ("Apple M4", 10, 32, .base, one),
            // A Pro needs 24 GB for its level.
            ("Apple M1 Pro", 14, 16, .base, one), ("Apple M3 Pro", 18, 18, .base, one), ("Apple M4 Pro", 16, 24, .pro, two),
            ("Apple M1 Pro", 16, 32, .pro, two),
            ("Apple M1 Max", 24, 32, .max, all), ("Apple M1 Max", 32, 64, .max, all), ("Apple M2 Max", 30, 32, .max, all),
            ("Apple M3 Ultra", 80, 96, .max, all), ("Apple M12 Max", 50, 48, .max, all),
            // Never "Ultra" or "Quality" with less than 32 GB, whatever the chip.
            ("Apple M9 Max", 40, 31, .pro, two), ("Apple M9 Max", 40, 16, .base, one),
            // An "Apple M…" whose name says no more: by the graphics cores, and by the memory all the same.
            ("Apple M9 Extreme", 24, 64, .max, all), ("Apple M9 Extreme", 23, 64, .pro, two), ("Apple M9 Extreme", 14, 24, .pro, two),
            ("Apple M9 Extreme", 13, 64, .base, one), ("Apple M9 Extreme", nil, 64, .base, one), ("Apple M9 Extreme", 80, 24, .pro, two),
            // Any other name: the lowest level, whatever the cores, the "Pro" of a phone's chip among them.
            ("Apple A18 Pro", 5, 8, .base, one), ("Apple X1", 40, 64, .base, one), ("Something Apple M1 Max", 40, 64, .base, one),
            ("?", nil, 64, .base, one), ("", nil, 0, .base, one),
        ] as [(String, Int?, UInt64, MacLevel.Tier, [PlayMode])] {
            let mac = level(chip, cores, gib)
            XCTAssertEqual(mac.tier, tier, "\(chip) \(gib)")
            XCTAssertEqual(mac.offer.modes, modes, "\(chip) \(gib)")
            XCTAssertEqual(mac.offer.full, modes == all, "\(chip) \(gib)")
        }
    }

    /// "Speed" is offered to every Mac without exception, whatever its chip, its cores and its memory, a name never seen among
    /// them; "Ultra" and "Quality" only to the highest level.
    func testSpeedIsOnEveryMac() {
        for chip in ["Apple M1", "Apple M4 Pro", "Apple M2 Max", "Apple M3 Ultra", "Apple M9 Extreme", "Apple A18 Pro", "Apple X1", "Intel(R) Core(TM) i9", "?", ""] {
            for cores in [nil, 0, 5, 10, 16, 24, 80] as [Int?] {
                for gib in [0, 8, 16, 18, 24, 32, 64, 512] as [UInt64] {
                    let mac = level(chip, cores, gib)
                    XCTAssertTrue(mac.offer.modes.contains(.speed) && mac.offer.modes.contains(.play), "\(chip), \(cores ?? -1) cores, \(gib) GB")
                    for mode in [PlayMode.ultra, .max] { XCTAssertEqual(mac.offer.modes.contains(mode), mac.tier == .max) }
                }
            }
        }
        for tier in MacLevel.Tier.allCases { XCTAssertEqual(MacLevel.offers[tier]?.modes.contains(.speed), true) }
        XCTAssertEqual(PlayMode.allCases, [.ultra, .max, .play, .speed], "the window's order")
    }

    /// Every level has the mode a new player begins with, and a list of switches for it; today the same one.
    func testEveryLevelHasItsOffer() {
        for tier in MacLevel.Tier.allCases {
            XCTAssertEqual(MacLevel.offers[tier]?.modes.contains(.play), true)
            XCTAssertEqual(MacLevel.offers[tier]?.modes.contains(.max), tier == .max)
            XCTAssertEqual(PlayNow.listPath(for: tier), PlayNow.listPath)
        }
    }
}
