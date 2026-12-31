import AppKit
import ZverCore
import SwiftUI

@main
struct ZverDVDApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var delegate
    @State private var model: LauncherModel

    init() {
        // First of all, before anything asks for a localised text: the menu bar and the file dialog in the
        // app's language (the settings are read the way the model reads them, the update's resets included).
        let snapshot = Snapshot.folder != nil
        Lang.applyToSystemParts(((snapshot ? nil : ZverCore.Settings.load()) ?? ZverCore.Settings()).language)
        _model = State(initialValue: LauncherModel(snapshot: snapshot))
    }

    var body: some Scene {
        Window("ZverDVD", id: "main") {
            MainWithWindows(model: model)
        }
        .windowStyle(.hiddenTitleBar)
        .windowResizability(.contentSize)
        Window(Text(model.t("main.advanced")), id: "advanced") {
            AdvancedWithFlags(model: model)
        }
        .windowResizability(.contentSize)
        Window(Text(model.t("flags.window")), id: "flags") {
            FlagsView(model: model).disabled(model.settings.playNow)
        }
        .defaultSize(width: 1040, height: min(780, Room.height))
        Settings {
            AppSettingsView(model: model)
        }
    }
}

/// The app's settings (⌘,): the interface language, apart from the system's.
struct AppSettingsView: View {
    @Bindable var model: LauncherModel

    var body: some View {
        let t = model.t
        Form {
            Picker(t("settings.language"), selection: $model.settings.language) {
                Text(t("settings.language.system", Self.name(Lang.system()))).tag("system")
                ForEach(Lang.allCases, id: \.rawValue) { Text(Self.name($0)).tag($0.rawValue) }
            }
            Text(t("settings.language.note")).font(.caption).foregroundStyle(.secondary)
            // An app outside the checkout (a downloaded release in /Applications) cannot find the scripts by itself.
            LabeledContent(t("settings.repo")) {
                HStack {
                    Text(model.settings.repoRoot.isEmpty ? "—" : model.settings.repoRoot)
                        .font(.system(.caption, design: .monospaced)).lineLimit(1).truncationMode(.middle)
                    Button(t("paths.choose")) {
                        if let p = model.choose(file: false, start: model.settings.repoRoot) {
                            model.settings.repoRoot = p
                            model.reloadCatalog()
                        }
                    }
                }
            }
            Text(t("settings.repo.note")).font(.caption).foregroundStyle(.secondary)
        }
        .padding(20)
        .frame(width: 460)
    }

    /// Each language by its own name.
    static func name(_ l: Lang) -> String {
        switch l {
        case .ru: "Русский"
        case .ptBR: "Português (Brasil)"
        case .enGB: "English (UK)"
        case .uk: "Українська"
        }
    }
}

struct AdvancedWithFlags: View {
    var model: LauncherModel
    @Environment(\.openWindow) private var openWindow

    var body: some View { AdvancedView(model: model) { openWindow(id: "flags") } }
}

struct MainWithWindows: View {
    var model: LauncherModel
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Group {
            if model.setup.open || model.preparing != nil { SetupView(model: model, setup: model.setup) } else { MainView(model: model) { openWindow(id: "advanced") } }
        }
            .task {
                if Snapshot.folder == nil { model.setup.begin() }
                if let dir = Snapshot.folder { await Snapshot.take(model: model, into: dir) }
            }
            .task(id: model.settings.exePath) { if Snapshot.folder == nil { await model.lookAtGameFiles() } }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        // Drawing pictures (--snapshot) must not take the keyboard from whoever is at the Mac: what they typed
        // went into the window's first field.
        guard Snapshot.folder == nil else {
            NSApp.setActivationPolicy(.prohibited)
            return
        }
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
    }

    /// The main window closed: the app ends, whether Advanced or Extra flags is still open or not.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

/// `--snapshot <folder>`: draws the windows into PNGs there, in each language, and quits. It draws the views
/// offscreen (no screen recording permission needed) and saves no settings.
enum Snapshot {
    static func argument(_ name: String) -> String? {
        let args = CommandLine.arguments
        guard let i = args.firstIndex(of: name), i + 1 < args.count else { return nil }
        return args[i + 1]
    }

    static var folder: String? { argument("--snapshot") }
    /// `--snapshot-exe <path>` fills the exe field for the picture.
    static var exe: String? { argument("--snapshot-exe") }

