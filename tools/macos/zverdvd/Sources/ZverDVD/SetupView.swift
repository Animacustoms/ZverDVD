import AppKit
import ZverCore
import SwiftUI

/// Setup's window, and the preparing of the shaders before a game: the same road, the car a step further on each page, a
/// cassette for each step, and one page. Its look and words are those of the pictures the owner approved on 27 December 2026.
struct SetupView: View {
    @Bindable var model: LauncherModel
    @Bindable var setup: SetupModel
    @State private var dropping = false
    @Environment(\.accessibilityReduceMotion) private var still

    private typealias Step = SetupModel.Step
    private var preparing: Bool { model.preparing != nil }
    private var step: Step { preparing ? .ready : setup.step }
    private var trouble: String? { if case .failed(let word) = setup.install, step == .engine { word } else { nil } }
    /// The page of an update, before it is begun.
    private var offers: Bool { setup.updating && step == .engine && setup.install == .idle }

    var body: some View {
        let t = model.t
        VStack(spacing: 0) {
            ZStack(alignment: .top) {
                SunsetView(moving: model.windowSeen && !still && Snapshot.folder == nil, car: offers ? Sunset.carPlace : [10, 112, 236, 360, 470][step.rawValue],
                           broken: trouble != nil)
                TitleBar(t: t)
            }
            VStack(spacing: 0) {
                HStack(alignment: .top, spacing: 16) {
                    VStack(spacing: 8) { ForEach(Array(Step.allCases.prefix(4)), id: \.rawValue) { tape($0, t) } }.frame(width: 286)
                    VStack(alignment: .leading, spacing: 0) { page(t); Spacer(minLength: 0) }
                        .font(Look.font(11.5)).lineSpacing(4).foregroundStyle(Look.soft).multilineTextAlignment(.leading)
                        .padding(.horizontal, 16).padding(.top, 7).padding(.bottom, 12)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                        .background { Key.board }
                }
                .frame(height: 281)
                HStack(spacing: 10) { keys(t) }.buttonStyle(SteelButton(height: 52)).padding(.top, 15)
                Text(foot(t)).font(Look.font(11)).tracking(1).foregroundStyle(Look.color(0x9a88c6)).padding(.top, 12)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 20).padding(.top, 22)
            .frame(height: 410)
            .background { SeaView() }
        }
        .font(Look.font(12.5)).foregroundStyle(Look.text)
        .frame(width: CGFloat(Sunset.fullWidth))
        .background(Look.back)
        .background(WindowFrame { model.windowSeen = $0 })
        .underTheTitle()
        .preferredColorScheme(.dark)
        .environment(\.locale, model.lang.locale)
        .task(id: "\(setup.step) \(setup.building)") {
            // What the player does elsewhere is seen by itself: the .dmg in Downloads, Rosetta 2 once its window was asked for.
            while Snapshot.folder == nil, setup.open, !Task.isCancelled, [.mac, .toolkit].contains(setup.step) {
                if setup.step == .toolkit { await setup.lookForToolkit() }
                else if setup.building { if setup.buildCheck?.lacks.isEmpty != true { setup.lookForBuilding() } }
                else if setup.askedForRosetta { setup.look() }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    // MARK: The steps

    private func tape(_ s: Step, _ t: Loc) -> some View {
        let refused = s == .toolkit && step == .engine && setup.toolkitRefused
        let done = (s.rawValue < step.rawValue && !refused) || (setup.updating && s != .engine && s != step && !refused) || (setup.building && s == .game && !model.settings.exePath.isEmpty), on = s == step && !done, bad = on && trouble != nil
        return HStack(spacing: 14) {
            Tape(stripe: Tape.steps[s.rawValue]).opacity(done || on ? 1 : 0.45)
            VStack(alignment: .leading, spacing: 3) {
                Text(t("setup.step.\(s)")).font(Look.font(13, bold: true)).foregroundStyle(on ? Look.ink : done ? Look.text : Look.dim)
                Text(note(s, done: done, on: on, t)).font(Look.font(10.5)).foregroundStyle(on ? Look.ink2 : done ? Look.soft : Look.color(0x8371ad))
            }
            .lineLimit(1).minimumScaleFactor(0.75)
            Spacer(minLength: 0)
            if done { DotIcon(rows: DotIcon.tick, color: Look.aqua) }
        }
        .padding(.horizontal, 14).padding(.bottom, 2)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background { if bad { Key.trouble } else if on { Key.sunset } else { Key.plain } }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityValue(done ? t("setup.done") : "")
    }

    private func note(_ s: Step, done: Bool, on: Bool, _ t: Loc) -> String {
        let gib = Int(model.mac.memoryBytes / 1_073_741_824)
        switch s {
        case .mac:
            if done { return "\(model.mac.chip.replacingOccurrences(of: "Apple ", with: "")), \(t("setup.gb", "\(gib)")), macOS \(system)" }
            if setup.building { return t(setup.buildCheck.map { !$0.lacks.isEmpty } ?? setup.tooOld ? "setup.note.mac.missing" : "setup.note.mac.ok") }
            return t(setup.check?.ok == false ? "setup.note.mac.missing" : "setup.note.mac.ok")
        case .toolkit:
            if done { return setup.toolkit.map { $0.version.isEmpty ? t("setup.done") : t("setup.note.toolkit.version", $0.version) } ?? t("setup.done") }
            if step == .engine, setup.toolkitRefused { return t(trouble == "toolkit_old" ? "setup.note.toolkit.old" : "setup.toolkit.bad") }
            if on { return t(setup.toolkit?.kind == .old ? "setup.note.toolkit.old" : "setup.note.toolkit.waiting") }
            return t("setup.note.toolkit")
        case .engine:
            if done { return t("setup.note.engine.done") }
            if setup.building { return t(!on ? "setup.note.build" : trouble != nil ? "setup.note.engine.stopped" : setup.frozen ? "setup.note.engine.paused" : "setup.note.build.now") }
            if offers { return t("setup.note.engine.new", Release.version) }
            guard on else { return t("setup.note.engine") }
            if let trouble { return t(trouble == "start" ? "setup.note.engine.no_start" : "setup.note.engine.stopped") }
            if setup.install == .paused { return t("setup.note.engine.paused") }
            return t(setup.progress.step >= 5 ? "setup.note.engine.start" : setup.progress.step > 1 ? "setup.note.engine.installing" : "setup.note.engine.download")
        default:
            if done { return t("setup.note.game.done") }
            return t(on ? "setup.note.game.choose" : "setup.note.game")
        }
    }

    private var system: String {
        let v = ProcessInfo.processInfo.operatingSystemVersion
        return "\(v.majorVersion).\(v.minorVersion)"
    }

    private func foot(_ t: Loc) -> String {
        if preparing { return t("setup.foot.shaders") }
        if setup.updating { return t("setup.foot.update") }
        if setup.building { return t("setup.foot.build") }
        return step == .ready ? t("setup.foot.ready") : t("setup.foot.step", step.rawValue + 1, 4)
    }

    // MARK: The pages

    @ViewBuilder
    private func page(_ t: Loc) -> some View {
        switch step {
        case .mac: if setup.building { lacksPage(t) } else { macPage(t) }
        case .toolkit: toolkitPage(t)
        case .engine: if offers { updatePage(t) } else if let trouble { troublePage(trouble, t) } else if setup.building { buildPage(t) } else { enginePage(t) }
        case .game: gamePage(t)
        case .ready: if let share = model.preparing { shadersPage(share, t) } else { readyPage(t) }
        }
    }

    private func title(_ s: String) -> some View {
        Text(s).font(Look.font(15, bold: true)).foregroundStyle(.white).padding(.top, 8).padding(.bottom, 7).fixedSize(horizontal: false, vertical: true)
            .accessibilityAddTraits(.isHeader)
    }

    /// `ok` nil: a row that says something and judges nothing.
    private func row(_ name: String, _ value: String, ok: Bool? = true, line: Bool = true) -> some View {
        HStack(spacing: 9) {
            Text(name).font(Look.font(12.5)).foregroundStyle(Look.text)
            Spacer(minLength: 0)
            Text(value).font(Look.font(12.5)).foregroundStyle(ok == false ? Look.color(0xffb0a0) : Look.value)
            if let ok { DotIcon(rows: ok ? DotIcon.tick : DotIcon.cross, color: ok ? Look.aqua : Look.color(0xff7a86)) }
        }
        .lineLimit(1).minimumScaleFactor(0.8).frame(height: 34)
        .overlay(alignment: .bottom) { if line { DottedLine() } }
        .accessibilityElement(children: .combine).accessibilityValue(ok == false ? t(false) : "")
    }

    private func t(_ ok: Bool) -> String { model.t(ok ? "setup.done" : "setup.missing") }

    @ViewBuilder
    private func macPage(_ t: Loc) -> some View {
        let gib = Int(model.mac.memoryBytes / 1_073_741_824)
        if let check = setup.check {
            title(t(check.ok ? "setup.mac.ready" : "setup.mac.missing"))
            row(t("setup.mac.chip"), "\(model.mac.chip), \(t("setup.gb", "\(gib)"))")
            row("macOS", check.systemOK ? check.macOS : t("setup.mac.system.old", check.macOS), ok: check.systemOK)
            row(t("setup.mac.space"), check.freeGB.map { t("setup.gb", "\($0)") } ?? "?", ok: check.spaceOK, line: check.rosetta != nil)
            if let has = check.rosetta { row("Rosetta 2", t(has ? "setup.mac.rosetta.there" : "setup.mac.rosetta.none"), ok: has, line: false) }
            Text(t(setup.notABuild ? "setup.mac.not_a_build" : !check.systemOK ? "setup.mac.system.help" : !check.spaceOK ? "setup.mac.space.help" : check.rosetta == false ? "setup.mac.rosetta.help" : "setup.mac.help"))
                .padding(.top, 9).fixedSize(horizontal: false, vertical: true)
        }
    }

    /// What building needs of this Mac, with what is not there named; the keys under it see to that.
    @ViewBuilder
    private func lacksPage(_ t: Loc) -> some View {
        if let check = setup.buildCheck {
            title(t(check.lacks.isEmpty ? "setup.build.title" : "setup.mac.missing"))
            row(t("setup.mac.space"), t("setup.gb", "\(check.free)"), ok: check.free >= check.needs)
            row("Rosetta 2", t(check.lacks.contains(.rosetta) ? "setup.mac.rosetta.none" : "setup.mac.rosetta.there"), ok: !check.lacks.contains(.rosetta))
            row(t("setup.build.tools"), self.t(Set(check.lacks).isDisjoint(with: [.tools, .licence, .toolsOld])), ok: Set(check.lacks).isDisjoint(with: [.tools, .licence, .toolsOld]))
            row("Homebrew", self.t(!check.lacks.contains(.brew)), ok: !check.lacks.contains(.brew), line: false)
            Text(check.lacks.first.map { t("setup.build.lack.\($0.rawValue)", check.needs) } ?? t("setup.build.help"))
                .padding(.top, 9).fixedSize(horizontal: false, vertical: true)
        } else if setup.tooOld {
            title(t("setup.build.old"))
            Text(t(setup.notABuild ? "setup.mac.not_a_build" : "setup.build.old.why")).fixedSize(horizontal: false, vertical: true)
        } else {
            title(t("setup.build.title"))
            LookingDots(moving: model.windowSeen && !still)
        }
    }

    /// How far the building is: its six stages and the time so far. No percentage: it has none to give.
    @ViewBuilder
    private func buildPage(_ t: Loc) -> some View {
        let n = max(1, setup.progress.step)
        HStack(alignment: .top, spacing: 18) {
            BigTape(share: Double(n - 1) / 6, stripe: Look.aqua)
            VStack(alignment: .leading, spacing: 0) {
                (Text(verbatim: "\(n)").font(Look.font(38, bold: true)).foregroundStyle(.white)
                    + Text(verbatim: "/6").font(Look.font(20, bold: true)).foregroundStyle(Look.soft))
                Text(t(setup.frozen ? "setup.build.frozen" : "setup.build.now.\(n)")).foregroundStyle(Look.warm).padding(.top, 9)
                TimelineView(.periodic(from: .now, by: 15)) { line in
                    Text(t("setup.build.minutes", max(0, Int(line.date.timeIntervalSince(setup.began ?? line.date) / 60)))).font(Look.font(10.5)).foregroundStyle(Look.dim).padding(.top, 5)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.top, 9)
        .accessibilityElement(children: .combine)
        Text(t("setup.build.meanwhile")).padding(.top, 12).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private func toolkitPage(_ t: Loc) -> some View {
        if let found = setup.toolkit, found.kind != .ok {
            title(t(found.kind == .old ? "setup.toolkit.old" : found.kind == .busy ? "setup.toolkit.busy" : "setup.toolkit.bad"))
            why(found.kind == .old ? t("setup.toolkit.old.why", found.version.isEmpty ? (found.path as NSString).lastPathComponent : found.version, system,
                                       SetupModel.wine == .arm64 ? "4.0 beta 4" : "4.0 beta 3")
                : found.kind == .busy ? t("setup.toolkit.busy.why") : t("setup.toolkit.bad.why", (found.path as NSString).lastPathComponent))
            Text(t(found.kind == .busy ? "setup.toolkit.busy.again" : "setup.toolkit.again")).padding(.top, 11).fixedSize(horizontal: false, vertical: true)
        } else {
            title(t("setup.toolkit.title"))
            Text(t("setup.toolkit.about")).fixedSize(horizontal: false, vertical: true)
            VStack(alignment: .leading, spacing: 13) {
                ForEach(1..<4) { n in
                    HStack(alignment: .top, spacing: 11) {
                        Text(verbatim: "\(n)").font(Look.font(12, bold: true)).foregroundStyle(Look.ink).frame(width: 20, height: 20).background(Look.amber)
                        Text(t("setup.toolkit.do.\(n)")).font(Look.font(12)).foregroundStyle(Look.color(0xeaddfb)).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            .padding(.vertical, 10)
        }
        HStack(spacing: 10) {
            LookingDots(moving: model.windowSeen && !still)
            Text(t("setup.toolkit.looking")).foregroundStyle(Look.value).fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 11).padding(.vertical, 9).frame(maxWidth: .infinity, alignment: .leading).background(Look.dark).padding(.top, 9)
    }

    @ViewBuilder
    private func enginePage(_ t: Loc) -> some View {
        let p = setup.progress, stages = ["download", "check", "unpack", "apple", "start"]
        progress(p.share, stripe: Look.aqua, now: t(setup.install == .paused ? "setup.engine.now.paused" : "setup.engine.now.\(stages[max(0, p.step - 1)])"),
                 of: t(p.step >= 5 ? "setup.engine.of.start" : p.step <= 1 ? "setup.engine.of.download" : "setup.engine.of.rest"))
        HStack(spacing: 0) {
            ForEach(Array(stages.enumerated()), id: \.offset) { n, name in
                if n > 0 { Spacer(minLength: 4) }
                HStack(spacing: 5) {
                    if n < p.step - 1 { DotIcon(rows: DotIcon.tick, color: Look.aqua, dot: 1) }
                    Text(t("setup.engine.stage.\(name)")).font(Look.font(10.5, bold: n == p.step - 1))
                        .foregroundStyle(n < p.step - 1 ? Look.value : n == p.step - 1 ? Look.warm : Look.color(0x8371ad))
                }
            }
        }
        .lineLimit(1).minimumScaleFactor(0.7).padding(.top, 12).accessibilityHidden(true)
    }

    private func progress(_ share: Double, stripe: Color, now: String, of: String) -> some View {
        VStack(alignment: .leading, spacing: 13) {
            HStack(alignment: .top, spacing: 18) {
                BigTape(share: share, stripe: stripe)
                VStack(alignment: .leading, spacing: 0) {
                    (Text(verbatim: "\(Int(share * 100))").font(Look.font(38, bold: true)).foregroundStyle(.white)
                        + Text(verbatim: "%").font(Look.font(20, bold: true)).foregroundStyle(Look.soft))
                    Text(now).foregroundStyle(Look.warm).padding(.top, 9)
                    Text(of).font(Look.font(10.5)).foregroundStyle(Look.dim).padding(.top, 5)
                }
                .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.top, 9)
            HStack(spacing: 2) {
                ForEach(0..<46) { k in
                    (k < Int((share * 46).rounded()) ? Look.color([0xffd07a, 0xffb070, 0xff8f78, 0xff6f96][k * 4 / 46]) : Look.steel)
                }
            }
            .padding(2).frame(height: 12).background(Look.dark)
        }
        .accessibilityElement(children: .ignore).accessibilityLabel(now).accessibilityValue(model.t.percent(share))
    }

    private func why(_ s: String) -> some View {
        Text(s).foregroundStyle(Look.color(0xffd0c4)).fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 12).padding(.vertical, 10).frame(maxWidth: .infinity, alignment: .leading)
            .background(Look.dark).overlay(alignment: .leading) { Look.color(0xff7a86).frame(width: 3) }
    }

    /// The script's words that have a text of their own; the rest is told as "something went wrong".
    static let buildWords: Set<String> = ["brew_tools", "busy", "copy", "start", "build", "silent"]
    static let words: Set<String> = ["network", "silent", "missing", "space", "checksum", "start", "running", "toolkit", "toolkit_old", "image", "rosetta", "macos", "folder"]

    /// The download is what failed, not the building: "silent" is no answer at all, as behind a network filter.
    static let netWords: Set<String> = ["network", "silent"]

    @ViewBuilder
    private func troublePage(_ word: String, _ t: Loc) -> some View {
        let net = Self.netWords.contains(word)
        HStack(spacing: 11) {
            DotIcon(rows: DotIcon.warn, color: Look.amber)
            title(t(setup.building && !net ? "setup.build.trouble" : word == "start" ? "setup.trouble.title.start" : net ? "setup.trouble.title.network" : "setup.trouble.title"))
        }
        why(t(setup.building && Self.buildWords.contains(word) ? "setup.build.trouble.\(word)" : Self.words.contains(word) ? "setup.trouble.\(word)" : "setup.trouble.other"))
        VStack(alignment: .leading, spacing: 7) {
            if net, setup.progress.percent > 0 { Text(t("setup.trouble.kept", setup.progress.percent)) }
            Text(t("setup.trouble.nothing_changed"))
            if !net { Text(t("setup.trouble.details")) }
        }
        .fixedSize(horizontal: false, vertical: true).padding(.top, 12)
    }

    @ViewBuilder
    private func gamePage(_ t: Loc) -> some View {
        title(t("setup.game.title"))
        Text(t("setup.game.about")).fixedSize(horizontal: false, vertical: true)
        VStack(spacing: 9) {
            DotIcon(rows: DotIcon.folder, color: Look.color(0xffd07a), dot: 3)
            Text(t("setup.game.drop")).font(Look.font(12)).foregroundStyle(Look.color(0xeaddfb))
        }
        .frame(maxWidth: .infinity).frame(height: 84).background(dropping ? Look.steel : Look.color(0x170e3a))
        .overlay { Rectangle().strokeBorder(Look.color(0x8d6fd0), style: StrokeStyle(lineWidth: 2, dash: [6, 6])) }
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first else { return false }
            setup.take(game: url.path)
            return true
        } isTargeted: { dropping = $0 }
        .padding(.top, 11)
        if let bad = setup.gameTrouble {
            why(t(bad == .nothing ? "setup.game.nothing" : bad == .notAProgram ? "setup.game.not_a_program" : "setup.game.unreadable")).padding(.top, 11)
        } else {
            Text(t((model.saves ?? 0) > 0 ? "setup.game.saves" : "setup.game.saves.none")).padding(.top, 12).fixedSize(horizontal: false, vertical: true)
        }
    }

    @ViewBuilder
    private func readyPage(_ t: Loc) -> some View {
        title(t("setup.ready.title"))
        row(t("setup.step.engine"), model.engine?.version ?? "?")
        row(t("setup.step.toolkit"), setup.toolkit.map { $0.version.isEmpty ? t("setup.done") : $0.version } ?? t("setup.done"))
        row(t("setup.ready.game"), t("setup.ready.found"))
        if let hint = model.filesHint { Text(hint).font(Look.font(12)).foregroundStyle(Look.amber).fixedSize(horizontal: false, vertical: true) }
        if let n = model.saves, n > 0 { row(t("setup.ready.saves"), t("setup.ready.saves.found"), line: false) } else { row(t("setup.ready.saves"), t("setup.ready.saves.none"), ok: nil, line: false) }
        Text(model.canPlay ? t("setup.ready.shaders") : t("setup.ready.blocked", model.blockers.first?.name ?? "")).foregroundStyle(model.canPlay ? Look.soft : Look.color(0xffb0a0))
            .padding(.top, 9).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private func shadersPage(_ share: Double, _ t: Loc) -> some View {
        progress(share, stripe: Look.color(0xffc46e), now: t("setup.shaders.now"), of: t("setup.shaders.of"))
        Text(t("setup.shaders.skip.about")).padding(.top, 12).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private func updatePage(_ t: Loc) -> some View {
        title(t("setup.update.title"))
        row(t("setup.update.have"), model.engine.map { $0.version } ?? "?", ok: nil)
        row(t("setup.update.new"), Release.version, ok: nil, line: false)
        VStack(alignment: .leading, spacing: 7) {
            Text(t("setup.update.stays"))
            Text(t("setup.update.back"))
        }
        .fixedSize(horizontal: false, vertical: true).padding(.top, 12)
    }

    // MARK: The keys

    private func main(_ name: String, _ act: @escaping () -> Void) -> some View {
        Button(name.uppercased(with: model.lang.locale), action: act).buttonStyle(PlayButton(size: 17)).keyboardShortcut(.defaultAction)
    }

    /// In the main key's place while there is nothing to press.
    private func says(_ s: String) -> some View {
        Text(s).font(Look.font(12.5)).foregroundStyle(Look.dim).lineLimit(1).minimumScaleFactor(0.7)
            .padding(.horizontal, 12).frame(maxWidth: .infinity).frame(height: 52).background { Key.plain }
    }

    @ViewBuilder
    private func keys(_ t: Loc) -> some View {
        switch step {
        case .mac where setup.building:
            if let lack = setup.buildCheck?.lacks.first {
                main(t("setup.build.do.\(lack.rawValue)")) { setup.see(to: lack) }
            } else if setup.tooOld {
                main(t("setup.key.folder")) { if let p = model.choose(file: false, start: model.repo) { setup.take(build: p) } }
            } else {
                main(t("setup.key.next")) { setup.goOn() }.disabled(setup.buildCheck == nil)
            }
            // (It needs no tools and no building: only where it is really there to be had.)
            if setup.engineIsOut { Button(t("setup.build.key.ready_made")) { setup.openByHand() } }
            Button(t("setup.key.later")) { setup.close() }
        case .mac:
            if setup.check?.ok != false {
                main(t("setup.key.next")) { setup.step = .toolkit }.disabled(setup.check == nil)
            } else if setup.check?.systemOK == true, setup.check?.spaceOK == true {
                main(t("setup.key.rosetta")) { setup.installRosetta() }
            } else {
                main(t("setup.key.look")) { setup.look() }
            }
            if setup.check?.rosetta == false { Button(t("setup.key.look")) { setup.look() } }
            if model.repo.isEmpty { Button(t("setup.key.own")) { if let p = model.choose(file: false, start: "") { setup.take(build: p) } } }
            Button(t(model.repo.isEmpty ? "setup.key.quit" : "setup.key.later")) { if model.repo.isEmpty { NSApp.terminate(nil) } else { setup.close() } }
        case .toolkit:
            main(t("setup.key.apple")) { NSWorkspace.shared.open(SetupModel.applesPage) }
            Button(t("setup.key.dmg")) { if let p = model.choose(file: true, start: "", types: ["dmg"]) { setup.choose(toolkit: p) } }
        case .engine:
            if offers {
                main(t("setup.key.update")) { setup.startInstall() }
                Button(t("setup.key.later")) { setup.close() }
            } else if let trouble {
                main(t(setup.toolkitRefused ? "setup.key.toolkit" : "setup.key.again")) {
                    if setup.toolkitRefused { setup.chooseAnotherToolkit() } else if setup.building { setup.startBuild() } else { setup.startInstall() }
                }
                // (Its archive is loaded by macOS's own program, from one address.)
                if setup.building, setup.engineIsOut, Self.netWords.contains(trouble) { Button(t("setup.build.key.ready_made")) { setup.openByHand() } }
                if !Self.netWords.contains(trouble) { CopyKey(name: t("setup.key.details"), done: t("setup.key.copied")) { setup.copyDetails() } }
                Button(t("setup.key.log")) { setup.showLog() }
            } else if setup.building {
                main(t("setup.build.key.back")) { setup.close() }
                Button(t("setup.build.key.stop")) { setup.stopBuild() }
                Button(t("setup.key.log")) { setup.showLog() }
            } else if setup.install == .paused {
                main(t("setup.key.continue")) { setup.startInstall() }
                Button(t("setup.key.log")) { setup.showLog() }
            } else {
                says(t("setup.engine.awake"))
                if setup.canPause { Button(t("setup.key.pause")) { setup.pause() } }
                Button(t("setup.key.log")) { setup.showLog() }
            }
        case .game:
            main(t("setup.key.folder")) { if let p = model.choose(file: false, start: "") { setup.take(game: p) } }
        case .ready:
            if preparing {
                says(t("setup.shaders.meanwhile"))
                Button(t("setup.key.skip")) { model.skipPreparing() }
            } else if model.canPlay {
                main(t("setup.key.shaders")) { setup.play(preparing: true) }
                Button(t("setup.key.play")) { setup.play(preparing: false) }
            } else {
                main(t("setup.key.close")) { setup.close() }
            }
        }
    }
}

/// A key that says for a moment that it copied.
private struct CopyKey: View {
    var name: String, done: String
    var copy: () -> Void
    @State private var copied = false

    var body: some View {
        Button(copied ? done : name) {
            copy()
            copied = true
            Task { try? await Task.sleep(for: .seconds(2)); copied = false }
        }
    }
}

/// Three small lamps that light one after another.
private struct LookingDots: View {
    var moving: Bool

    var body: some View {
        TimelineView(.animation(minimumInterval: 0.4, paused: !moving)) { line in
            let lit = moving ? Int(line.date.timeIntervalSinceReferenceDate / 0.4) % 4 : 2
            HStack(spacing: 3) { ForEach(0..<3) { k in (k < lit ? Look.aqua : Look.color(0x33205f)).frame(width: 6, height: 6) } }
        }
        .accessibilityHidden(true)
    }
}

/// A cassette of 74 by 46 dots, three points each: the tape goes from the left reel to the right one, `share` of it.
struct BigTape: View {
    var share: Double
    var stripe: Color

    var body: some View {
        Canvas { g, _ in
            func fill(_ x: Int, _ y: Int, _ w: Int, _ h: Int, _ c: Color) { g.fill(Path(CGRect(x: x * 3, y: y * 3, width: w * 3, height: h * 3)), with: .color(c)) }
            func disc(_ cx: Int, _ cy: Int, _ r: Double, _ c: Color) {
                // (Only what the window of the cassette shows: x 8 to 66, y 13 to 36.)
                for j in -Int(r)...Int(r) where (13..<36).contains(cy + j) {
                    let w = Int((r * r - Double(j * j)).squareRoot())
                    let (from, to) = (max(8, cx - w), min(66, cx + w + 1))
                    if to > from { fill(from, cy + j, to - from, 1, c) }
                }
            }
            func reel(_ cx: Int, _ r: Double, _ turn: Double) {
                let white = Look.color(0xf4ebff)
                disc(cx, 24, r, Look.color(0x2b1408)); disc(cx, 24, r - 1.2, Look.color(0x4a2414)); disc(cx, 24, 4.3, white); disc(cx, 24, 2.4, Look.dark)
                for k in 0..<6 {
                    let a = turn + Double(k) * .pi / 3
                    fill(Int((Double(cx) + 2.4 * cos(a)).rounded()), Int((24 + 2.4 * sin(a)).rounded()), 1, 1, white)
                }
            }
            let p = min(1, max(0, share)), shell = Look.color(0xf4ebff), shade = Look.color(0xc9b6e8)
            fill(1, 0, 72, 46, Look.dark); fill(0, 1, 74, 44, Look.dark); fill(1, 1, 72, 44, shell); fill(1, 43, 72, 2, shade)
            fill(4, 3, 66, 5, stripe); fill(4, 8, 66, 2, Look.color(0xa05ac0)); fill(4, 10, 66, 1, shade)
            fill(6, 12, 62, 25, Look.dark); fill(7, 11, 60, 27, Look.dark); fill(8, 13, 58, 23, Look.color(0x33205f)); fill(20, 34, 34, 1, Look.color(0x4a2414))
            let radius = { (q: Double) in (5.5 * 5.5 + (11.5 * 11.5 - 5.5 * 5.5) * q).squareRoot() }
            reel(22, radius(1 - p), 0.3 + p * 9); reel(51, radius(p), 0.7 + p * 9)
            fill(18, 40, 38, 5, Look.dark); fill(20, 41, 34, 4, Look.color(0xd9c8f2)); fill(26, 42, 2, 2, Look.dark); fill(46, 42, 2, 2, Look.dark)
            for (x, y) in [(3, 2), (70, 2), (3, 41), (70, 41)] { fill(x, y, 1, 1, Look.color(0x8d7bb8)) }
        }
        .frame(width: 222, height: 138)
        .accessibilityHidden(true)
    }
}
