import AppKit
import ZverCore
import SwiftUI

/// The main window: the road at sunset, the modes this Mac is offered (`MacLevel.offers`), the settings a run gets, and Play.
/// Its look, order and words are those of the picture the owner approved on 26 December 2026; a weaker Mac has the same
/// without what it has no use for, and every Mac a small way to Advanced, where all of it is.
struct MainView: View {
    @Bindable var model: LauncherModel
    var openAdvanced: () -> Void
    @State private var foldersOpen = false
    @State private var benchmarkOpen = false
    @Environment(\.accessibilityReduceMotion) private var still

    var body: some View {
        let t = model.t
        VStack(spacing: 0) {
            ZStack(alignment: .top) {
                SunsetView(moving: model.idles && !still && Snapshot.folder == nil) { [music = model.music] in music.bands() }
                TitleBar(t: t)
            }
            VStack(spacing: 0) {
                Group {
                    if level.offer.modes.count > 1 {
                        HStack(alignment: .top, spacing: 16) {
                            modes(t).frame(width: 286)
                            settings(t)
                        }
                    } else {
                        // (One tape, should a Mac ever have one: as wide as the window, and what there is to set under it.)
                        VStack(spacing: 14) {
                            modes(t)
                            settings(t)
                        }
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
                buttons(t).padding(.top, 15)
                foot.padding(.top, 12)
            }
            .padding(.horizontal, 20).padding(.top, 22).padding(.bottom, 16)
            .background { SeaView() }
        }
        .font(Look.font(12.5)).foregroundStyle(Look.text)
        .frame(width: CGFloat(Sunset.fullWidth))
        .background(Look.back)
        .background(WindowFrame { model.windowSeen = $0 })
        .underTheTitle()
        .preferredColorScheme(.dark)
        .environment(\.locale, model.lang.locale)
        .sheet(isPresented: $foldersOpen) { FoldersView(model: model) }
        .sheet(isPresented: $benchmarkOpen) { BenchmarkView(run: model.benchmark) }
        .alert(t(model.startTrouble == .noWindow ? "start.no_window" : "start.died"),
               isPresented: Binding(get: { model.startTrouble != nil }, set: { if !$0 { model.startTrouble = nil } }),
               presenting: model.startTrouble) { trouble in
            if trouble == .noWindow {
                Button(t("start.wait"), role: .cancel) {}
                Button(t("start.again")) { model.startAgain() }
            } else {
                Button(t("bench.close"), role: .cancel) {}
            }
            Button(t("bench.open_log")) { model.openLogs() }
        } message: { trouble in
            Text(t(trouble == .noWindow ? "start.no_window.why" : "start.died.why"))
        }
        .onChange(of: model.playsMusic, initial: true) { model.music.set(model.playsMusic) }
    }

    private var level: MacLevel { model.level }
    private func has(_ part: MacLevel.Part) -> Bool { level.offer.parts.contains(part) }

    // MARK: The modes

    private func modes(_ t: Loc) -> some View {
        // (The tapes share the height of the settings beside them.)
        VStack(spacing: 10) {
            ForEach(level.offer.modes, id: \.self) { m in
                let chosen = model.mode == m
                Button { model.mode = m } label: {
                    HStack(spacing: 14) {
                        Tape(stripe: Tape.stripes[m] ?? Look.amber)
                        // (Its name alone, by the owner's word: no sizes and nothing under it.)
                        Text(verbatim: m.title).font(Look.font(13, bold: true)).foregroundStyle(chosen ? Look.ink : Look.text)
                            .lineLimit(1).minimumScaleFactor(0.8)
                    }
                }
                .buttonStyle(TapeButton(chosen: chosen, gold: m == .ultra))
                .frame(minHeight: level.offer.modes.count > 2 ? 64 : 87)
                .accessibilityAddTraits(chosen ? .isSelected : [])
                .disabled(model.running || !model.has(m))
            }
        }
        .accessibilityElement(children: .contain).accessibilityLabel(t("main.mode"))
    }

    // MARK: The settings

    private func settings(_ t: Loc) -> some View {
        let locked = model.settings.playNow, drawn = locked || model.drawsWhole
        return VStack(alignment: .leading, spacing: 0) {
            if has(.render) { row(t("main.render"), dim: drawn) {
                value(model.shownRender, drawn) {
                    Button(model.ecoRender.map { t("graphics.output.script", $0) } ?? t("graphics.render.title_default")) { model.choose(render: "") }
                    ForEach(model.renderOptions, id: \.self) { size in Button(size) { model.choose(render: size) } }
                }
            }
            .help(locked ? "" : t(model.drawsWhole ? "graphics.render.series_x" : "graphics.render.experimental")) }
            // (In "Balanced" it is chosen on every Mac but those with little memory, where the mode has one size.)
            if has(.output) || (locked && !model.outputs.isEmpty) { row(t("main.output"), dim: locked && model.outputs.isEmpty) {
                value(model.shownOutput, locked && model.outputs.isEmpty) {
                    ForEach(model.outputs, id: \.self) { size in Button(size) { model.choose(output: size) } }
                }
            } }
            // (In every mode on every Mac, and off in each until turned on.)
            row(t("main.framegen"), dim: false) {
                onOff(t, model.frameGen, name: t("main.framegen"), said: t(model.frameGen ? "value.fg.on" : "value.fg.off")) { model.frameGen = $0 }
                    .disabled(model.running)
            }
            row("HDR", dim: !model.hdrScreen) {
                onOff(t, model.hdr, name: "HDR", said: t(model.hdr ? "value.hdr.on" : "value.hdr.off")) { model.hdr = $0 }
                    .disabled(!model.hdrScreen || model.running)
            }
            row(t("main.controls"), dim: false, line: model.runs != nil) {
                Choice(options: controls(t), chosen: model.controls, lit: Look.aqua) { model.controls = $0 }
                    .disabled(model.running)
                    .accessibilityElement(children: .contain).accessibilityLabel(t("main.controls"))
            }
            if let runs = model.runs { self.runs(t, runs) }
            note(t).padding(.top, 4)
            if model.hasOwnSettings { own(t).padding(.top, 6) }
            Text(about(t)).foregroundStyle(Look.soft).padding(.top, 6)
            Spacer(minLength: 0)
        }
        .font(Look.font(11)).lineSpacing(3).multilineTextAlignment(.leading)
        .padding(.horizontal, 16).padding(.top, 7).padding(.bottom, 15)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background { Key.board }
        .accessibilityElement(children: .contain).accessibilityLabel(t("main.settings"))
    }

    /// ARM or x86, right under what may change it; and where it is x86 without need, why, with the key that changes it.
    @ViewBuilder
    private func runs(_ t: Loc, _ runs: HowItRuns) -> some View {
        row(t("main.runs"), dim: false, line: false) {
            Text(verbatim: runs.kind.title).font(Look.font(12.5)).foregroundStyle(runs.kind == .arm ? Look.aqua : runs.why == nil ? Look.value : Look.amber)
        }
        .accessibilityElement(children: .combine)
        if model.setup.building, model.setup.install != .idle {
            // A building that goes on, or did not end well, behind this window.
            said(t(model.setup.install == .running ? "runs.building" : "runs.not_built", model.setup.progress.step), t("runs.show")) { model.setup.openBuild() }
        } else if runs.kind != .rosetta, model.asRuns == nil, model.lacksBuild {
            // (Its Wine is there and a part of ours is not, as after a setup from before the ARM64 program.)
            said(t("runs.why.built"), t("setup.build.key")) { model.setup.openBuild() }
        } else if let why = runs.why {
            let text = t("runs.why.\(why.rawValue)")
            switch why {
            case .built where model.canBuild || model.asRuns != nil: said(text, t("setup.build.key")) { model.setup.openBuild() }
            case .folder: said(text, t("runs.do.folder")) { model.useOwnWineFolder() }
            case .exe: said(text, t("runs.do.exe")) { model.outerExe = nil }
            case .engine where SetupModel.offersEngine: said(text, t("runs.do.engine")) { model.setup.openByHand() }
            default: Text(text).foregroundStyle(Look.amber).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    /// A line and, beside it, the key that sees to it.
    private func said(_ text: String, _ key: String, _ act: @escaping () -> Void) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(text).foregroundStyle(Look.amber).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            Button(key, action: act).buttonStyle(QuietButton(color: Look.value)).fixedSize().disabled(model.running)
        }
    }

    /// The kinds of control to choose from: the mouse and keyboard only where the game of the checkout knows them.
    private func controls(_ t: Loc) -> [(Controls, String)] {
        let all: [(Controls, String)] = [(.pad, t("controls.pad")), (.keyboard, t("controls.keyboard"))]
        return model.hasMouse || model.repo.isEmpty ? all : [all[0]]
    }

    private func row(_ name: String, dim: Bool, line: Bool = true, @ViewBuilder _ value: () -> some View) -> some View {
        HStack(spacing: 8) {
            Text(name).font(Look.font(12.5)).foregroundStyle(dim ? Look.dim : Look.text).lineLimit(1)
            Spacer(minLength: 0)
            value()
        }
        .frame(height: 34)
        .overlay(alignment: .bottom) { if line { DottedLine() } }
    }

    private func onOff(_ t: Loc, _ on: Bool, name: String, said: String, set: @escaping (Bool) -> Void) -> some View {
        Choice(options: [(true, t("value.on")), (false, t("value.off"))], chosen: on, lit: on ? Look.amber : Look.dim, pick: set)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(name).accessibilityValue(said).accessibilityAddTraits(.isButton)
            .accessibilityAction { set(!on) }
    }

    @ViewBuilder
    private func value(_ shown: String, _ locked: Bool, @ViewBuilder _ choices: () -> some View) -> some View {
        let label = HStack(spacing: 7) {
            Text(shown).font(Look.font(12.5)).foregroundStyle(locked ? Look.dim : Look.value)
            if !locked { DotIcon(rows: DotIcon.down, color: Look.value) }
        }
        if locked || Snapshot.folder != nil {
            // (A menu is not drawn off screen.)
            label
        } else {
            Menu(content: choices) { label }.menuStyle(.button).menuIndicator(.hidden)
                .buttonStyle(.plain).fixedSize().disabled(model.running)
        }
    }

    /// Of HDR: that this screen has none, that the build knows none, or what it is for.
    private func note(_ t: Loc) -> some View {
        // (While this version is new here, what its first runs look like instead: it passes, and matters more.)
        let (key, warns) = if model.isNew { ("main.new", false) } else if !model.hdrScreen { ("hdr.note.screen", false) }
            else if !model.repo.isEmpty && !model.hasHDR { ("hdr.note.build", true) }
            else { ("hdr.note.on", false) }
        return Text(t(key)).foregroundStyle(warns ? Look.claw : Look.warm).fixedSize(horizontal: false, vertical: true)
    }

    /// That what was set in Advanced is on, and the way back.
    private func own(_ t: Loc) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(t("main.own", model.mode.title)).foregroundStyle(Look.amber).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            Button(t("main.own.back")) { model.leaveOwnSettings() }.buttonStyle(QuietButton(color: Look.value)).disabled(model.running)
        }
    }

    /// What the mode is, in a line; of "Balanced", that the rest is locked in it.
    private func about(_ t: Loc) -> String {
        switch model.mode {
        case .max: return t("mode.max.note")
        case .ultra: return t("mode.ultra.note")
        case .speed: return t("mode.speed.note") + (level.memory < 24 << 30 ? " " + t("mode.pro.note") : "")
        case .play: break
        }
        // (Where the locked rows are not shown, nothing is said of a lock.)
        return t("mode.play.note" + (model.playSmall ? ".small" : "") + (level.offer.full ? "" : ".light"))
    }

    // MARK: The foot

    private func buttons(_ t: Loc) -> some View {
        HStack(spacing: 10) {
            // While something is missing Play opens Folders, where it is named.
            Button {
                if model.running { model.stop() } else if model.canPlay { model.play() } else { foldersOpen = true }
            } label: {
                HStack(spacing: 9) {
                    DotIcon(rows: model.running ? DotIcon.stop : DotIcon.play, color: Look.ink)
                    Text(t(model.running ? "run.stop" : "run.play").uppercased(with: model.lang.locale))
                }
            }
            .buttonStyle(PlayButton()).keyboardShortcut(model.running ? nil : .defaultAction)
            // (Amber while there is something to see to there: a missing file, files of the game that do not look whole, a data folder with no saves, or earlier saves beside it.)
            Button(t("main.folders")) { foldersOpen = true }
                .buttonStyle(SteelButton(height: 52, mark: model.blockers.isEmpty && model.filesHint == nil && (model.saves ?? 0) > 0 && model.otherSaves == nil ? Look.color(0xeaddfb) : Look.amber))
            if has(.benchmark) { Button(t("main.benchmark")) { benchmarkOpen = true }.disabled(model.running) }
            Button { model.settings.music.toggle() } label: {
                HStack(spacing: 9) {
                    HStack(alignment: .bottom, spacing: 2) {
                        ForEach([6, 14, 8, 12], id: \.self) { h in (model.settings.music ? Look.aqua : Look.dim).frame(width: 4, height: h) }
                    }
                    Text(t("main.music"))
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(t(model.settings.music ? "main.music.on" : "main.music.off")).accessibilityAddTraits(.isButton)
            .accessibilityAction { model.settings.music.toggle() }
        }
        .buttonStyle(SteelButton(height: 52))
    }

    /// The run's settings in one line (after a run that failed, how it ended), before it the way to Instagram, and at its end
    /// Advanced, small and away from Play.
    private var foot: some View {
        let advanced = Button(model.t("main.advanced"), action: openAdvanced).buttonStyle(QuietButton(color: Look.color(0x9a88c6)))
        return HStack(spacing: 10) {
            // (As much room at the left, so that the line stays in the middle.)
            ZStack(alignment: .leading) {
                if !model.failed { advanced.hidden().accessibilityHidden(true) }
                CameraKey()
            }
            line
            advanced
        }
    }

    private var line: some View {
        Text(model.failed ? model.lastExit ?? "" : model.serial)
            .font(Look.font(11)).tracking(model.failed ? 0 : 1).foregroundStyle(model.failed ? Look.claw : Look.color(0x9a88c6))
            .lineLimit(1).minimumScaleFactor(0.6).textSelection(.enabled)
            .frame(maxWidth: .infinity)
    }
}

/// The camera at the foot of the main window: it opens the page in the player's browser.
private struct CameraKey: View {
    @State private var over = false

    var body: some View {
        Button { if let page = URL(string: Release.instagram) { NSWorkspace.shared.open(page) } } label: {
            DotIcon(rows: DotIcon.camera, color: over ? Look.claw : Look.color(0x9a88c6)).contentShape(Rectangle())
        }
        .buttonStyle(.plain).fixedSize()
        .onContinuousHover { at in
            if case .active = at { over = true; NSCursor.pointingHand.set() } else { over = false; NSCursor.arrow.set() }
        }
        .help(Text(verbatim: "Instagram")).accessibilityLabel(Text(verbatim: "Instagram")).accessibilityAddTraits(.isLink)
    }
}

/// The window's own upper line, over the picture: its buttons at the left, as macOS has them, and the version.
struct TitleBar: View {
    var t: Loc
    @State private var over = false

    var body: some View {
        HStack(spacing: 6) {
            HStack(spacing: 6) {
                button(Look.claw, t("window.close"), DotIcon.cross) { $0.close() }
                button(Look.color(0xffd07a), t("window.minimise"), ["######", "######"]) { $0.miniaturize(nil) }
                Lamp().fill(Look.aqua).frame(width: 10, height: 10).accessibilityHidden(true)
            }
            .onHover { over = $0 }
            Spacer()
            Text(verbatim: Release.version).font(Look.font(11)).foregroundStyle(Look.color(0xd9c2f0))
        }
        .padding(.leading, 14).padding(.trailing, 16).padding(.top, 9)
    }

    private func button(_ c: Color, _ name: String, _ sign: [String], _ act: @escaping (NSWindow) -> Void) -> some View {
        Button { if let w = NSApp.windows.first(where: { $0.identifier?.rawValue.hasPrefix("main") == true }) ?? NSApp.keyWindow { act(w) } } label: {
            Lamp().fill(c).frame(width: 10, height: 10)
                .overlay { if over { DotIcon(rows: sign, color: Look.ink, dot: 1) } }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(name).help(name)
    }

    /// A round lamp of large dots.
    private struct Lamp: Shape {
        func path(in r: CGRect) -> Path {
            Path { p in
                p.addRect(r.insetBy(dx: 2, dy: 0))
                p.addRect(r.insetBy(dx: 0, dy: 2))
            }
        }
    }
}