    @MainActor
    static func take(model: LauncherModel, into dir: String) async {
        if let exe { model.settings.exePath = exe }
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        try? await Task.sleep(for: .milliseconds(400))
        // "Balanced" first, with its command (compare-play-now.sh); then "Quality", "Speed" and, at the end, "Ultra".
        for lang in Lang.allCases {
            model.settings.language = lang.rawValue
            render(MainView(model: model) {}, to: dir + "/main_\(lang.rawValue)_play.png")
            render(FoldersView(model: model), to: dir + "/folders_\(lang.rawValue).png")
        }
        try? (model.command + "\n").write(toFile: dir + "/command-play.txt", atomically: true, encoding: .utf8)
        let states = [Lang.ru, .uk].flatMap { Self.states(model: model, in: $0, into: dir) }
        model.mode = .max
        // What "Copy the command" gives in "Quality" with nothing set, to check against a dry run.
        try? (model.command + "\n").write(toFile: dir + "/command.txt", atomically: true, encoding: .utf8)
        var written = Lang.allCases.flatMap { ["main_\($0.rawValue)_play", "folders_\($0.rawValue)"] } + states
        for lang in Lang.allCases {
            model.settings.language = lang.rawValue
            let tag = lang.rawValue
            render(MainView(model: model) {}, to: dir + "/main_\(tag).png")
            model.showsNew = true
            render(MainView(model: model) {}, to: dir + "/main_\(tag)_new.png")
            model.showsNew = false
            written.append("main_\(tag)_new")
            render(AdvancedView(model: model) {}.frame(width: 1080), to: dir + "/advanced_\(tag).png")
            render(TimeStepHelp(model: model), to: dir + "/time-help_\(tag).png")
            render(FlagsView(model: model).frame(width: 1060, height: 1500), to: dir + "/extra-flags_\(tag).png")
            if let f = model.catalog?.flag("VICTORY_METAL_MESH_PULL") {
                render(FlagInfo(flag: f, model: model), to: dir + "/flag-info_\(tag).png")
            }
            written += ["main_\(tag)", "advanced_\(tag)", "time-help_\(tag)", "extra-flags_\(tag)", "flag-info_\(tag)"]
        }
        // Russian with a decimal comma typed in: the command still gets points.
        model.settings.language = Lang.ru.rawValue
        model.settings.timeStep = "0.1"
        model.settings.console = "series-x"
        model.set("VICTORY_METAL_BUDGET_GB", "14,4")
        render(AdvancedView(model: model) {}.frame(width: 1080), to: dir + "/advanced_ru_step-0.1_series-x.png")
        written.append("advanced_ru_step-0.1_series-x")
        // The other modes, with what Copy the command gives for each.
        var plain = ZverCore.Settings()
        plain.repoRoot = model.settings.repoRoot
        model.settings = plain
        model.mode = .speed
        for lang in Lang.allCases {
            model.settings.language = lang.rawValue
            render(MainView(model: model) {}, to: dir + "/main_\(lang.rawValue)_speed.png")
            written.append("main_\(lang.rawValue)_speed")
        }
        model.settings.language = Lang.ru.rawValue
        try? (model.command + "\n").write(toFile: dir + "/command-speed.txt", atomically: true, encoding: .utf8)
        model.mode = .ultra
        for lang in Lang.allCases {
            model.settings.language = lang.rawValue
            render(MainView(model: model) {}, to: dir + "/main_\(lang.rawValue)_ultra.png")
            written.append("main_\(lang.rawValue)_ultra")
        }
        model.settings.language = Lang.ru.rawValue
        try? (model.command + "\n").write(toFile: dir + "/command-ultra.txt", atomically: true, encoding: .utf8)
        model.mode = .max
        written += benchmark(model: model, into: dir)
        written += setup(model: model, into: dir)
        print("snapshot: wrote \(written.count) pictures to \(dir)")
        NSApp.terminate(nil)
    }

