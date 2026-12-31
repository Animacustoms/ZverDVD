import XCTest
@testable import ZverCore

final class HowItRunsTests: XCTestCase {
    private func runs(_ wine: Engine.Kind, macOS: Int = 27, exe: String? = nil, built: Bool = true, engine: Bool = false) -> HowItRuns {
        HowItRuns(wine: wine, macOS: macOS, exe: exe, built: built, engine: engine)
    }

    func testARMUnlessAVariableSaysOtherwise() {
        for exe in [nil, "native", ""] { XCTAssertEqual(runs(.arm64, exe: exe), .init(kind: .arm), exe ?? "unset") }
        XCTAssertEqual(runs(.arm64, exe: "x86_64"), .init(kind: .translated, why: .exe))
        XCTAssertEqual(runs(.arm64, engine: true), .init(kind: .arm))
    }

    func testRosettaIsExplainedOnlyWhereTheOtherCouldRun() {
        for major in [15, 26] {
            for engine in [false, true] { XCTAssertEqual(runs(.rosetta, macOS: major, built: false, engine: engine), .init(kind: .rosetta)) }
        }
        for major in [27, 28] {
            XCTAssertEqual(runs(.rosetta, macOS: major, built: false), .init(kind: .rosetta, why: .built))
            XCTAssertEqual(runs(.rosetta, macOS: major), .init(kind: .rosetta, why: .folder))
            XCTAssertEqual(runs(.rosetta, macOS: major, built: false, engine: true), .init(kind: .rosetta, why: .engine))
        }
        XCTAssertEqual(runs(.rosetta, exe: "x86_64", built: false).why, .built, "without the ARM64 Wine the variable changes nothing")
    }

    func testTheScriptsLineIsRead() {
        for kind in HowItRuns.Kind.allCases { XCTAssertEqual(HowItRuns.Kind(line: "forjavi-play: runs as: " + kind.parts), kind) }
        XCTAssertNil(HowItRuns.Kind(line: "forjavi-play: runs as: victory.exe native, Wine rosetta"))
        XCTAssertNil(HowItRuns.Kind(line: "forjavi-play: Wine /x/wine-arm64/bin/wine"))
    }

    /// The performance test's report names the Wine too: "victory.exe x86_64" alone is said of either.
    func testTheReportSaysHowItRan() {
        for kind in HowItRuns.Kind.allCases + [nil] {
            var log = BenchmarkLog()
            if let kind { log.read("forjavi-play: runs as: " + kind.parts) }
            XCTAssertEqual(log.runs, kind)
            let r = BenchmarkResult(average: 25, best: 30, worst: 20, low1: 19, sections: [:], firstRun: false, disturbed: false, runs: log.runs)
            let t = Loc(.enGB, resources: nil)
            let lines = BenchmarkReport.run(r, mac: .init(model: "Mac", chip: "M1 Max", memoryGiB: 64, system: "macOS 27.3"), profile: "Balanced",
                                            version: "0.7.0", own: 0, t).filter { $0.name == "bench.runs" }
            XCTAssertEqual(lines.map(\.value), kind.map { ["\($0.title): \($0.parts)"] } ?? [])
        }
    }

    /// Every reason has its words in each language of the window.
    func testEveryReasonHasItsWords() throws {
        let file = (0..<3).reduce(URL(fileURLWithPath: #filePath)) { at, _ in at.deletingLastPathComponent() }.appendingPathComponent("Localizable.xcstrings")
        let all = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any])
        let strings = try XCTUnwrap(all["strings"] as? [String: [String: Any]])
        for key in HowItRuns.Why.allCases.map({ "runs.why.\($0.rawValue)" }) + ["main.runs", "bench.runs"] {
            let there = strings[key]?["localizations"] as? [String: Any] ?? [:]
            XCTAssertEqual(Set(there.keys), Set(Lang.allCases.map(\.rawValue)), key)
        }
    }
}