    /// "Balanced", in Russian, in the states a person can meet: ready, the game running, a file missing, a run that
    /// ended with an error, HDR and generated frames turned on, a screen without HDR, each level of Mac; and Advanced as that mode locks it. Made up, all of
    /// it: nothing is started, and the model is as it was afterwards.
    @MainActor
    static func states(model: LauncherModel, in lang: Lang, into dir: String) -> [String] {
        let (settings, screens, running, lastExit, failed) = (model.settings, model.screens, model.running, model.lastExit, model.failed)
        var written: [String] = []
        func draw(_ name: String, _ view: some View) {
            render(view, to: dir + "/state-\(name)_\(lang.rawValue).png")
            written.append("state-\(name)_\(lang.rawValue)")
        }
        func reset() {
            (model.settings, model.running, model.lastExit, model.failed) = (settings, false, nil, false)
            model.settings.language = lang.rawValue
            model.settings.playNow = true
            (model.settings.playHDR, model.settings.playFrameGen) = (false, false)
            model.asMac = MacLevel(chip: "Apple M1 Max", gpuCores: 32, memory: 64 << 30)
            model.asRoom = nil
            model.screens = [HDRScreen(frame: CGRect(x: 0, y: 0, width: 1728, height: 1117), potential: 16)]
        }
        reset()
        model.asRuns = HowItRuns(kind: .arm)
        draw("ready", MainView(model: model) {})
        // (x86 where it need not be, for each reason; and on a macOS that has nothing else.)
        for why in HowItRuns.Why.allCases {
            model.asRuns = HowItRuns(kind: why == .exe ? .translated : .rosetta, why: why)
            draw("x86-\(why.rawValue)", MainView(model: model) {})
        }
        model.asRuns = HowItRuns(kind: .rosetta)
        draw("x86-old-macos", MainView(model: model) {})
        model.asRuns = nil
        model.running = true
        draw("running", MainView(model: model) {})
        reset()
        model.settings.exePath = "/no/such/folder/game.exe"
        draw("missing", MainView(model: model) {})
        draw("missing-folders", FoldersView(model: model))
        reset()
        // Saves of the Wine before, which a run would not use: with the two buttons.
        model.asOtherSaves = ("/Users/player/ZverDVD/target/wineprefix-play/drive_c/users/crossover/AppData/Local/victory/data", 12)
        draw("other-saves", FoldersView(model: model))
        model.asOtherSaves = nil
        // Files of the game that are not there or not whole: one, and more than are named (made-up names, as long as names may be).
        model.asGameFiles = GameFiles(cut: ["Archive.rpf"])
        draw("files-hint-main", MainView(model: model) {})
        draw("files-hint", FoldersView(model: model))
        let many = ["first/second/a_long_name_of_an_archive_1.rpf", "first/second/a_long_name_of_an_archive_2.rpf", "third.rpf", "fourth.rpf", "fifth.rpf"]
        model.asGameFiles = GameFiles(missing: many, cut: many)
        draw("files-hint-many", FoldersView(model: model))
        model.asRoom = air
        draw("air-files-hint-many", FoldersView(model: model))
        (model.asRoom, model.asGameFiles) = (nil, nil)
        (model.lastExit, model.failed) = (model.t("run.exit", 1), true)
        draw("failed", MainView(model: model) {})
        reset()
        model.settings.playHDR = true
        draw("hdr-on", MainView(model: model) {})
        reset()
        model.settings.playFrameGen = true
        draw("framegen-on", MainView(model: model) {})
        model.asMac = MacLevel(chip: "Apple M2", gpuCores: 10, memory: 16 << 30)
        draw("framegen-on-base", MainView(model: model) {})
        reset()
        model.screens = [HDRScreen(frame: CGRect(x: 0, y: 0, width: 1920, height: 1080), potential: 1)]
        draw("no-hdr-screen", MainView(model: model) {})
        reset()
        // Each level of Mac (`MacLevel`) in the modes it is offered.
        for (name, chip, cores, gib) in [("max", "Apple M2 Max", 38, 32), ("pro", "Apple M1 Pro", 16, 32), ("base", "Apple M2", 10, 16)] as [(String, String, Int, UInt64)] {
            model.asMac = MacLevel(chip: chip, gpuCores: cores, memory: gib << 30)
            for mode in model.level.offer.modes {
                model.mode = mode
                draw("level-\(name)-\(mode.rawValue)", MainView(model: model) {})
            }
        }
        reset()
        draw("advanced-locked", AdvancedView(model: model) {}.frame(width: 1080))
        // "Quality" chosen in Advanced on a base Mac: the main window, and Advanced itself.
        model.asMac = MacLevel(chip: "Apple M2", gpuCores: 10, memory: 16 << 30)
        model.chooseByHand(.max)
        draw("own-settings", MainView(model: model) {})
        draw("own-settings-advanced", AdvancedView(model: model) {}.frame(width: 1080))
        // The highest windows as a 13-inch Air has room for them: 1440x900 less the menu bar, a large Dock and the title.
        reset()
        model.asRoom = air
        draw("air-advanced-locked", AdvancedView(model: model) {}.frame(width: 1080))
        model.settings.exePath = "/no/such/folder/game.exe"
        model.asOtherSaves = ("/Users/player/ZverDVD/target/wineprefix-play/drive_c/users/crossover/AppData/Local/victory/data", 12)
        model.lastExit = model.t("run.exit", 1)
        draw("air-folders", FoldersView(model: model))
        model.asOtherSaves = nil
        model.asMac = MacLevel(chip: "Apple M2", gpuCores: 10, memory: 16 << 30)
        model.chooseByHand(.max)
        draw("air-own-settings-advanced", AdvancedView(model: model) {}.frame(width: 1080))
        reset()
        model.asMac = nil
        (model.settings, model.screens, model.running, model.lastExit, model.failed) = (settings, screens, running, lastExit, failed)
        return written
    }

    static let air: CGFloat = 740

    /// Setup's pages in each language, in the states the approved pictures have. Made up, all of it.
    @MainActor
    static func setup(model: LauncherModel, into dir: String) -> [String] {
        let setup = model.setup
        var written: [String] = []
        let progress = { (lines: [String]) in lines.reduce(into: EngineProgress()) { $0.read($1) } }
        let kit = Toolkit(path: "/Downloads/Game_Porting_Toolkit_4.0_beta_4.dmg", kind: .ok, version: "4.0 beta 4")
        let mac = SetupModel.MacCheck(macOS: "27.3", systemOK: true, freeGB: 212, rosetta: nil)
        for lang in Lang.allCases {
            model.settings.language = lang.rawValue
            func draw(_ name: String) {
                render(SetupView(model: model, setup: setup), to: dir + "/setup-\(name)_\(lang.rawValue).png")
                written.append("setup-\(name)_\(lang.rawValue)")
            }
            setup.pretend(.mac, check: mac)
            draw("01-mac")
            setup.pretend(.mac, check: .init(macOS: "26.4", systemOK: true, freeGB: 148, rosetta: false))
            draw("01b-rosetta")
            setup.pretend(.toolkit)
            draw("02-toolkit")
            setup.pretend(.toolkit, toolkit: Toolkit(path: "/x.dmg", kind: .old, version: "4.0 beta 3"))
            draw("02b-toolkit-old")
            setup.pretend(.engine, toolkit: kit, progress: progress(["STEP 1 5 x", "PROGRESS 77"]), install: .running)
            draw("03-download")
            setup.pretend(.engine, toolkit: kit, progress: progress(["STEP 1 5 x", "PROGRESS 77"]), install: .paused)
            draw("03-paused")
            setup.pretend(.engine, toolkit: kit, progress: progress(["STEP 5 5 x"]), install: .running)
            draw("03b-first-start")
            setup.pretend(.game, toolkit: kit)
            draw("04-game")
            setup.pretend(.ready, toolkit: kit)
            draw("05-ready")
            model.asGameFiles = GameFiles(missing: ["Archive.rpf"], cut: ["first/Another.rpf"])
            draw("05-ready-files-hint")
            model.asGameFiles = nil
            model.preparing = 0.41
            draw("06-shaders")
            model.preparing = nil
            for word in ["network", "silent", "start", "checksum"] {
                setup.pretend(.engine, toolkit: kit, progress: progress(["STEP 1 5 x", "PROGRESS 62"]), install: .failed(word))
                draw("07-\(word)")
            }
            setup.pretend(.engine, updating: true, toolkit: kit)
            draw("08-update")
            // Building in the folder that is played from: what the Mac may lack, how far it is, and how it may end.
            setup.pretend(.mac, building: BuildCheck(lacks: [], needs: 17, free: 212, hasToolkit: false))
            draw("09-build")
            for lack in BuildCheck.Lack.allCases {
                setup.pretend(.mac, building: BuildCheck(lacks: [lack], needs: 17, free: lack == .space ? 9 : 212, hasToolkit: false))
                draw("09-build-\(lack.rawValue)")
            }
            setup.engineIsOut = true
            setup.pretend(.mac, building: BuildCheck(lacks: [.tools, .brew], needs: 17, free: 212, hasToolkit: false))
            draw("09-build-or-ready-made")
            setup.engineIsOut = false
            setup.tooOld = true
            setup.buildCheck = nil
            draw("09-build-old-folder")
            let going = { (stage: Int) in ["STEP \(stage) 6 x"].reduce(into: EngineProgress(steps: 6)) { $0.read($1) } }
            let all = BuildCheck(lacks: [], needs: 17, free: 212, hasToolkit: true)
            setup.began = Date().addingTimeInterval(-7 * 60)
            for stage in 1...6 {
                setup.pretend(.engine, toolkit: kit, progress: going(stage), install: .running, building: all)
                draw("10-build-\(stage)")
            }
            setup.frozen = true
            draw("10-build-waits")
            setup.frozen = false
            for word in SetupView.buildWords.sorted() + ["network", "toolkit", "toolkit_old", "image"] {
                setup.pretend(.engine, toolkit: kit, progress: going(4), install: .failed(word), building: all)
                draw("11-build-\(word)")
            }
            setup.engineIsOut = true
            setup.pretend(.engine, toolkit: kit, progress: going(3), install: .failed("silent"), building: all)
            draw("11-build-silent-or-ready-made")
            setup.engineIsOut = false
            // The same behind the main window.
            model.asRuns = HowItRuns(kind: .rosetta, why: .built)
            render(MainView(model: model) {}, to: dir + "/setup-12-build-failed-main_\(lang.rawValue).png")
            setup.pretend(.engine, toolkit: kit, progress: going(4), install: .running, building: all)
            render(MainView(model: model) {}, to: dir + "/setup-12-build-main_\(lang.rawValue).png")
            written += ["setup-12-build-failed-main_\(lang.rawValue)", "setup-12-build-main_\(lang.rawValue)"]
            model.asRuns = nil
            setup.pretend(.mac)
        }
        setup.close()
        return written
    }

    /// The performance test's screens. `--snapshot-bench <log>`: the numbers are those of this finished run's log;
    /// without it the two screens with numbers are not drawn.
    @MainActor
    static func benchmark(model: LauncherModel, into dir: String) -> [String] {
        let run = model.benchmark
        model.settings.profile = ScriptProfile.name
        let ready = BenchmarkRun.Ready(plan: .init(bytes: 3_400_000, clones: true, free: 100 << 30), save: Date(timeIntervalSince1970: 1_797_908_279))
        var log = BenchmarkLog()
        if let file = argument("--snapshot-bench"), let data = FileManager.default.contents(atPath: file) {
            for line in data.split(separator: 0x0a) { log.read(String(decoding: line, as: UTF8.self)) }
        }
        var written: [String] = []
        for lang in Lang.allCases {
            model.settings.language = lang.rawValue
            func draw(_ name: String) {
                render(BenchmarkView(run: run), to: dir + "/bench-\(name)_\(lang.rawValue).png")
                written.append("bench-\(name)_\(lang.rawValue)")
            }
            run.pretend(.before, ready: ready)
            draw("before")
            run.pretend(.before, ready: .init(blocked: model.t("bench.blocked.no_save")))
            draw("no-save")
            run.pretend(.running(model.t("bench.now.running", 64, 150)), ready: ready)
            draw("running")
            run.show(.failure(.notStarted("did not arm in 300 s from the interpreter's first pass: for the world to load")))
            draw("not-started")
            guard var r = log.result else { continue }
            run.show(.success(r))
            draw("after")
            r.firstRun = true
            run.show(.success(r))
            draw("first-run")
            try? BenchmarkReport.text(r, mac: run.macInfo, profile: "Max", version: run.version, own: 0, model.t)
                .write(toFile: dir + "/bench-text_\(lang.rawValue).txt", atomically: true, encoding: .utf8)
        }
        return written
    }

    @MainActor
    static func render<V: View>(_ view: V, to path: String) {
        let host = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
        let size = host.fittingSize
        host.frame = NSRect(origin: .zero, size: size)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        host.display()
        guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return }
        host.cacheDisplay(in: host.bounds, to: rep)
        if let png = rep.representation(using: .png, properties: [:]) {
            try? png.write(to: URL(fileURLWithPath: path))
        }
    }
}
